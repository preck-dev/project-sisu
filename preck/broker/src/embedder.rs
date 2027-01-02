// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rules that the first process applies to what a content process says to the embedder (the
//! user's window): every message names a window that the process holds a page of, the clipboard
//! is written and read only on the user's own acts, a position or a notification follows only the
//! user's "allow", and a document that is named as the one that asks is one of the process's own.
//!
//! The channel to the embedder is a callback, not a sender, so its gate is not made by `gate`: the
//! rule runs in the callback (`ScriptToEmbedderChan::new_checked` in `servo-embedder-traits`),
//! on a thread of the process's own, which passes on one message at a time (#719).
//!
//! [`check`] has **no wildcard arm**: a new variant of `EmbedderMsg` does not compile until
//! someone has said what is checked of it
//! (`docs/design/process-broker/398-embedder-messages.md` has a row for each).
//! It uses up the act of the user that it finds (a read) and counts the question that it lets by:
//! it is the rule, and [`rule`] is what a callback calls. It also says whether the message comes
//! too late ([`Timing`]), from the same answer of the record: a page can be left, or shown again,
//! on another thread between two questions.

use std::sync::Arc;

use embedder_traits::{
    AlertResponse, AllowOrDeny, ClipboardAction, ClipboardReader, ConfirmResponse,
    ContextMenuAction, Cursor, EmbedderControlId, EmbedderControlResponse, EmbedderMsg,
    GeolocationError, GeolocationWatchId, InputEvent, MouseButtonAction, PermissionAnswer,
    PermissionFeature, PermissionSource, PromptResponse, SimpleDialogRequest, TouchEventType,
};
use keyboard_types::{Key, KeyState, Modifiers, NamedKey};
use servo_base::Epoch;
use servo_base::generic_channel::GenericCallback;
use servo_base::id::{CursorId, PipelineId, WebViewId};
use servo_url::ServoUrl;

use crate::Refused;
use crate::budget::DESCRIPTORS_OF_A_CHANNEL;
use crate::record::{
    Allowed, MOST_OPEN_QUESTIONS, PASTE_WINDOW, PictureChoice, ProcessRecord, READ_WINDOW, Shown,
    UserInput, WRITE_WINDOW,
};

pub const CHANNEL: &str = "embedder";

/// Whether a message that [`check`] let by is passed on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Timing {
    /// It is.
    InTime,
    /// It is dropped and answered, and not counted. It has used up nothing. It sets the tab's
    /// title, icon or load status, and no page of the process has the tab now (check 26); or it
    /// shows something in the tab, or asks the person something there, and the tab does not show
    /// the page any more (check 44).
    TooLate,
}

/// What kind of act of the user an input event that the constellation forwards to a page is
/// (checks 5 and 28). An **activation** is what the HTML standard calls an "activation triggering
/// input event": a mouse button going down, a key going down that is not Escape and not a
/// modifier, a touch ending. **A paste** is a paste command from the window, or Ctrl+V or Cmd+V
/// (with any other modifier too: the script's own shortcut is one of these, and the rule must not
/// refuse what the script would do). **A command** is a copy or a cut from the window.
///
/// A move of the pointer, a wheel, the end of a mouse press, text from an input method and a
/// gamepad are no act that any rule reads.
pub fn input_of(event: &InputEvent) -> UserInput {
    match event {
        InputEvent::MouseButton(button) => UserInput {
            activation: matches!(button.action, MouseButtonAction::Down),
            ..UserInput::default()
        },
        InputEvent::Touch(touch) => UserInput {
            activation: matches!(touch.event_type, TouchEventType::Up),
            ..UserInput::default()
        },
        InputEvent::Keyboard(keyboard) => {
            let event = &keyboard.event;
            if event.state != KeyState::Down {
                return UserInput::default();
            }
            let is_v = matches!(&event.key, Key::Character(text) if text.eq_ignore_ascii_case("v"));
            let shortcut_modifier = event
                .modifiers
                .intersects(Modifiers::CONTROL | Modifiers::META);
            UserInput {
                activation: !matches!(
                    &event.key,
                    Key::Named(
                        NamedKey::Escape |
                            NamedKey::Alt |
                            NamedKey::AltGraph |
                            NamedKey::CapsLock |
                            NamedKey::Control |
                            NamedKey::Fn |
                            NamedKey::FnLock |
                            NamedKey::Meta |
                            NamedKey::NumLock |
                            NamedKey::ScrollLock |
                            NamedKey::Shift |
                            NamedKey::Symbol |
                            NamedKey::SymbolLock
                    )
                ),
                paste: is_v && shortcut_modifier,
                command: false,
                picture: false,
            }
        },
        InputEvent::EditingAction(action) => UserInput {
            activation: false,
            paste: matches!(action, ClipboardAction::Paste),
            command: matches!(action, ClipboardAction::Copy | ClipboardAction::Cut),
            picture: false,
        },
        #[cfg(feature = "gamepad")]
        InputEvent::Gamepad(_) => UserInput::default(),
        InputEvent::Ime(_) |
        InputEvent::MouseLeftViewport(_) |
        InputEvent::MouseMove(_) |
        InputEvent::Wheel(_) => UserInput::default(),
    }
}

/// What kind of act of the user an answer to a control of the window is (check 28). A choice in a
/// context menu is a command, which lets the page write to the clipboard; the choice of "Copy
/// picture" also lets it write one picture.
pub fn input_of_answer(answer: &EmbedderControlResponse) -> UserInput {
    match answer {
        EmbedderControlResponse::ContextMenu(Some(action)) => UserInput {
            command: true,
            picture: *action == ContextMenuAction::CopyImage,
            ..UserInput::default()
        },
        _ => UserInput::default(),
    }
}

/// **Check 26, the window that a message is for.** A message names a web view (or a control or a
/// watch, which name a web view and a page of it). The process may speak only for a web view that
/// it holds a page of; the embedder looks the web view up by its number, and the number of
/// another tab's is easy to write. Without this a taken-over process could set another tab's
/// title and icon, show a dialog over it, make it fullscreen, or ask for its window's size.
fn window_held(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
) -> Result<(), Refused> {
    if record.holds_webview(webview) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it spoke for the window {webview:?}, of which it holds no page"),
    )
    .asked_by_a_page_if(record.late_for_the_window(webview)))
}

/// **Check 50, a page that has closed.** For a refusal of a message that names `page` and
/// `webview`: it does not count towards ending the process if the process had that page in that
/// window and the constellation has closed it. The closed page may have been the window's last
/// one of the process, so this is asked of [`window_held`]'s refusals too.
fn not_counted_if_closed(
    record: &ProcessRecord,
    page: PipelineId,
    webview: WebViewId,
) -> impl FnOnce(Refused) -> Refused {
    move |refused| refused.asked_by_a_page_if(record.has_gone_from(page, webview))
}

/// **Check 44, what the window shows now.** What shows something in a window, or asks the person
/// something there, is passed on only while the window shows a page of the process (`shown` says
/// so, of the page that the message names, or of any if it names none). A page that another page
/// took the place of stays in the session history, held, and the window may show another site.
///
/// **Late is not refused.** A page that has just been left, and a frame that was made in one, need
/// not know it: [`rule`] drops the message ([`Timing::TooLate`]) and answers it, and does not count
/// it.
fn shown_now(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
    shown: Shown,
) -> Result<Timing, Refused> {
    match shown {
        Shown::Now => return Ok(Timing::InTime),
        Shown::Lately | Shown::MadeOutOfTab => return Ok(Timing::TooLate),
        Shown::No => {},
    }
    Err(Refused::new(
        message,
        format!(
            "it spoke for the window {webview:?}, which shows no page of its own now (a page that was left, in the session history)"
        ),
    )
    .asked_by_a_page_if(record.late_for_the_window(webview)))
}

/// The number of a cursor says in which namespace it was made, and that is one that the first
/// process gave to the sender (#1600).
fn its_own_cursor(
    record: &ProcessRecord,
    name: &'static str,
    cursor: &CursorId,
) -> Result<(), Refused> {
    if record.was_given_namespace(cursor.namespace_id) {
        return Ok(());
    }
    Err(Refused::new(
        name,
        format!("it named the cursor {cursor:?}, of a namespace that is not its own"),
    ))
}

/// As [`window_held`], and the window shows a page of the process now ([`shown_now`]).
fn window_shows_it(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
) -> Result<Timing, Refused> {
    window_held(record, message, webview)?;
    shown_now(record, message, webview, record.shown_in(webview))
}

/// As [`window_shows_it`], for the end of fullscreen, which is passed on for a page that was just
/// left too: an honest page says it while it is unloaded, and the window would stay in fullscreen
/// without it.
fn window_shows_it_or_did(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
) -> Result<Timing, Refused> {
    window_held(record, message, webview)?;
    match record.shown_in(webview) {
        Shown::Lately => Ok(Timing::InTime),
        shown => shown_now(record, message, webview, shown),
    }
}

/// As [`control_held`], and the window shows the control's page now ([`shown_now`]).
fn control_shown(
    record: &ProcessRecord,
    message: &'static str,
    id: &EmbedderControlId,
) -> Result<Timing, Refused> {
    control_held(record, message, id)?;
    shown_now(
        record,
        message,
        id.webview_id,
        record.shown_page(id.pipeline_id, id.webview_id),
    )
}

/// **Check 26, a dialog of a frame.** The window words and places a dialog by whether a frame
/// asks, so the process says so as the constellation made the document (as for a permission
/// question, [`document_that_asks`]). A frame that may show one is of the same origin as the page
/// at the top of its window, so it lives in that page's process: its dialog is passed on only
/// from a process that holds the window's top page now ([`top_page_held`]). `timing` is what was
/// found of the frame itself.
fn dialog_of_a_frame(
    record: &ProcessRecord,
    message: &'static str,
    id: &EmbedderControlId,
    page: PipelineId,
    timing: Timing,
) -> Result<Timing, Refused> {
    let frame = page != id.pipeline_id;
    if let Some(is_frame) = record.is_frame(id.pipeline_id) &&
        is_frame != frame
    {
        return Err(Refused::new(
            message,
            format!(
                "it said that the page {:?} {} a frame, and the constellation made it {}",
                id.pipeline_id,
                if frame { "is" } else { "is not" },
                if is_frame { "one" } else { "a page at the top" },
            ),
        ));
    }
    // A frame that is late itself is dropped as it is.
    if frame && timing == Timing::InTime {
        return top_page_held(record, message, id.webview_id);
    }
    Ok(timing)
}

/// As [`window_held`], for a message that names the web view in an `Option`: `None` is a message
/// that is for no window (a service worker's), and goes on.
fn optional_window_held(
    record: &ProcessRecord,
    message: &'static str,
    webview: Option<WebViewId>,
) -> Result<(), Refused> {
    webview.map_or(Ok(()), |webview| {
        // A service worker logs and notifies for the window of the page that registered it, for
        // as long as it runs (check 50).
        window_held(record, message, webview).map_err(|refused| {
            refused.asked_by_a_page_if(record.service_worker_outlived_window(webview))
        })
    })
}

/// **Check 26, for a control.** A control of the window (a dialog, a menu, a picker) names the
/// web view and the page that it is for; the pair must be one that the constellation put into the
/// process, as in check 13.
fn control_held(
    record: &ProcessRecord,
    message: &'static str,
    id: &EmbedderControlId,
) -> Result<(), Refused> {
    if record.holds_pipeline_of(id.pipeline_id, id.webview_id) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it spoke for a control of the page {:?} in the window {:?}, which are not a page of its own and its window",
            id.pipeline_id, id.webview_id
        ),
    )
    .asked_by_a_page_if(record.has_gone_from(id.pipeline_id, id.webview_id)))
}

/// **Check 26, for a watch of the position.** The same, for the pair that names a watch.
fn watch_held(
    record: &ProcessRecord,
    message: &'static str,
    id: &GeolocationWatchId,
) -> Result<(), Refused> {
    if record.holds_pipeline_of(id.pipeline_id, id.webview_id) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it spoke for a watch of the page {:?} in the window {:?}, which are not a page of its own and its window",
            id.pipeline_id, id.webview_id
        ),
    )
    .asked_by_a_page_if(record.has_gone_from(id.pipeline_id, id.webview_id)))
}

/// **Check 27, what is the first process's own.** Developer tools and Bluetooth are started by
/// the first process (a content process has neither's channel); a content process that sends one
/// has been taken over, and `OnDevtoolsStarted` would put a port and a token of its choosing in
/// front of the window.
fn first_process_only(message: &'static str) -> Result<(), Refused> {
    Err(Refused::new(
        message,
        "only the first process sends it".to_owned(),
    ))
}

/// **Check 26, the page that sets the tab's own things.** The title, the icon and the load status
/// of a window are those of the page at the top of it, and a message that sets one names only the
/// window. It is passed on only from a process that holds a page at the top of the window that
/// **is the window's page now, or is loading and has not been made it yet** (the constellation
/// says which: `ProcessRecord::activate_top_level`). An iframe has no say in them (a frame of
/// another site, in a process of its own, would set the tab's title), nor has a page that another
/// page took the place of (it is in the session history, and a taken-over process would keep the
/// old tab's name on screen), nor one that was closed (the window rule names it for a few seconds
/// after it was closed, `RELEASED_GRACE`; this one not at all).
///
/// **A late message is not a refusal.** A page sends these, and the next page may take the tab
/// before the first process has read them. A process that holds a page that was left, or that
/// held one that was closed within `RELEASED_GRACE`, is not refused: [`rule`] drops the message.
fn top_page_held(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
) -> Result<Timing, Refused> {
    if let Some(speaks_now) = record.speaks_or_spoke_for_the_top_of(webview) {
        return Ok(match speaks_now {
            true => Timing::InTime,
            false => Timing::TooLate,
        });
    }
    Err(Refused::new(
        message,
        format!(
            "it spoke for the top of the window {webview:?}, and it holds no page there that is the window's page now or is loading (an iframe, a page that was left, or one that was closed)"
        ),
    )
    .asked_by_a_page_if(record.late_for_the_window(webview)))
}

/// **Check 15, the address that comes with an icon** (#1627): an address that a page at the top of
/// the window may give a history entry of its own, not one of any site that the process holds. A
/// late one, of a page that was left or closed a moment ago, is dropped and not counted.
fn address_of_an_icon(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
    url: &ServoUrl,
) -> Result<Timing, Refused> {
    match record.may_give_icon_address(webview, url) {
        Some(true) => Ok(Timing::InTime),
        Some(false) => Ok(Timing::TooLate),
        None => Err(Refused::new(
            message,
            format!(
                "it gave an icon for {url}, which no page of it at the top of the window {webview:?} may say it is at"
            ),
        )
        .asked_by_a_page_if(record.late_for_the_window(webview))),
    }
}

/// **Check 26, the accessibility tree.** An update is the tree of the window's page: it is passed
/// on only from the process that holds the web view's **active top-level page**, for **that
/// page's own tree** (the tree's number is made from the page's), and with an epoch that the
/// constellation set (not above the current one). The window grafts the tree that it is sent
/// into the tab's own, so a process that sent a tree of its own choosing, for a window of which it
/// holds only an iframe, or a page that was left, would be read out to the person as the tab.
fn accessibility_of_the_active_page(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
    tree_id: accesskit::TreeId,
    epoch: Epoch,
) -> Result<(), Refused> {
    if record.may_update_accessibility_tree(webview, tree_id, epoch) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it sent the accessibility tree {tree_id:?}, epoch {}, for the window {webview:?}, and it holds no active top-level page there with that tree and an epoch that the constellation set",
            epoch.0
        ),
    )
    .asked_by_a_page_if(record.late_for_the_window(webview)))
}

/// **Check 28, writing to the clipboard.** A write or a clear is passed on only within
/// [`WRITE_WINDOW`] of an activation of a page of that window, or of a copy or cut command of the
/// window (or a choice in a menu of it). A write is not used up, as the standard's is not: the
/// page's own script holds a write to the same five seconds (`has_transient_activation`), so this
/// is the script's rule, kept where a process that has been taken over cannot skip it. Without it
/// the process writes to the clipboard when it likes: it can replace what the user copied (an
/// address, a password) with its own text.
fn written(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
) -> Result<(), Refused> {
    if record.user_acted_on_webview(webview, WRITE_WINDOW) {
        return Ok(());
    }
    Err(Refused::asked_by_a_page(
        message,
        format!(
            "it wrote to the clipboard, and the user has done nothing to a page of {webview:?} in the last {} s",
            WRITE_WINDOW.as_secs()
        ),
    ))
}

/// **Check 5, the clipboard, read.** What the process says of who reads is believed only as far as
/// the user's acts bear it out.
///
/// * `ClipboardReader::Person`: a paste command (Ctrl+V or Cmd+V, or the window's paste) that the
///   constellation forwarded to a page of the window within [`PASTE_WINDOW`], **used up by the
///   read**: one paste, one read. The window does not ask for the person, so this is all that
///   stands between a process that says "the person reads" and the clipboard. (It used to be
///   "any input event in the last 5 seconds": F3.)
/// * `ClipboardReader::Page(source)`: the document that reads, named by its page, must be a page
///   of this window that the process holds, and it must have been activated (the standard's
///   transient activation: per document) within [`READ_WINDOW`] by an act that no read has used
///   up. The standard's activation is consumed by use, and so is this one: a second read needs a
///   second act, and a read in a timer 4 seconds after a click is refused (F12). The window asks
///   its own questions on top of this (`preck/shell`, rules PG and PA5).
fn read_of_the_clipboard(
    record: &ProcessRecord,
    webview: WebViewId,
    reader: &ClipboardReader,
) -> Result<Timing, Refused> {
    match reader {
        ClipboardReader::Person => {
            if record.use_paste(webview, PASTE_WINDOW) {
                return Ok(Timing::InTime);
            }
            Err(Refused::asked_by_a_page(
                "GetClipboardText",
                format!(
                    "it asked for the clipboard for the person, and no paste command has been given to a page of {webview:?} in the last {} s that an earlier read has not used",
                    PASTE_WINDOW.as_secs()
                ),
            ))
        },
        ClipboardReader::Page(source) => {
            document_that_asks(record, "GetClipboardText", webview, source)?;
            // One that is too late is not passed on, and uses up nothing.
            let shown = record.shown_page(source.pipeline_id, webview);
            if shown_now(record, "GetClipboardText", webview, shown)? == Timing::TooLate {
                return Ok(Timing::TooLate);
            }
            if record.use_activation(source.pipeline_id, webview, READ_WINDOW) {
                return Ok(Timing::InTime);
            }
            Err(Refused::asked_by_a_page(
                "GetClipboardText",
                format!(
                    "the page {:?} asked for the clipboard, and the user has done nothing to that page in the last {} s that an earlier read has not used",
                    source.pipeline_id,
                    READ_WINDOW.as_secs()
                ),
            ))
        },
    }
}

/// **Check 11, the document that asks.** A request for a permission, and a read of the clipboard
/// for a page, name the document that asks by its origin, as text, and the window looks the
/// stored answer up by that text: "always allow" for a site is an answer for that site. A
/// process may name only an origin whose site it holds, in the form that the web serialises it
/// (an opaque origin, `null`, names no site). Without this a content process could ask in the
/// name of another site and be given the answer that the person stored for it.
///
/// **What the process says of the document besides its origin is bounded too** (F3): the page
/// that it names must be one that it holds, in the window that the message names, and `is_frame`
/// must be what the constellation made it (a page at the top of its window is not a frame, an
/// iframe is), because the window words the question by it.
fn document_that_asks(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
    source: &PermissionSource,
) -> Result<(), Refused> {
    if !record.holds_site_of_serialised_origin(&source.origin) {
        let sites = record.sites();
        return Err(Refused::new(
            message,
            format!(
                "it asked in the name of the document {:?}, whose site it does not hold (it holds {})",
                source.origin,
                if sites.is_empty() {
                    "none".to_owned()
                } else {
                    sites.join(", ")
                }
            ),
        ));
    }
    if !record.holds_pipeline_of(source.pipeline_id, webview) {
        return Err(Refused::new(
            message,
            format!(
                "it asked in the name of the page {:?}, which is not a page of its own in the window {webview:?}",
                source.pipeline_id
            ),
        )
        .asked_by_a_page_if(record.has_gone_from(source.pipeline_id, webview)));
    }
    match record.is_frame(source.pipeline_id) {
        // A page that was closed lately is not known any more: it says what it says.
        None => Ok(()),
        Some(is_frame) if is_frame == source.is_frame => Ok(()),
        Some(is_frame) => Err(Refused::new(
            message,
            format!(
                "it said that the page {:?} {} a frame, and the constellation made it {}",
                source.pipeline_id,
                if source.is_frame { "is" } else { "is not" },
                if is_frame {
                    "an iframe"
                } else {
                    "the top of its window"
                }
            ),
        )),
    }
}

/// **Check 29, what follows the user's "allow".** A position and a notification are asked of the
/// window with no question of their own: the page asks the window for the permission first
/// (`RequestPermission`), and the window answers. The first process sees that answer (`rule` wraps
/// the callback), and passes on a request for a position, a watch of the position or a
/// notification only for a window in which the answer was "allow" to a page of this process.
/// Without this a process that has been taken over is given the person's place by the window
/// (which answers positions for every page, `LocationGate`) and can show notifications, with no
/// question. What is not bounded: the answer is for the window and not for the site that was
/// asked, and the person's later "Remove" is not seen (F28).
fn allowed(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
    what: Allowed,
    words: &str,
) -> Result<(), Refused> {
    if record.was_allowed(webview, what) {
        return Ok(());
    }
    Err(Refused::asked_by_a_page(
        message,
        format!(
            "it asked for {words} for the window {webview:?}, and the window has not allowed it to a page of the process"
        ),
    ))
}

/// Whether `record`'s process may send `message` to the embedder, and whether it comes in time.
/// `docs/design/process-broker/398-embedder-messages.md` has a row for each message.
///
/// The record is asked **once** whether the page is shown, and that answer decides about the
/// question, the act of the person and the [`Timing`] alike. Asked twice, a page that was left in
/// between would leave a question open that nobody answers, and one that was shown again would
/// have a question or a read passed on that was never counted.
pub fn check(record: &ProcessRecord, message: &EmbedderMsg) -> Result<Timing, Refused> {
    let name: &'static str = message.into();
    match message {
        // The window shows a page of the process now, and nothing more is checked: what these say
        // is what a page may say by the standard, and what the window does with it is the window's.
        EmbedderMsg::Status(webview, _) |
        EmbedderMsg::MoveTo(webview, _) |
        EmbedderMsg::ResizeTo(webview, _) |
        EmbedderMsg::AllowProtocolHandlerRequest(webview, ..) |
        EmbedderMsg::AllowUnload(webview, _) |
        EmbedderMsg::UnusedMiddlePress(webview, _) |
        EmbedderMsg::NotifyFullscreenStateChanged(webview, true) => {
            return window_shows_it(record, name, *webview);
        },
        // The window opens a tab for this one, so it takes an activation by the person, as new
        // as a write to the clipboard needs, and uses it up: one act opens at most one tab.
        // Without one it is dropped like a late message: an honest page that was busy for longer
        // says it late too. The window opens a file only from a file, so a document that says it
        // is one must have been put at that address.
        EmbedderMsg::MiddleClickedLink(webview, pipeline, link, document, load) => {
            let timing = window_shows_it(record, name, *webview)
                .map_err(not_counted_if_closed(record, *pipeline, *webview))?;
            if timing == Timing::TooLate {
                return Ok(Timing::TooLate);
            }
            if !record.holds_pipeline_of(*pipeline, *webview) {
                return Err(Refused::new(
                    name,
                    format!(
                        "it named the page {pipeline:?}, which is not a page of its own in the window {webview:?}"
                    ),
                )
                .asked_by_a_page_if(record.has_gone_from(*pipeline, *webview)));
            }
            // The constellation passes the origin on to the process of the new tab, which may make
            // the request for it (check 7), so it is not the sender's to choose.
            if let Some(origin) = &load.origin &&
                !record.holds_site_of_origin(origin.immutable())
            {
                return Err(Refused::new(
                    name,
                    format!(
                        "it named the origin {}, whose site it does not hold",
                        origin.immutable().ascii_serialization()
                    ),
                ));
            }
            if document.scheme() == "file" {
                // A page that was closed lately is not known any more: its link is dropped.
                if record.is_frame(*pipeline).is_none() {
                    return Ok(Timing::TooLate);
                }
                let document = ServoUrl::from_url(document.clone());
                if !record.may_navigate_to_fragment_of(*pipeline, &document) {
                    return Err(Refused::asked_by_a_page(
                        name,
                        format!("the page {pipeline:?} said it is a file that it was not put at"),
                    ));
                }
            }
            // Only a process that holds a page of a file has a link to a file to say.
            if link.scheme() == "file" && !record.holds_file_page() {
                return Ok(Timing::TooLate);
            }
            if !record.use_link_act(*webview, WRITE_WINDOW) {
                return Ok(Timing::TooLate);
            }
        },
        EmbedderMsg::NotifyFullscreenStateChanged(webview, false) => {
            return window_shows_it_or_did(record, name, *webview);
        },
        // The window keeps the pictures of cursors by their numbers, and several processes may
        // have a frame in one window: a process names only cursors that it numbered (#1600).
        EmbedderMsg::SetCursor(webview, cursor) => {
            if let Cursor::Image(id) = cursor {
                its_own_cursor(record, name, id)?;
            }
            return window_shows_it(record, name, *webview);
        },
        EmbedderMsg::RegisterCursor(webview, id, ..) => {
            its_own_cursor(record, name, id)?;
            window_held(record, name, *webview)?;
        },
        EmbedderMsg::ClearCursors(webview, ids) => {
            for id in ids {
                its_own_cursor(record, name, id)?;
            }
            window_held(record, name, *webview)?;
        },
        // The window is the process's own, and may show another page by now: these show nothing and
        // ask nobody. The events that a page did not get to are given back when it is left.
        EmbedderMsg::GetWindowRect(webview, _) |
        EmbedderMsg::GetScreenMetrics(webview, _) |
        EmbedderMsg::InputEventsHandled(webview, _) => window_held(record, name, *webview)?,
        // What is the window's own, not an iframe's or a history page's: the title and the icon
        // of the tab (check 26).
        EmbedderMsg::ChangePageTitle(webview, _) => {
            window_held(record, name, *webview)?;
            return top_page_held(record, name, *webview);
        },
        // The window shows an icon on the pages of the site of the address that comes with it,
        // so that address is one that the page may give as its own (check 15).
        EmbedderMsg::SetFavicon(webview, icon) => {
            window_held(record, name, *webview)?;
            if top_page_held(record, name, *webview)? == Timing::TooLate {
                return Ok(Timing::TooLate);
            }
            if let Some((document, _)) = icon {
                let document = ServoUrl::from_url(document.clone());
                return address_of_an_icon(record, name, *webview, &document);
            }
        },
        // The accessibility tree of the window is the active top-level page's (check 26).
        EmbedderMsg::AccessibilityTreeUpdate(webview, update, epoch) => {
            window_held(record, name, *webview)?;
            accessibility_of_the_active_page(record, name, *webview, update.tree_id, *epoch)?;
        },
        #[cfg(feature = "gamepad")]
        EmbedderMsg::PlayGamepadHapticEffect(webview, ..) => {
            return window_shows_it(record, name, *webview);
        },
        #[cfg(feature = "gamepad")]
        EmbedderMsg::StopGamepadHapticEffect(webview, ..) => window_held(record, name, *webview)?,
        EmbedderMsg::ShowConsoleApiMessage(webview, ..) => {
            optional_window_held(record, name, *webview)?;
        },
        EmbedderMsg::ShowSimpleDialog(webview, dialog) => {
            let (SimpleDialogRequest::Alert {
                id, origin, page, ..
            } |
            SimpleDialogRequest::Confirm {
                id, origin, page, ..
            } |
            SimpleDialogRequest::Prompt {
                id, origin, page, ..
            }) = dialog;
            window_held(record, name, *webview).map_err(not_counted_if_closed(
                record,
                id.pipeline_id,
                *webview,
            ))?;
            let timing = control_shown(record, name, id)?;
            if id.webview_id != *webview {
                return Err(Refused::new(
                    name,
                    format!(
                        "it showed a dialog in the window {webview:?} for a control of the window {:?}",
                        id.webview_id
                    ),
                ));
            }
            // The window names the site in the box by this, so it must be one of a site that the
            // process holds (the same rule as a notification's).
            if !record.holds_site_of_serialised_origin(origin) {
                return Err(Refused::new(
                    name,
                    format!(
                        "it showed a dialog in the name of {origin:?}, whose site it does not hold"
                    ),
                ));
            }
            return dialog_of_a_frame(record, name, id, *page, timing);
        },
        EmbedderMsg::ShowEmbedderControl(id, ..) => return control_shown(record, name, id),
        // It takes away what the page itself has shown, also when the page has been left.
        EmbedderMsg::HideEmbedderControl(id) => control_held(record, name, id)?,
        // The clipboard (checks 28 and 5).
        EmbedderMsg::ClearClipboard(webview) | EmbedderMsg::SetClipboardText(webview, _) => {
            window_held(record, name, *webview)?;
            written(record, name, *webview)?;
        },
        // A picture is passed on only if its sizes are those of its pixels and no more than the
        // clipboard takes, and only once for each choice of "Copy picture" in a menu (check 28).
        // The window encodes it on its own thread, which takes long for a large one, so a click
        // alone is not enough, and a choice is used up.
        EmbedderMsg::SetClipboardImage(webview, image) => {
            window_held(record, name, *webview)?;
            if !image.fits() {
                return Err(Refused::new(
                    name,
                    format!(
                        "it said that a picture of {} bytes is {} by {} pixels",
                        image.pixels().len(),
                        image.width,
                        image.height
                    ),
                ));
            }
            let choice = record.use_picture_choice(*webview, WRITE_WINDOW);
            if choice != PictureChoice::InTime {
                // A busy page answers a choice too late; only a process that was taken over
                // sends a picture for none, so that one is counted.
                return Err(Refused::new(
                    name,
                    format!(
                        "it copied a picture, and \"Copy picture\" has not been chosen in a menu of {webview:?} in the last {} s without a picture since",
                        WRITE_WINDOW.as_secs()
                    ),
                )
                .asked_by_a_page_if(choice == PictureChoice::TooLate));
            }
        },
        EmbedderMsg::GetClipboardText(webview, reader, _) => {
            let held = window_held(record, name, *webview);
            match reader {
                ClipboardReader::Person => held?,
                ClipboardReader::Page(source) => {
                    held.map_err(not_counted_if_closed(record, source.pipeline_id, *webview))?
                },
            }
            return read_of_the_clipboard(record, *webview, reader);
        },
        // A permission (check 11, and what follows it, check 29).
        EmbedderMsg::RequestPermission(webview, _feature, source, _) => {
            // A service worker asks in the name of the page that registered it, for as long as
            // it runs (check 50).
            // Only for the window of that page, and for a site that the process holds.
            let outlived = |refused: Refused| {
                refused.asked_by_a_page_if(
                    record.service_worker_outlived_in(source.pipeline_id, *webview) &&
                        record.holds_site_of_serialised_origin(&source.origin),
                )
            };
            window_held(record, name, *webview)
                .map_err(not_counted_if_closed(record, source.pipeline_id, *webview))
                .and_then(|()| document_that_asks(record, name, *webview, source))
                .map_err(outlived)?;
            // One that is too late is not asked, so it opens no question.
            let shown = record.shown_page(source.pipeline_id, *webview);
            if shown_now(record, name, *webview, shown).map_err(outlived)? == Timing::TooLate {
                return Ok(Timing::TooLate);
            }
            if !record.open_question() {
                return Err(Refused::asked_by_a_page(
                    name,
                    format!(
                        "it has {MOST_OPEN_QUESTIONS} questions open that the window has not answered"
                    ),
                ));
            }
        },
        EmbedderMsg::RequestGeolocationPosition(webview, ..) => {
            window_held(record, name, *webview)?;
            allowed(
                record,
                name,
                *webview,
                Allowed::Geolocation,
                "the person's position",
            )?;
        },
        EmbedderMsg::StartGeolocationWatch(watch, ..) => {
            watch_held(record, name, watch)?;
            allowed(
                record,
                name,
                watch.webview_id,
                Allowed::Geolocation,
                "a watch of the person's position",
            )?;
        },
        EmbedderMsg::StopGeolocationWatch(watch) => watch_held(record, name, watch)?,
        EmbedderMsg::ShowNotification(webview, notification) => {
            optional_window_held(record, name, *webview)?;
            // The origin that the window shows with the notification is the process's to say, so
            // it must be one of a site that the process holds (the same rule as a request for a
            // permission, check 11), with a window and with none.
            if !record.holds_site_of_serialised_origin(&notification.origin) {
                return Err(Refused::new(
                    name,
                    format!(
                        "it showed a notification in the name of {:?}, whose site it does not hold",
                        notification.origin
                    ),
                ));
            }
            let allowed_here = match webview {
                Some(webview) => record.was_allowed(*webview, Allowed::Notifications),
                None => record.was_allowed_anywhere(Allowed::Notifications),
            };
            if !allowed_here {
                return Err(Refused::asked_by_a_page(
                    name,
                    "it showed a notification, and the window has not allowed notifications to a page of the process".to_owned(),
                ));
            }
        },
        // Check 27: the first process starts these, not a content process. The load status of a
        // tab is the constellation's to say; a page tells it with `TopLevelHeadParsed` and
        // `LoadFinished`. Which document is the tab's page is the constellation's to say too.
        EmbedderMsg::NotifyLoadStatusChanged(..) |
        EmbedderMsg::NotifyNewDocument(..) |
        EmbedderMsg::TakenByTheWindow(..) |
        EmbedderMsg::OnDevtoolsStarted(..) |
        EmbedderMsg::ClipboardReadRefused(..) |
        EmbedderMsg::RequestDevtoolsConnection(_) |
        EmbedderMsg::GetSelectedBluetoothDevice(..) => first_process_only(name)?,
    }
    // What shows nothing in the tab and asks nobody, or is checked by more than the tab, is never
    // too late.
    Ok(Timing::InTime)
}

/// Answer a message that was not passed on, where its sender waits for an answer: a clipboard
/// read gets an error, a request for a permission gets `NotNow` (this request is refused and the
/// document remembers nothing), a request for a position gets an error, and a question that
/// carries a channel of its own gets the answer that says no.
pub fn answer_refusal(message: EmbedderMsg, reason: &str) {
    match message {
        EmbedderMsg::GetClipboardText(_, _, callback) => {
            let _ = callback.send(Err(format!("refused by the broker: {reason}")));
        },
        EmbedderMsg::RequestPermission(_, _, _, callback) => {
            let _ = callback.send(PermissionAnswer::NotNow);
        },
        EmbedderMsg::RequestGeolocationPosition(_, _, callback) |
        EmbedderMsg::StartGeolocationWatch(_, _, callback) => {
            let _ = callback.send(Err(GeolocationError::permission_denied(format!(
                "refused by the broker: {reason}"
            ))));
        },
        EmbedderMsg::ShowSimpleDialog(_, dialog) => match dialog {
            SimpleDialogRequest::Alert {
                response_sender, ..
            } => {
                let _ = response_sender.send(AlertResponse::Ok);
            },
            SimpleDialogRequest::Confirm {
                response_sender, ..
            } => {
                let _ = response_sender.send(ConfirmResponse::Cancel);
            },
            SimpleDialogRequest::Prompt {
                response_sender, ..
            } => {
                let _ = response_sender.send(PromptResponse::Cancel);
            },
        },
        EmbedderMsg::AllowProtocolHandlerRequest(_, _, sender) |
        EmbedderMsg::RequestDevtoolsConnection(sender) => {
            let _ = sender.send(AllowOrDeny::Deny);
        },
        EmbedderMsg::AllowUnload(_, sender) => {
            let _ = sender.send(AllowOrDeny::Allow);
        },
        EmbedderMsg::GetSelectedBluetoothDevice(_, _, sender) => {
            let _ = sender.send(None);
        },
        EmbedderMsg::GetWindowRect(_, sender) => {
            let _ = sender.send(Default::default());
        },
        EmbedderMsg::GetScreenMetrics(_, sender) => {
            let _ = sender.send(Default::default());
        },
        #[cfg(feature = "gamepad")]
        EmbedderMsg::PlayGamepadHapticEffect(_, _, _, callback) |
        EmbedderMsg::StopGamepadHapticEffect(_, _, callback) => {
            let _ = callback.send(false);
        },
        _ => {},
    }
}

/// A request for a permission, as the window will get it: the answer that the window gives goes
/// through the first process on its way back, so that a later request for a position or a
/// notification can be told from one that the person never allowed (check 29), and so that the
/// question counts as answered (check 11).
/// An error if the first process cannot make the channel; the process is then told "not now".
fn watch_the_answer(
    record: &Arc<ProcessRecord>,
    webview: WebViewId,
    feature: PermissionFeature,
    origin: String,
    callback: GenericCallback<PermissionAnswer>,
) -> Result<GenericCallback<PermissionAnswer>, String> {
    let descriptors = record
        .answers()
        .hold_descriptors(DESCRIPTORS_OF_A_CHANNEL)?;
    let record = Arc::clone(record);
    let what = match feature {
        PermissionFeature::Geolocation => Some(Allowed::Geolocation),
        PermissionFeature::Notifications => Some(Allowed::Notifications),
        _ => None,
    };
    GenericCallback::new(move |answer: Result<PermissionAnswer, _>| {
        let _held = &descriptors;
        record.close_question();
        match answer {
            Ok(answer) => {
                if answer == PermissionAnswer::Allow &&
                    let Some(what) = what
                {
                    record.note_allowed(webview, what);
                }
                if matches!(feature, PermissionFeature::PersistentStorage) {
                    match answer {
                        PermissionAnswer::Allow => record.note_persist_answer(&origin, true),
                        PermissionAnswer::Deny => record.note_persist_answer(&origin, false),
                        PermissionAnswer::NotNow => {},
                    }
                }
                let _ = callback.send(answer);
            },
            // The window went away without an answer: the process is told "not now".
            Err(_) => {
                let _ = callback.send(PermissionAnswer::NotNow);
            },
        }
    })
    .map_err(|error| {
        format!("the first process could not make a channel for the answer: {error:?}")
    })
}

/// What the window is told of a `message` that was refused: nothing, except for a page's read
/// of the clipboard that was refused only for want of an act of the user (check 5). The window
/// shows that the page asked (issue #1061). The read itself is not passed on, so the window has
/// no way to give the text. A read in another document's name is not told (check 11), nor one of
/// a page that the window does not show (check 44), and a page is told of at most once in
/// [`TOLD_AGAIN_AFTER`](crate::record::TOLD_AGAIN_AFTER).
fn told_of_a_refusal(record: &ProcessRecord, message: &EmbedderMsg) -> Option<EmbedderMsg> {
    let EmbedderMsg::GetClipboardText(webview, ClipboardReader::Page(source), _) = message else {
        return None;
    };
    window_held(record, "GetClipboardText", *webview).ok()?;
    document_that_asks(record, "GetClipboardText", *webview, source).ok()?;
    // Check 44: a page that the window does not show has nothing to say in the tab.
    if record.shown_page(source.pipeline_id, *webview) != Shown::Now {
        return None;
    }
    record
        .tell_of_a_refused_read(source.pipeline_id)
        .then(|| EmbedderMsg::ClipboardReadRefused(*webview, source.clone()))
}

/// Check `message` and pass it on, drop it if it comes too late, or refuse it, record the refusal
/// and answer it. A refused read of the clipboard by a page is passed on as the news that it was
/// refused ([`told_of_a_refusal`]).
pub fn rule(record: &Arc<ProcessRecord>, message: EmbedderMsg) -> Option<EmbedderMsg> {
    match check(record, &message) {
        Ok(Timing::TooLate) => {
            answer_refusal(message, "the page has been left");
            None
        },
        Ok(Timing::InTime) => Some(match message {
            // **Check 67:** the window hands this referrer back with the load of the new tab,
            // whose process may then name it.
            EmbedderMsg::MiddleClickedLink(webview, pipeline, link, document, mut load) => {
                load.referrer = load
                    .referrer
                    .filter(|referrer| record.may_give_as_referrer(referrer));
                EmbedderMsg::MiddleClickedLink(webview, pipeline, link, document, load)
            },
            EmbedderMsg::RequestPermission(webview, feature, source, callback) => {
                let origin = source.origin.clone();
                match watch_the_answer(record, webview, feature, origin, callback.clone()) {
                    Ok(watched) => {
                        EmbedderMsg::RequestPermission(webview, feature, source, watched)
                    },
                    Err(reason) => {
                        record.close_question();
                        record.refuse_asked(CHANNEL, "RequestPermission", reason);
                        let _ = callback.send(PermissionAnswer::NotNow);
                        return None;
                    },
                }
            },
            other => other,
        }),
        Err(refused) => {
            record.turn_away(CHANNEL, &refused);
            let told = told_of_a_refusal(record, &message);
            answer_refusal(message, &refused.reason);
            told
        },
    }
}
