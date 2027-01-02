// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rules that the first process applies to what a content process says to the constellation
//! (`ScriptToConstellationMessage`; issue #396, F4 and F10 of `docs/design/process-broker.md`).
//!
//! A content process used to hold a copy of the one sending end that every process shares, and it
//! said which pipeline and which web view it was speaking for, and which others it was speaking
//! of. The constellation believed it. Now the end that a content process holds is its own, and
//! ends in two checks:
//!
//! 1. [`rule`], on the gate's thread, with what the record of the process knows: **the pipeline
//!    that a message is sent for, and its web view, are ones that the constellation put into this
//!    process** (or that the process made a number for, for an iframe of a page that it holds),
//!    the pipelines that a message gives as the sender's own are the sender's, and the addresses
//!    and origins that it names are of sites that it holds.
//! 2. [`rule_named`], on the constellation's thread, with what only the constellation knows (the
//!    pages of other processes): **a browsing context that a message names must be in
//!    the browsing context group of the web view that it is sent for**, which is as far as a page
//!    can reach another by the web platform's own rules (a parent, a child, an opener, a window
//!    that it opened); a page that it names by its pipeline is one of the sender's process, or is
//!    above one of them; an iframe is one that a page of the sender's process embeds; and only a
//!    top-level page closes its web view.
//!
//! `check` and `named` have no wildcard arm: a new kind of message in
//! `ScriptToConstellationMessage` does not compile here until someone has said which of these it
//! is. The table is section 5.7 of the design note.

use std::collections::HashSet;

use embedder_traits::{JavaScriptEvaluationId, MOST_PDF_BYTES, PdfError, PdfRequestId};
use http::header;
use net_traits::request::Referrer;
use servo_base::id::{
    BrowsingContextId, PipelineId, ScriptEventLoopId, TEST_WEBVIEW_ID, WebViewId,
};
use servo_constellation_traits::{
    IFrameLoadInfoWithData, LoadData, LoadOrigin, ScriptToConstellationMessage,
    ServiceWorkerAlgorithm,
};
use servo_url::{ImmutableOrigin, ServoUrl};

use crate::record::{ProcessRecord, Shown, WRITE_WINDOW};
use crate::{Refused, canvas, resource, storage};

/// The channel's name in the log.
pub const CHANNEL: &str = "script-to-constellation";

/// A message of a content process to the constellation, as it is sent: the web view and the
/// pipeline that it says it is for, and the message.
pub type Message = (WebViewId, PipelineId, ScriptToConstellationMessage);

/// The name of a message's variant, for the log. The names are those of the enum.
pub fn variant_name(message: &ScriptToConstellationMessage) -> &'static str {
    message.into()
}

/// **Check 62.** The preference is the first process's own, whatever a content process says of
/// it: no honest page asks for a service worker while it is off (`Navigator.webidl`).
fn service_workers_are_on(message: &'static str) -> Result<(), Refused> {
    if servo_config::pref!(dom_serviceworker_enabled) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        "service workers are switched off".to_owned(),
    ))
}

/// **Check 69.** As check 62: no honest page asks for a connection to client storage while
/// `navigator.storage` is off (`StorageManager.webidl`).
fn the_storage_manager_is_on(message: &'static str) -> Result<(), Refused> {
    if servo_config::pref!(dom_storage_manager_api_enabled) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        "the storage manager is switched off".to_owned(),
    ))
}

fn own_pipeline(
    record: &ProcessRecord,
    message: &'static str,
    pipeline: PipelineId,
) -> Result<(), Refused> {
    if record.holds_pipeline(pipeline) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named {pipeline:?} as its own, and the first process did not put it in it"),
    ))
}

/// The event loop that a message names is the one that the process runs. A thread that has no
/// number (a helper thread) names none.
fn own_event_loop(
    record: &ProcessRecord,
    message: &'static str,
    named: Option<ScriptEventLoopId>,
) -> Result<(), Refused> {
    let Some(named) = named else {
        return Ok(());
    };
    let own = record.event_loop();
    if own == Some(named) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named the event loop {named:?}, and it runs {own:?}"),
    ))
}

fn own_webview(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
) -> Result<(), Refused> {
    if record.holds_webview(webview) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named {webview:?} as its own, and the first process put no page of it in it"),
    ))
}

/// An address that a page may say: of a site that the process holds. The address bar shows what
/// a page says when it changes its history state or its fragment.
fn address_of_a_held_site(
    record: &ProcessRecord,
    message: &'static str,
    url: &ServoUrl,
) -> Result<(), Refused> {
    if record.holds_site_of_url(url) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it named the address {url}, whose site it does not hold (it holds {:?})",
            record.sites()
        ),
    ))
}

/// The address of a history entry that a page makes: of the origin that the page is at (the HTML
/// standard asks no more of it, and no less), not of a site that the process happens to hold.
fn history_address(
    record: &ProcessRecord,
    message: &'static str,
    pipeline: PipelineId,
    url: &ServoUrl,
) -> Result<(), Refused> {
    if record.may_change_history_to(pipeline, url) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it gave {url} as an address of {pipeline:?}, which is not of an origin that the page was at"
        ),
    ))
}

fn origin_of_a_held_site(
    record: &ProcessRecord,
    message: &'static str,
    origin: &ImmutableOrigin,
) -> Result<(), Refused> {
    if record.holds_site_of_origin(origin) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it named the origin {}, whose site it does not hold (it holds {:?})",
            origin.ascii_serialization(),
            record.sites()
        ),
    ))
}

/// The types of a body that the engine's script writes into a load: those of a form
/// (`components/script/dom/html/form_controls/htmlformelement.rs`). The one of
/// `multipart/form-data` goes on with the boundary that the form made.
fn is_type_of_a_form(value: &[u8]) -> bool {
    value == b"application/x-www-form-urlencoded" ||
        value == b"text/plain" ||
        value.starts_with(b"multipart/form-data; boundary=")
}

/// Besides the types of a form, the engine's script writes one more into a load: the type of the
/// text that a `javascript:` address gave, which is loaded as the page
/// (`evaluate_a_javascript_url` in `components/script/event_loop/script_thread.rs`). It goes
/// only with that text, and such a load is not fetched. [`load_data`] holds its address to a site
/// of the sender's.
fn has_only_the_headers_of_the_engine(load: &LoadData) -> bool {
    load.headers.iter().all(|(name, value)| {
        *name == header::CONTENT_TYPE &&
            (is_type_of_a_form(value.as_bytes()) ||
                load.js_eval_result.is_some() &&
                    value.as_bytes() == mime::TEXT_HTML_UTF_8.as_ref().as_bytes())
    })
}

/// **Check 52, what a load of a content process holds.** The constellation hands the headers and
/// the crash report of a load to the process of the new page, which sends the headers to the
/// server and shows the report in place of the page. The engine's script writes the type of a
/// form's body, or of what a `javascript:` address gave, and nothing else; only the constellation
/// writes a crash report, and only the window gives a load other headers.
fn only_what_the_engine_writes(message: &'static str, load: &LoadData) -> Result<(), Refused> {
    if load.crash.is_some() {
        return Err(Refused::new(
            message,
            format!(
                "it made a load of {} with a crash report, which only the first process writes",
                load.url
            ),
        ));
    }
    if !has_only_the_headers_of_the_engine(load) {
        return Err(Refused::new(
            message,
            format!(
                "it made a load of {} with the headers {:?}, and the engine writes only the type \
                 of a form",
                load.url,
                load.headers.keys().collect::<Vec<_>>()
            ),
        ));
    }
    Ok(())
}

/// **Check 46, the person's act.** A load says whether the person's act led to it, which the
/// server is told (`Sec-Fetch-User`). The process's script says so; the first process takes it
/// only if it forwarded an activation to a page of this process within the time that the
/// standard's transient activation lasts.
fn the_act_is_the_persons(record: &ProcessRecord, message: &mut Message) {
    use ScriptToConstellationMessage as M;
    let load = match &mut message.2 {
        M::LoadUrl(load, ..) => load,
        M::ScriptLoadedURLInIFrame(iframe) | M::ScriptNewIFrame(iframe) => &mut iframe.load_data,
        M::CreateAuxiliaryWebView(request) => &mut request.load_data,
        _ => return,
    };
    load.has_transient_activation &= record.person_activated(WRITE_WINDOW);
    // **Check 67:** the referrer of a load is one that the sender may give, because it goes with
    // the load to the process of the new page, which may then name it. A load that the
    // constellation sent this process for an iframe comes back with the referrer of whoever made
    // it.
    if let Some(referrer) = load.referrer.to_url() &&
        !record.may_give_as_referrer(referrer) &&
        !record.was_sent_referrer(referrer)
    {
        load.referrer = Referrer::NoReferrer;
    }
}

/// The pipeline that a load names as its creator, if it names one, is the sender's own; and the
/// origin that it names as its initiator (`LoadOrigin::Script`: the page whose script made the
/// load) is of a site that the sender holds. The constellation passes that origin on to the process
/// that runs the new page, which may make the navigation's request for it (check 7), so it is not
/// the sender's to choose: a process that holds one site could otherwise name another, and have
/// the new page's request made for it, with that site's `Sec-Fetch-Site` and `Origin`.
///
/// A load that no page made is the constellation's own or WebDriver's, and neither is in a content
/// process: one that says so is refused. A process that means a load of no page names an opaque
/// origin ([`LoadData::new_for_no_page`]).
fn load_data(
    record: &ProcessRecord,
    message: &'static str,
    load: &LoadData,
) -> Result<(), Refused> {
    // Only the constellation says that a person made a load (check 8).
    if load.user_navigation {
        return Err(Refused::new(
            message,
            "it sent a load as if a person had made it".to_owned(),
        ));
    }
    only_what_the_engine_writes(message, load)?;
    // The text that a `javascript:` address gave is not fetched: it is the page, at the load's
    // address and in the process of that address's site. The engine writes the address of the
    // document that it replaces, so another site's is the process's own text on that site.
    if load.js_eval_result.is_some() {
        address_of_a_held_site(record, message, &load.url)?;
    }
    // Check 4: the process that runs the page of a `file:` address holds a `file:` page from then
    // on, so only a process that holds one already may ask for one. A redirect and a load from the
    // history are no exception: what a load says of itself is the sender's word. What the person
    // opens does not come from a content process.
    if load.url.scheme() == "file" && !record.holds_file_page() {
        return Err(Refused::new(
            message,
            format!("it made a load of {}, and it holds no file: page", load.url),
        ));
    }
    // No wildcard arm: a new kind of origin does not compile here until someone has said
    // whether a content process may state it.
    match &load.load_origin {
        LoadOrigin::Script(initiator) => {
            origin_of_a_held_site(record, message, initiator.immutable())?
        },
        LoadOrigin::Constellation => {
            return Err(Refused::new(
                message,
                "it said that the first process started the load".to_owned(),
            ));
        },
        LoadOrigin::WebDriver => {
            return Err(Refused::new(
                message,
                "it said that WebDriver started the load".to_owned(),
            ));
        },
    }
    // The first process alone says which load to bring back after a crash.
    if load.before_crash.is_some() {
        return Err(Refused::new(
            message,
            "it gave a load to bring back after a crash".to_owned(),
        ));
    }
    if load.is_initial_about_blank && load.url.as_str() != "about:blank" {
        return Err(Refused::new(
            message,
            format!("it called a load of {} the initial about:blank", load.url),
        ));
    }
    match load.creator_pipeline_id {
        Some(creator) => own_pipeline(record, message, creator),
        None => Ok(()),
    }
}

/// An iframe that a page makes or loads into. The pipeline of the parent is the sender's own, the
/// web view that the iframe is in is the sender's, and the pipeline of the new page is a number
/// that the process made (the namespace is the process's own) and has not used before. The same
/// holds for a new iframe's browsing context; an old one's belongs to the constellation's check.
fn iframe(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
    load: &IFrameLoadInfoWithData,
    new_browsing_context: bool,
) -> Result<(), Refused> {
    own_pipeline(record, message, load.info.parent_pipeline_id)?;
    if load.info.webview_id != webview {
        return Err(Refused::new(
            message,
            format!(
                "it made an iframe in {:?}, and says it is for {webview:?}",
                load.info.webview_id
            ),
        ));
    }
    if !record.made_pipeline(load.info.new_pipeline_id) {
        return Err(Refused::new(
            message,
            format!(
                "it made the new page {:?}, which is not a number of its own",
                load.info.new_pipeline_id
            ),
        ));
    }
    if !record.is_new_frame_page(load.info.new_pipeline_id) {
        return Err(Refused::new(
            message,
            format!(
                "it made the new page {:?}, a number that it has used before",
                load.info.new_pipeline_id
            ),
        ));
    }
    if new_browsing_context && !record.made_browsing_context(load.info.browsing_context_id) {
        return Err(Refused::new(
            message,
            format!(
                "it made the new iframe {:?}, which is not a number of its own",
                load.info.browsing_context_id
            ),
        ));
    }
    if new_browsing_context && !record.is_new_frame(load.info.browsing_context_id) {
        return Err(Refused::new(
            message,
            format!(
                "it made the new iframe {:?}, a number that it has used before",
                load.info.browsing_context_id
            ),
        ));
    }
    // A new iframe is an `about:blank` one (the script then navigates it, and the constellation
    // names the address of that navigation): the address of a page that the process made is not
    // one that it may choose.
    if new_browsing_context && load.load_data.url.as_str() != "about:blank" {
        return Err(Refused::new(
            message,
            format!(
                "it made a new iframe at {}, and a new iframe is an about:blank one",
                load.load_data.url
            ),
        ));
    }
    load_data(record, message, &load.load_data)
}

/// An answer to the constellation's question for a new page for an iframe whose frame, in another
/// process, asked for a load. The process says that it is one with a number, and the
/// constellation then loads what the frame asked for, in the frame's name. So it must be a
/// question that the constellation asked this process, for that iframe, and has not had an answer
/// to: otherwise a process could say when a frame of another site loads.
///
/// The record keeps the questions of a limited number of iframes, and a page may have more that
/// all ask at once. So a refusal is not held against the process (check 50).
fn asked_frame_load(record: &ProcessRecord, load: &IFrameLoadInfoWithData) -> Result<(), Refused> {
    match load.info.frame_request {
        Some(request) if !record.expects_frame_load(load.info.browsing_context_id, request) => {
            Err(Refused::asked_by_a_page(
                "ScriptLoadedURLInIFrame",
                format!(
                    "it answered for a load of the frame {:?} that nobody asked for",
                    load.info.browsing_context_id
                ),
            ))
        },
        _ => Ok(()),
    }
}

/// **Check 44, what the tab shows now**, for the messages that change what a tab shows, open a
/// window for it or show something with it: whether the tab shows the page that one is sent for,
/// and how much is needed for it to go on. `None` for every other message.
///
/// * `AcquireWakeLock` keeps the screen on for as long as the tab shows the page.
/// * `LoadUrl` of a page at the top: the window is asked about it, and shows an address that it
///   cannot open, before the constellation finds that the page is not shown and drops the load. A
///   frame's load goes into the frame, wherever that is, and the window lets it be.
/// * `CreateAuxiliaryWebView`: the window is asked to open one for the tab.
/// * `TraverseHistory` moves the tab. **A page that was just left may**: `history.back()` twice in a
///   row sends the second before the page can hear that the first took it away.
/// * `MediaSessionEvent`: what plays in the tab. **A page that was just left may**: its media are
///   paused when it is left, and the window would show them playing for good.
/// * `ForwardKeyboardScroll` and `FocusRemoteBrowsingContext` scroll another page and move the
///   focus into it. That page may be the one that took the sender's place, so the **sender** is
///   asked about: the constellation does not ask whether the sender is still shown. Who may
///   have the focus moved is its own rule (`keyboard_focus`).
fn shown_and_needed(record: &ProcessRecord, message: &Message) -> Option<(Shown, Shown)> {
    use ScriptToConstellationMessage as M;
    let (webview, pipeline, content) = message;
    match content {
        M::LoadUrl(..) if record.was_made_as_frame(*pipeline) == Some(false) => {
            Some((record.shown_page(*pipeline, *webview), Shown::Now))
        },
        M::CreateAuxiliaryWebView(request) => Some((
            record.shown_page(request.opener_pipeline_id, request.opener_webview_id),
            Shown::Now,
        )),
        M::TraverseHistory(request) => Some((record.shown_in(request.webview_id), Shown::Lately)),
        M::MediaSessionEvent(named, _) => {
            Some((record.shown_page(*named, *webview), Shown::Lately))
        },
        M::AcquireWakeLock(_) => Some((record.shown_page(*pipeline, *webview), Shown::Now)),
        M::ForwardKeyboardScroll(..) | M::FocusRemoteBrowsingContext(..) => {
            Some((record.shown_page(*pipeline, *webview), Shown::Now))
        },
        _ => None,
    }
}

/// Whether `message`, which [`check`] let by, comes too late to be passed on (check 44): it is
/// dropped, answered and not counted.
fn too_late(record: &ProcessRecord, message: &Message) -> bool {
    shown_and_needed(record, message).is_some_and(|(shown, needed)| shown < needed)
}

/// Whether the process that `record` stands for may send `message`: checks 13 to 16
/// ([`check_what_it_names`]) and check 44 ([`shown_and_needed`]).
pub fn check(record: &ProcessRecord, message: &Message) -> Result<(), Refused> {
    check_what_it_names(record, message)?;
    if let Some((Shown::No, _)) = shown_and_needed(record, message) {
        return Err(Refused::new(
            variant_name(&message.2),
            format!(
                "it spoke for {:?} of {:?}, which does not show the page now (it was left, and is in the session history)",
                message.1, message.0
            ),
        )
        // A service worker speaks in the name of the page that registered it (check 50).
        .asked_by_a_page_if(record.service_worker_outlived(message.1)));
    }
    Ok(())
}

/// **Check 64.** A message port router, a broadcast channel router and a new message port are
/// named by the namespace of the thread that made them and a counter, which a process can write
/// for any other process's. What a message gives as the sender's own router, or as a port that the
/// sender has just made, is of a namespace that the constellation gave to the sender.
fn its_own_port_numbers(
    record: &ProcessRecord,
    content: &ScriptToConstellationMessage,
) -> Result<(), Refused> {
    use ScriptToConstellationMessage as M;
    let (router, port) = match content {
        M::NewMessagePortRouter(router, _) |
        M::RemoveMessagePortRouter(router) |
        M::CompleteMessagePortTransfer(router, _) |
        M::MessagePortTransferResult(router, ..) => (router.namespace_id, None),
        M::NewMessagePort(router, port) => (router.namespace_id, Some(port.namespace_id)),
        M::NewBroadcastChannelRouter(router, ..) |
        M::RemoveBroadcastChannelRouter(router, _) |
        M::NewBroadcastChannelNameInRouter(router, ..) |
        M::RemoveBroadcastChannelNameInRouter(router, ..) |
        M::ScheduleBroadcast(router, _) => (router.namespace_id, None),
        _ => return Ok(()),
    };
    if !record.may_name_as_its_own(router) {
        return Err(Refused::new(
            variant_name(content),
            format!("it named a router of {router:?}, a namespace that it was not given"),
        ));
    }
    if let Some(port) = port &&
        !record.may_name_as_its_own(port)
    {
        return Err(Refused::new(
            variant_name(content),
            format!("it made a port of {port:?}, a namespace that it was not given"),
        ));
    }
    Ok(())
}

/// **Check 65.** A process sends a message port on, asks to take it, entangles or disentangles
/// it, or passes it on in a message only if it made the port or the constellation handed it the
/// port, and it has not passed it on since ([`ProcessRecord::holds_port`]). It posts to a port
/// only if [`ProcessRecord::may_post_to`] says so. Else any process could take another's
/// port, with the messages that wait for it. So a process cannot make the number of a port
/// again that it has passed on, nor give one port back in the messages of two ports, which may
/// go to two processes. Nor does it make a number twice ([`ProcessRecord::is_new_port`]).
fn only_ports_that_it_holds(
    record: &ProcessRecord,
    content: &ScriptToConstellationMessage,
) -> Result<(), Refused> {
    use ScriptToConstellationMessage as M;
    // A port number of the process's own that is made or carried takes room until the process
    // disentangles it.
    let mut numbers = HashSet::new();
    content.for_each_carried_port(&mut |port| {
        numbers.insert(port);
    });
    if let M::NewMessagePort(_, port) = content {
        numbers.insert(*port);
    }
    if !numbers.is_empty() && !record.has_room_for_ports(&numbers) {
        return Err(Refused::asked_by_a_page(
            variant_name(content),
            "it makes or carries a port, and the process has as many port numbers as it may have"
                .to_owned(),
        ));
    }
    // Each port is made once: one that was dropped does not come back to its maker.
    if let M::NewMessagePort(_, port) = content &&
        !record.is_new_port(*port)
    {
        return Err(Refused::asked_by_a_page(
            variant_name(content),
            format!("it made {port:?}, a number that it has used already"),
        ));
    }
    let mut not_held = None;
    let mut look = |port| {
        if !record.holds_port(port) {
            not_held = Some(port);
        }
    };
    match content {
        M::NewMessagePort(_, port) | M::MessagePortShipped(port) => look(*port),
        M::CompleteMessagePortTransfer(_, ports) => ports.iter().copied().for_each(look),
        M::EntanglePorts(first, second) => [*first, *second].into_iter().for_each(look),
        // The other port it names need not be its own: the constellation takes it only if the
        // two are entangled.
        M::DisentanglePorts(port, _) => look(*port),
        M::RerouteMessagePort(to, _) => {
            content.for_each_carried_port(&mut look);
            if !record.may_post_to(*to) {
                not_held = Some(*to);
            }
        },
        // Also what `MessagePortTransferResult` gives back. The ports whose transfer it says has
        // ended are held to the router that was sent their messages ([`its_own_port_numbers`]
        // and the constellation).
        _ => content.for_each_carried_port(&mut look),
    }
    match not_held {
        // It does not count towards the end of the process: a way to a process that is not
        // noted yet would end an honest one.
        Some(port) => Err(Refused::asked_by_a_page(
            variant_name(content),
            format!("it named {port:?}, a port that it neither made nor was handed"),
        )),
        None => no_port_given_back_twice(content),
    }
}

/// The part of check 65 about one `MessagePortTransferResult`: no two of the messages that it
/// gives back carry the same port. One message may name a port twice, as its key and as its own
/// number ([`StructuredSerializedData::for_each_port`]).
///
/// [`StructuredSerializedData::for_each_port`]: servo_constellation_traits::StructuredSerializedData::for_each_port
fn no_port_given_back_twice(content: &ScriptToConstellationMessage) -> Result<(), Refused> {
    let ScriptToConstellationMessage::MessagePortTransferResult(_, _, failed) = content else {
        return Ok(());
    };
    let mut in_earlier = HashSet::new();
    for task in failed.values().flat_map(|info| &info.port_message_queue) {
        let mut in_this = HashSet::new();
        task.data.for_each_port(&mut |port| {
            in_this.insert(port);
        });
        if let Some(port) = in_this.iter().find(|port| in_earlier.contains(*port)) {
            return Err(Refused::asked_by_a_page(
                variant_name(content),
                format!("it gave {port:?} back in two messages"),
            ));
        }
        in_earlier.extend(in_this);
    }
    Ok(())
}

/// **Checks 13 to 16** for one message of the process that `record` stands for, on the thread of
/// its gate (the table is section 5.7 of the design note):
///
/// * 13: the pipeline and the web view that the message is sent for are the process's;
/// * 14: a pipeline, web view or event loop that the message gives as the sender's own, is;
/// * 15: an address or an origin that it names is of a site that the process holds, and the
///   address of a history entry is of an origin that the page was at;
/// * 16: the final address of a page (`SetFinalUrl`) is one that the page was put at, or that the
///   network's answer to its navigation named (F10).
///
/// What the message names of another page is [`named`], and the constellation's to check.
fn check_what_it_names(record: &ProcessRecord, message: &Message) -> Result<(), Refused> {
    use ScriptToConstellationMessage as M;
    let (webview, pipeline, content) = message;
    let (webview, pipeline) = (*webview, *pipeline);

    // The logger's messages name no page: they are sent for placeholders, the logger being the
    // one thing of a content process that is not part of a page. A worker's global names its
    // page's pipeline and no web view (`TEST_WEBVIEW_ID`): then the pipeline is all that counts.
    let placeholder = webview == TEST_WEBVIEW_ID && record.holds_pipeline(pipeline);
    if !matches!(content, M::LogEntry(..)) &&
        !placeholder &&
        !record.holds_pipeline_of(pipeline, webview)
    {
        // Not held against the process if it had the page and the constellation closed it (check
        // 50), as at painting's gate.
        return Err(Refused::new(
            variant_name(content),
            format!(
                "it spoke for {pipeline:?} of {webview:?}, a page that the first process did not put in it"
            ),
        )
        .asked_by_a_page_if(record.has_gone_from(pipeline, webview)));
    }

    // A message that names another page (check 17 is the constellation's) is sent by a page that
    // is there: one that the constellation put into this process and has not closed, or an iframe
    // that the process has made a number for and the constellation has not heard of yet (its
    // messages come before the constellation has put it anywhere). The page of a number that was
    // closed is gone, and a page that is not one of the process's has no word about others.
    if !placeholder &&
        !named(content).is_empty() &&
        !record.holds_live_pipeline(pipeline) &&
        !record.made_and_not_given_away(pipeline)
    {
        return Err(Refused::new(
            variant_name(content),
            format!(
                "it asked about other pages for {pipeline:?}, which is a page that the first process has closed or put in another process"
            ),
        ));
    }

    its_own_port_numbers(record, content)?;
    only_ports_that_it_holds(record, content)?;

    match content {
        // Nothing but the sender is in it, or what is in it is the constellation's to check
        // against what it holds (a port, a worker, a router, an evaluation, a question for a PDF).
        M::ConnectSharedWorker(_) | // check 10, by the constellation (`may_start_worker_of`)
        M::CompleteMessagePortTransfer(..) |
        M::MessagePortTransferResult(..) |
        M::NewMessagePort(..) |
        M::NewMessagePortRouter(..) |
        M::RemoveMessagePortRouter(_) |
        M::RerouteMessagePort(..) |
        M::MessagePortShipped(_) |
        M::EntanglePorts(..) |
        M::DisentanglePorts(..) |
        M::RegisterInterest(_) |
        M::UnregisterInterest(_) |
        M::ChangeRunningAnimationsState(_) |
        M::LoadFinished { .. } |
        M::AbortLoadUrl |
        M::StopNavigationForDocumentOpen |
        M::Stopped |
        M::JointSessionHistoryLength(_) |
        M::ActivateDocument |
        M::PostRedirectedToGet |
        M::ResendForm |
        M::TopLevelHeadParsed |
        M::DiscardDocument { .. } |
        M::DiscardLeftPage |
        M::LeftScrolledAt(..) |
        M::FireBeforeUnloadInFrames |
        M::PipelineExited |
        M::ReportMemory(_) |
        M::FinishJavaScriptEvaluation(..) |
        M::FinishSaveAsPdf(..) |
        M::RespondToScreenshotReadinessRequest(_) |
        M::TriggerGarbageCollection |
        M::AcquireWakeLock(_) |
        M::ReleaseWakeLock(_) |
        M::AddTupleToUpgradeInsecureNavigationsSet(_) |
        // The sender's own page. The constellation keeps only frames that the page has.
        M::SetDocumentTreeChildren(_) => Ok(()),
        // A worker's number is held to the process that registered it, and a page and a process
        // have no more than their share of providers (#1600).
        M::RegisterWorkerAnimationFrameProvider(worker, _) => record
            .may_register_animation_provider(*worker, pipeline)
            .map_err(|why| {
                Refused::asked_by_a_page(
                    variant_name(content),
                    format!("it registered a provider of {worker:?}, and {why}"),
                )
            }),
        M::UnregisterWorkerAnimationFrameProvider(worker) |
        M::ChangeWorkerAnimationFrameProviderState(worker, _) => {
            if record.may_name_animation_provider(*worker, pipeline) {
                return Ok(());
            }
            Err(Refused::asked_by_a_page(
                variant_name(content),
                format!(
                    "it named {worker:?}, for which it registered no provider for {pipeline:?}"
                ),
            ))
        },
        // Check 33: the size of the canvas, and how many the process may have. What the canvas
        // thread answers is made the process's own by `rule`.
        M::CreateCanvasPaintThread(size, _) => {
            canvas::creation(record, size.width, size.height).map(|_| ())
        },
        #[cfg(feature = "webgpu")]
        M::RequestAdapter(..) | M::GetWebGPUChan(_) => Ok(()),

        // Pages of other processes of the browsing context group, or iframes of this one, named
        // by the message (the constellation's table, [`named`]).
        M::FocusAncestorBrowsingContextsForFocusingSteps(..) |
        M::FocusRemoteBrowsingContext(..) |
        M::GetTopForBrowsingContext(..) |
        M::GetBrowsingContextInfo(..) |
        M::GetChildBrowsingContextCount(..) |
        M::GetChildBrowsingContextId(..) |
        M::GetDocumentOrigin(..) |
        M::IsCurrentlyFullyActive(..) |
        M::GetDocumentOriginDetails(..) |
        M::RemoveIFrame(..) |
        M::SetFrameTargetSnapshotParams(..) |
        M::IFrameSizes(_) |
        M::ForwardKeyboardScroll(..) |
        M::DiscardTopLevelBrowsingContext => Ok(()),

        // A log line or the report of a panic: the constellation takes a panic's event loop for
        // the one that has crashed.
        M::LogEntry(named, ..) => own_event_loop(record, "LogEntry", *named),

        // Check 62: no service worker is registered or started while they are switched off.
        // Every one of these algorithms would start the manager of the origin's workers.
        M::ServiceWorkerAlgorithm(_) => service_workers_are_on("ServiceWorkerAlgorithm"),

        // The sender's own pipeline.
        M::ServiceWorkerStateUpdateDone(_, named) => {
            own_pipeline(record, "ServiceWorkerStateUpdateDone", *named)
        },
        M::MediaSessionEvent(named, _) => own_pipeline(record, "MediaSessionEvent", *named),
        M::TitleChanged(named, _) => own_pipeline(record, "TitleChanged", *named),
        // Check 41: a visible part is a rectangle. Which frames the sender may say it of is
        // the constellation's to check ([`named`]).
        M::IFrameVisibleParts(parts) => {
            let is_rectangle = parts.iter().filter_map(|part| part.visible_part).all(|rect| {
                [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height]
                    .iter()
                    .all(|value| value.is_finite()) &&
                    rect.size.width >= 0. &&
                    rect.size.height >= 0.
            });
            if is_rectangle {
                return Ok(());
            }
            Err(Refused::new(
                "IFrameVisibleParts",
                "it gave a visible part that is not a rectangle".to_owned(),
            ))
        },
        M::LoadUrl(load, ..) => load_data(record, "LoadUrl", load),
        // Check 15: the constellation answers other pages' processes from this, so the origin is
        // one that the process may have: of a site that it holds, or opaque. An `about:blank`
        // page that a page of another process navigated has the origin of that one, which the
        // constellation named for it. The list of the origins above is the constellation's to
        // check, against its own tree.
        M::SetDocumentOriginDetails(origin, _) => {
            if record.is_initiator_of_blank_page(pipeline, origin.immutable()) {
                return Ok(());
            }
            origin_of_a_held_site(record, "SetDocumentOriginDetails", origin.immutable())
        },
        M::ScriptLoadedURLInIFrame(load) => {
            iframe(record, "ScriptLoadedURLInIFrame", webview, load, false)?;
            asked_frame_load(record, load)
        },
        M::ScriptNewIFrame(load) => iframe(record, "ScriptNewIFrame", webview, load, true),
        M::CreateAuxiliaryWebView(request) => {
            own_pipeline(record, "CreateAuxiliaryWebView", request.opener_pipeline_id)?;
            own_webview(record, "CreateAuxiliaryWebView", request.opener_webview_id)?;
            load_data(record, "CreateAuxiliaryWebView", &request.load_data)
        },
        M::PostMessage {
            source,
            source_origin,
            ..
        } => {
            // The page that posts is the sender's own, and so is the origin that it posts from:
            // the receiver reads it as `event.origin`. The target is the constellation's to check.
            own_pipeline(record, "PostMessage", *source)?;
            origin_of_a_held_site(record, "PostMessage", source_origin)
        },
        M::TraverseHistory(request) => own_webview(record, "TraverseHistory", request.webview_id),
        M::ForwardDOMMessage(dom_message, scope) => {
            own_pipeline(record, "ForwardDOMMessage", dom_message.pipeline_id)?;
            origin_of_a_held_site(record, "ForwardDOMMessage", &dom_message.origin)?;
            address_of_a_held_site(record, "ForwardDOMMessage", scope)
        },

        // Numbers about an entry of the sender's own page. The constellation keeps none for an
        // entry that the history does not have.
        M::KeepEntryScroll(_) => Ok(()),

        // An address or an origin of a site that the process holds.
        M::NavigatedToFragment(url, _, _, _) => {
            if record.may_navigate_to_fragment_of(pipeline, url) {
                return Ok(());
            }
            Err(Refused::new(
                "NavigatedToFragment",
                format!(
                    "it said that {pipeline:?} navigated to {url}, which is not an address that the page was at, but for its fragment"
                ),
            ))
        },
        M::PushHistoryState(state, url, _, _) => {
            resource::history_state_that_is_free(record, "PushHistoryState", state)?;
            history_address(record, "PushHistoryState", pipeline, url)
        },
        M::ReplaceHistoryState(state, url) => {
            resource::history_state_that_is_free(record, "ReplaceHistoryState", state)?;
            history_address(record, "ReplaceHistoryState", pipeline, url)
        },
        M::BroadcastStorageEvent(_, url, ..) => {
            address_of_a_held_site(record, "BroadcastStorageEvent", url)
        },
        M::NewBroadcastChannelRouter(_, _, origin) => {
            origin_of_a_held_site(record, "NewBroadcastChannelRouter", origin)
        },
        M::RemoveBroadcastChannelRouter(_, origin) => {
            origin_of_a_held_site(record, "RemoveBroadcastChannelRouter", origin)
        },
        M::NewBroadcastChannelNameInRouter(_, _, origin) => {
            origin_of_a_held_site(record, "NewBroadcastChannelNameInRouter", origin)
        },
        M::RemoveBroadcastChannelNameInRouter(_, _, origin) => {
            origin_of_a_held_site(record, "RemoveBroadcastChannelNameInRouter", origin)
        },
        M::ScheduleBroadcast(_, broadcast) => {
            origin_of_a_held_site(record, "ScheduleBroadcast", &broadcast.origin)
        },

        // A connection to client storage is for one origin. The rule puts a gate of its own on
        // it (check 69, `storage::gate_connection`).
        M::NewClientStorageConnection(origin, _) => {
            the_storage_manager_is_on("NewClientStorageConnection")?;
            origin_of_a_held_site(record, "NewClientStorageConnection", origin)
        },

        // F10: the address that a page says it was redirected to is not the process's to say.
        // It is the address that the constellation put the page at, or one that the network's
        // answer to the page's navigation named.
        M::SetFinalUrl(url) => {
            if record.may_be_final_url_of(pipeline, url) {
                return Ok(());
            }
            Err(Refused::new(
                "SetFinalUrl",
                format!(
                    "it said that {pipeline:?} was redirected to {url}, which is neither where the first process put the page nor an address that the network's answer to its navigation named"
                ),
            ))
        },
    }
}

/// What a message names of pages that may be in another process.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Named {
    /// A pipeline: a page of the sender's process, or one above such a page (a parent, the parent
    /// of that one, and so on).
    OwnOrAncestor(PipelineId),
    /// A browsing context, in the browsing context group of the web view that the message is for.
    BrowsingContext(BrowsingContextId),
    /// An iframe's browsing context, whose parent page is in the sender's process.
    IFrameOfProcess(BrowsingContextId),
    /// The message closes the web view that it is for; only the top-level page may.
    TopLevelPage,
}

/// What the message names of other pages, for the constellation to check (the other half of the
/// table of section 5.7). The messages that name none give an empty list.
pub fn named(message: &ScriptToConstellationMessage) -> Vec<Named> {
    use ScriptToConstellationMessage as M;
    match message {
        M::FocusAncestorBrowsingContextsForFocusingSteps(context, _) => context
            .iter()
            .map(|context| Named::BrowsingContext(*context))
            .collect(),
        M::FocusRemoteBrowsingContext(context, _) |
        M::GetTopForBrowsingContext(context, _) |
        M::GetChildBrowsingContextCount(context, _) |
        M::GetChildBrowsingContextId(context, ..) => vec![Named::BrowsingContext(*context)],
        M::PostMessage { target, .. } => vec![Named::BrowsingContext(*target)],
        M::GetBrowsingContextInfo(pipeline, _) |
        M::IsCurrentlyFullyActive(pipeline, _) |
        M::ForwardKeyboardScroll(pipeline, ..) |
        M::GetDocumentOrigin(pipeline, _) |
        M::GetDocumentOriginDetails(pipeline, _) => vec![Named::OwnOrAncestor(*pipeline)],
        M::RemoveIFrame(context, _) | M::SetFrameTargetSnapshotParams(context, _) => {
            vec![Named::IFrameOfProcess(*context)]
        },
        M::IFrameSizes(sizes) => sizes
            .iter()
            .map(|size| Named::IFrameOfProcess(size.browsing_context_id))
            .collect(),
        M::IFrameVisibleParts(parts) => parts
            .iter()
            .map(|part| Named::IFrameOfProcess(part.browsing_context_id))
            .collect(),
        // Which page the iframe shows is the constellation's to say, not the message's.
        M::ScriptLoadedURLInIFrame(load) => {
            vec![Named::IFrameOfProcess(load.info.browsing_context_id)]
        },
        M::DiscardTopLevelBrowsingContext => vec![Named::TopLevelPage],

        // The sender's own page, an address, an origin, or nothing of another page: the gate's.
        M::ConnectSharedWorker(_) |
        M::ServiceWorkerStateUpdateDone(..) |
        M::ServiceWorkerAlgorithm(_) |
        M::CompleteMessagePortTransfer(..) |
        M::MessagePortTransferResult(..) |
        M::NewMessagePort(..) |
        M::NewMessagePortRouter(..) |
        M::RemoveMessagePortRouter(_) |
        M::RerouteMessagePort(..) |
        M::MessagePortShipped(_) |
        M::EntanglePorts(..) |
        M::DisentanglePorts(..) |
        M::NewBroadcastChannelRouter(..) |
        M::RemoveBroadcastChannelRouter(..) |
        M::NewBroadcastChannelNameInRouter(..) |
        M::RemoveBroadcastChannelNameInRouter(..) |
        M::ScheduleBroadcast(..) |
        M::NewClientStorageConnection(..) |
        M::RegisterInterest(_) |
        M::UnregisterInterest(_) |
        M::BroadcastStorageEvent(..) |
        M::ChangeRunningAnimationsState(_) |
        M::RegisterWorkerAnimationFrameProvider(..) |
        M::UnregisterWorkerAnimationFrameProvider(_) |
        M::ChangeWorkerAnimationFrameProviderState(..) |
        M::CreateCanvasPaintThread(..) |
        M::LoadFinished { .. } |
        M::LoadUrl(..) |
        M::AbortLoadUrl |
        M::StopNavigationForDocumentOpen |
        M::Stopped |
        M::NavigatedToFragment(..) |
        M::TraverseHistory(_) |
        M::PushHistoryState(..) |
        M::KeepEntryScroll(_) |
        M::ReplaceHistoryState(..) |
        M::JointSessionHistoryLength(_) |
        M::ScriptNewIFrame(_) |
        M::CreateAuxiliaryWebView(_) |
        M::ActivateDocument |
        M::TopLevelHeadParsed |
        M::SetFinalUrl(_) |
        M::PostRedirectedToGet |
        M::ResendForm |
        M::LogEntry(..) |
        M::DiscardDocument { .. } |
        M::DiscardLeftPage |
        M::LeftScrolledAt(..) |
        M::FireBeforeUnloadInFrames |
        M::PipelineExited |
        M::ForwardDOMMessage(..) |
        M::MediaSessionEvent(..) |
        M::TitleChanged(..) |
        M::ReportMemory(_) |
        M::FinishJavaScriptEvaluation(..) |
        M::FinishSaveAsPdf(..) |
        M::RespondToScreenshotReadinessRequest(_) |
        M::TriggerGarbageCollection |
        M::AcquireWakeLock(_) |
        M::ReleaseWakeLock(_) |
        M::AddTupleToUpgradeInsecureNavigationsSet(_) |
        M::SetDocumentOriginDetails(..) |
        M::SetDocumentTreeChildren(_) => Vec::new(),
        #[cfg(feature = "webgpu")]
        M::RequestAdapter(..) | M::GetWebGPUChan(_) => Vec::new(),
    }
}

/// What the constellation knows of its pages: the other half of the rules, where the process's
/// record cannot say. Each answer is about the page that the message is sent for (`source`), whose
/// web view the constellation knows from its own state: the web view that the message itself
/// names is the process's word, and a worker's messages name none. `None` for a page or browsing
/// context that the constellation does not know (it has closed): the message then has no effect,
/// as it did before, and is not a refusal.
pub trait Pages {
    /// Whether `pipeline` is a page of the process of `source`, or is above a page of that
    /// process: the page that holds its frame, the page that holds that one's, and so on.
    fn pipeline_in_process_or_above(
        &self,
        source: PipelineId,
        pipeline: PipelineId,
    ) -> Option<bool>;
    /// Whether browsing context `context` is in the browsing context group of `source`.
    fn browsing_context_in_group(
        &self,
        source: PipelineId,
        context: BrowsingContextId,
    ) -> Option<bool>;
    /// Whether the parent page of iframe `context` is in the same process as `source`.
    fn iframe_in_process_of(&self, source: PipelineId, context: BrowsingContextId) -> Option<bool>;
    /// Whether `source` is the page of the top-level browsing context of its web view.
    fn is_top_level_page(&self, source: PipelineId) -> Option<bool>;
    /// Whether the constellation knows the page `pipeline` (it has not closed it, and it has put
    /// it somewhere). A message that names other pages is sent by a page that it knows.
    fn knows_page(&self, pipeline: PipelineId) -> bool;
    /// Whether `pipeline` is a page that is being closed: its browsing context is gone, and with
    /// it what is above the page, but its process has not said yet that the page has exited.
    fn is_being_closed(&self, pipeline: PipelineId) -> bool;
    /// Whether the page `source` was asked to run the script `evaluation` and has not answered.
    fn was_asked_to_evaluate(
        &self,
        source: PipelineId,
        evaluation: JavaScriptEvaluationId,
    ) -> Option<bool>;
    /// Whether the page `source` was asked for itself as a PDF with `request` and has not
    /// answered.
    fn was_asked_for_pdf(&self, source: PipelineId, request: PdfRequestId) -> Option<bool>;
}

/// If `content` is an answer that only the page that was asked may send: whether `source` was
/// asked ([`Pages`]), and what for.
fn the_question_answered(
    pages: &impl Pages,
    source: PipelineId,
    content: &ScriptToConstellationMessage,
) -> Option<(Option<bool>, String)> {
    match content {
        ScriptToConstellationMessage::FinishJavaScriptEvaluation(evaluation, _) => Some((
            pages.was_asked_to_evaluate(source, *evaluation),
            format!("{evaluation:?}"),
        )),
        ScriptToConstellationMessage::FinishSaveAsPdf(request, _) => Some((
            pages.was_asked_for_pdf(source, *request),
            format!("{request:?}"),
        )),
        _ => None,
    }
}

/// The constellation's half of the checks (check 17): the pages that the message names are ones
/// that the sender may name.
pub fn check_named(pages: &impl Pages, message: &Message) -> Result<(), Refused> {
    let (webview, source, content) = message;
    let names = named(content);
    // Fail closed: the sender of a message that names other pages is a page that the constellation
    // knows. (For a page that it does not know, `None` below would be read as "no effect", and the
    // handlers that do not use the sender would run for any page of any group.) Only a page that
    // is *named* may be unknown, and then the message has no effect.
    if !names.is_empty() && !pages.knows_page(*source) {
        return Err(Refused::new(
            variant_name(content),
            format!(
                "it named other pages for {source:?} (in {webview:?}), a page that the first process has not put anywhere, or has closed"
            ),
        ));
    }
    // Only the page that was asked to run a script, or for itself as a PDF, answers it, and once.
    // What a page that the constellation does not know answers is judged in `rule_named`.
    if let Some((Some(false), what)) = the_question_answered(pages, *source, content) {
        return Err(Refused::new(
            variant_name(content),
            format!("{source:?} was not asked for {what}"),
        ));
    }
    for named in names {
        let (allowed, what) = match named {
            Named::OwnOrAncestor(pipeline) => (
                pages.pipeline_in_process_or_above(*source, pipeline),
                format!(
                    "the page {pipeline:?}, which is neither a page of the process of {source:?} nor above one"
                ),
            ),
            Named::BrowsingContext(context) => (
                pages.browsing_context_in_group(*source, context),
                format!(
                    "the browsing context {context:?}, which is not in the browsing context group of {source:?}"
                ),
            ),
            Named::IFrameOfProcess(context) => (
                pages.iframe_in_process_of(*source, context),
                format!("the iframe {context:?}, whose parent page is not in its process"),
            ),
            Named::TopLevelPage => (
                pages.is_top_level_page(*source),
                format!(
                    "the closing of the web view of {source:?}, which is not its top-level page"
                ),
            ),
        };
        if allowed == Some(false) {
            return Err(Refused::new(
                variant_name(content),
                format!("it named {what}"),
            ));
        }
    }
    Ok(())
}

/// Check a message with [`check_named`] and give it back, or refuse it, record the refusal and
/// answer it. `record` is that of the process that sent it.
///
/// A page that a process has just made an iframe for asks before the constellation has heard of
/// the iframe (its first message comes before the one that introduces it, on the same channel). It
/// is judged as a page of the process that the constellation does know, in the web view that the
/// message is for, which the gate has checked is one of the process's: it may name what that page
/// may, and no more. If the web view that it names is none that the process holds, any web view
/// that it holds will do; a process that holds no page is refused.
///
/// A page that is being closed may still ask about the pages above it ([`Named::OwnOrAncestor`]):
/// it was loading when its frame was removed or its tab was closed. Nothing is above it any more,
/// so it is answered as for a page that is gone, and that is no refusal: the process did nothing
/// wrong.
pub fn rule_named(
    record: &ProcessRecord,
    pages: &impl Pages,
    mut message: Message,
) -> Option<Message> {
    // The message passed the gate before the process was found to break the rules (#1334).
    if record.broke_the_rules() {
        return None;
    }
    let sender = message.1;
    let known = pages.knows_page(sender);
    let judged_as = if known {
        vec![sender]
    } else {
        match record.a_pipeline_of(message.0) {
            Some(held) => vec![held],
            None => record.a_pipeline_of_each_webview(),
        }
    };
    let mut verdict = check_named(pages, &message);
    if !known {
        verdict = judged_as
            .iter()
            .map(|page| {
                message.1 = *page;
                check_named(pages, &message)
            })
            .find(Result::is_ok)
            .unwrap_or(verdict);
        message.1 = sender;
    }
    // The only unknown page whose answer is not refused is one that the record has released: the
    // page has gone. Any other number is one that the constellation never asked.
    if !known &&
        let Some((_, what)) = the_question_answered(pages, sender, &message.2) &&
        (record.holds_live_pipeline(sender) || !record.was_given_pipeline(sender))
    {
        verdict = Err(Refused::new(
            variant_name(&message.2),
            format!("{sender:?} was not asked for {what}"),
        ));
    }
    let asks_above = matches!(named(&message.2).as_slice(), [Named::OwnOrAncestor(_)]);
    // An iframe that the constellation has not heard of is not itself being closed, so it is told
    // what it may be told.
    if asks_above &&
        (known || verdict.is_err()) &&
        !judged_as.is_empty() &&
        judged_as.iter().all(|page| pages.is_being_closed(*page))
    {
        answer_refusal(message.2);
        return None;
    }
    match verdict {
        Ok(()) => Some(message),
        Err(refused) => {
            record.refuse(CHANNEL, refused.message, refused.reason);
            answer_refusal(message.2);
            None
        },
    }
}

/// Answer a message that was not passed on, so that what waits for the answer does not wait for
/// ever: a query for an identifier gets what the constellation gives for an unknown one. What has
/// no one waiting is dropped, and a reply channel in it closes.
pub fn answer_refusal(message: ScriptToConstellationMessage) {
    use ScriptToConstellationMessage as M;
    match message {
        M::GetTopForBrowsingContext(_, reply) => {
            let _ = reply.send(None);
        },
        M::GetBrowsingContextInfo(_, reply) => {
            let _ = reply.send(None);
        },
        M::GetChildBrowsingContextCount(_, reply) => {
            let _ = reply.send(0);
        },
        M::GetChildBrowsingContextId(_, _, reply) => {
            let _ = reply.send(None);
        },
        M::GetDocumentOrigin(_, reply) => {
            let _ = reply.send(None);
        },
        M::GetDocumentOriginDetails(_, reply) => {
            let _ = reply.send(None);
        },
        M::IsCurrentlyFullyActive(_, reply) => {
            let _ = reply.send(false);
        },
        M::RemoveIFrame(_, reply) => {
            let _ = reply.send(());
        },
        M::JointSessionHistoryLength(reply) => {
            let _ = reply.send(0);
        },
        M::CreateAuxiliaryWebView(request) => {
            let _ = request.response_sender.send(None);
        },
        M::CreateCanvasPaintThread(_, reply) => {
            let _ = reply.send(None);
        },
        _ => {},
    }
}

/// Whether the process had the right to send `message`, which was read after its record was
/// closed ([`crate::gate::Late`]).
pub(crate) fn late(record: &ProcessRecord, message: &mut Message) -> bool {
    check(record, message).is_ok()
}

/// Whether a worker's manager process may send `message` to the constellation (check 37, F11 (b)
/// and F21). A manager runs the script of workers, which is as much of a page's as the web
/// platform gives it: message ports, broadcast channels, the animation frames of a dedicated
/// worker, the canvas of an `OffscreenCanvas` (`Exposed=(Window,Worker)`), and the log. It makes no
/// page, loads no address, names no other page and speaks for no window. The shared worker manager
/// used to send through the constellation's own sender, so
/// that a manager that had been taken over said any of the page messages for any page.
///
/// No wildcard arm: a new kind of message does not compile here until someone has said whether a
/// worker sends it.
pub fn worker_may_send(message: &ScriptToConstellationMessage) -> bool {
    use ScriptToConstellationMessage as M;
    match message {
        M::CompleteMessagePortTransfer(..) |
        M::MessagePortTransferResult(..) |
        M::NewMessagePort(..) |
        M::NewMessagePortRouter(..) |
        M::RemoveMessagePortRouter(_) |
        M::RerouteMessagePort(..) |
        M::MessagePortShipped(_) |
        M::EntanglePorts(..) |
        M::DisentanglePorts(..) |
        M::NewBroadcastChannelRouter(..) |
        M::RemoveBroadcastChannelRouter(..) |
        M::NewBroadcastChannelNameInRouter(..) |
        M::RemoveBroadcastChannelNameInRouter(..) |
        M::ScheduleBroadcast(..) |
        M::RegisterWorkerAnimationFrameProvider(..) |
        M::UnregisterWorkerAnimationFrameProvider(_) |
        M::ChangeWorkerAnimationFrameProviderState(..) |
        M::CreateCanvasPaintThread(..) |
        // `navigator.storage` is in workers too (check 69).
        M::NewClientStorageConnection(..) |
        M::LogEntry(..) => true,
        M::ConnectSharedWorker(_) |
        M::ServiceWorkerStateUpdateDone(..) |
        M::ServiceWorkerAlgorithm(_) |
        M::RegisterInterest(_) |
        M::UnregisterInterest(_) |
        M::BroadcastStorageEvent(..) |
        M::ChangeRunningAnimationsState(_) |
        M::LoadFinished { .. } |
        M::LoadUrl(..) |
        M::AbortLoadUrl |
        M::StopNavigationForDocumentOpen |
        M::Stopped |
        M::NavigatedToFragment(..) |
        M::TraverseHistory(_) |
        M::PushHistoryState(..) |
        M::KeepEntryScroll(_) |
        M::ReplaceHistoryState(..) |
        M::JointSessionHistoryLength(_) |
        M::ScriptNewIFrame(_) |
        M::ScriptLoadedURLInIFrame(_) |
        M::CreateAuxiliaryWebView(_) |
        M::ActivateDocument |
        M::TopLevelHeadParsed |
        M::SetFinalUrl(_) |
        M::PostRedirectedToGet |
        M::ResendForm |
        M::DiscardDocument { .. } |
        M::DiscardLeftPage |
        M::LeftScrolledAt(..) |
        M::FireBeforeUnloadInFrames |
        M::PipelineExited |
        M::ForwardDOMMessage(..) |
        M::MediaSessionEvent(..) |
        M::TitleChanged(..) |
        M::ReportMemory(_) |
        M::FinishJavaScriptEvaluation(..) |
        M::FinishSaveAsPdf(..) |
        M::RespondToScreenshotReadinessRequest(_) |
        M::TriggerGarbageCollection |
        M::AcquireWakeLock(_) |
        M::ReleaseWakeLock(_) |
        M::AddTupleToUpgradeInsecureNavigationsSet(_) |
        M::SetDocumentOriginDetails(..) |
        M::SetDocumentTreeChildren(_) |
        M::FocusAncestorBrowsingContextsForFocusingSteps(..) |
        M::FocusRemoteBrowsingContext(..) |
        M::GetTopForBrowsingContext(..) |
        M::GetBrowsingContextInfo(..) |
        M::GetChildBrowsingContextCount(..) |
        M::GetChildBrowsingContextId(..) |
        M::GetDocumentOrigin(..) |
        M::IsCurrentlyFullyActive(..) |
        M::GetDocumentOriginDetails(..) |
        M::RemoveIFrame(..) |
        M::SetFrameTargetSnapshotParams(..) |
        M::IFrameSizes(_) |
        M::IFrameVisibleParts(_) |
        M::ForwardKeyboardScroll(..) |
        M::DiscardTopLevelBrowsingContext |
        M::PostMessage { .. } => false,
        #[cfg(feature = "webgpu")]
        M::RequestAdapter(..) | M::GetWebGPUChan(_) => false,
    }
}

/// The rule of a worker manager's channel to the constellation (check 37): a message that a
/// worker does not send ([`worker_may_send`]) is refused and answered; every other goes through
/// the rules of a page's process ([`rule`]), against what the record of the manager holds: the
/// site of the workers' origin and the pages that connected to it.
pub fn worker_rule(record: &std::sync::Arc<ProcessRecord>, message: Message) -> Option<Message> {
    if worker_may_send(&message.2) {
        // A shared worker goes on to speak for the page that made it after that page has gone.
        // It is refused, and that is not the manager's fault (check 50).
        let breaks_a_rule = !record.has_gone_from(message.1, message.0);
        return rule_as(record, message, breaks_a_rule);
    }
    record.refuse(
        CHANNEL,
        variant_name(&message.2),
        "a worker's manager does not send this message: it is a page's".to_owned(),
    );
    answer_refusal(message.2);
    None
}

/// Say in the body of a load who wrote it, so that the process that later makes the request with
/// it is not blamed for it (issue #835).
fn stamp_bodies(
    record: &std::sync::Arc<ProcessRecord>,
    message: &mut ScriptToConstellationMessage,
) {
    use ScriptToConstellationMessage as M;
    match message {
        M::LoadUrl(load, ..) => record.stamp_body(None, load),
        // A load for an iframe of the sender's page, which the constellation may have sent it.
        M::ScriptLoadedURLInIFrame(load) => {
            record.stamp_body(Some(load.info.browsing_context_id), &mut load.load_data)
        },
        M::ScriptNewIFrame(load) => record.stamp_body(None, &mut load.load_data),
        M::CreateAuxiliaryWebView(request) => record.stamp_body(None, &mut request.load_data),
        _ => {},
    }
}

/// Whether `message` would make a new page for one that the constellation is closing. A new page
/// takes back that the process was told to end (check 50), so a process whose pages are all
/// closing could keep itself. An honest page may do this while it unloads: the message is dropped
/// and is no refusal.
fn makes_a_page_for_a_closing_one(record: &ProcessRecord, message: &Message) -> bool {
    use ScriptToConstellationMessage as M;
    match &message.2 {
        M::ScriptNewIFrame(load) | M::ScriptLoadedURLInIFrame(load) => {
            record.is_closing_pipeline(load.info.parent_pipeline_id)
        },
        M::CreateAuxiliaryWebView(request) => {
            record.is_closing_pipeline(request.opener_pipeline_id)
        },
        M::LoadUrl(..) => record.is_closing_pipeline(message.1),
        // It names no page: the sender could be any number that the process made.
        M::TraverseHistory(_) => record.told_to_end().is_some(),
        _ => false,
    }
}

/// **Check 71.** A PDF is no larger than [`MOST_PDF_BYTES`]. A larger one is refused and counted,
/// and the message goes on without it: the question is still answered, with an error.
fn the_pdf_is_within_bounds(record: &ProcessRecord, message: &mut ScriptToConstellationMessage) {
    if let ScriptToConstellationMessage::FinishSaveAsPdf(_, result) = message &&
        let Ok(pdf) = result &&
        pdf.len() > MOST_PDF_BYTES
    {
        let reason = format!("a PDF of {} bytes, more than {MOST_PDF_BYTES}", pdf.len());
        *result = Err(PdfError::TooLarge);
        record.refuse(CHANNEL, "FinishSaveAsPdf", reason);
    }
}

/// Check `message` and pass it on, or refuse it, record the refusal and answer it.
pub fn rule(record: &std::sync::Arc<ProcessRecord>, message: Message) -> Option<Message> {
    rule_as(record, message, true)
}

/// [`rule`], saying whether a refusal counts towards the end of the process
/// ([`ProcessRecord::refuse_as`]).
fn rule_as(
    record: &std::sync::Arc<ProcessRecord>,
    mut message: Message,
    breaks_a_rule: bool,
) -> Option<Message> {
    use ScriptToConstellationMessage as M;
    match check(record, &message) {
        Ok(()) if too_late(record, &message) => {
            answer_refusal(message.2);
            None
        },
        Ok(()) => {
            if makes_a_page_for_a_closing_one(record, &message) {
                answer_refusal(message.2);
                return None;
            }
            // The worker goes on to speak for the page after it has closed (check 50).
            if let M::ServiceWorkerAlgorithm(ServiceWorkerAlgorithm::StartRegister(_)) = &message.2
            {
                record.note_service_worker_registration(message.1, message.0);
            }
            // A port that the message carries is the receiver's from now on (check 65). Here, not
            // when it is delivered: it may wait in the constellation for long.
            message
                .2
                .for_each_carried_port(&mut |port| record.pass_port_on(port));
            // Noted as the message passes, in the order of the process's messages.
            match &message.2 {
                M::NewMessagePort(_, port) => record.note_port_made(*port),
                // The second port is not taken: the process need not hold it.
                M::DisentanglePorts(port, _) => record.note_port_disentangled(*port),
                M::RegisterWorkerAnimationFrameProvider(worker, _) => {
                    record.note_animation_provider(*worker, message.1)
                },
                M::UnregisterWorkerAnimationFrameProvider(worker) => {
                    record.release_animation_provider(*worker, message.1)
                },
                _ => {},
            }
            the_act_is_the_persons(record, &mut message);
            the_pdf_is_within_bounds(record, &mut message.2);
            // The storage thread is given a callback of the first process, never the process's
            // own end (check 69).
            if let M::NewClientStorageConnection(origin, client) = &mut message.2 {
                match storage::gate_connection(record, origin, client.clone()) {
                    Ok(gated) => *client = gated,
                    Err(refused) => {
                        record.turn_away(CHANNEL, &refused);
                        return None;
                    },
                }
            }
            // The page is at the address of its history entry from now on.
            if let (
                _,
                pipeline,
                M::PushHistoryState(_, url, _, _) | M::ReplaceHistoryState(_, url),
            ) = &message
            {
                record.note_history_address(*pipeline, url);
            }
            match &message.2 {
                M::ScriptNewIFrame(load) => {
                    record.note_frame_page(
                        load.info.new_pipeline_id,
                        Some(load.info.browsing_context_id),
                    );
                    // Noted here, in the order of the process's messages: the frame's script may
                    // change its history before the constellation has heard of the frame. An
                    // answer to the constellation's question has no load of its own.
                    // The page around the frame has its flags from the constellation: the
                    // frame has no fewer, whatever the process states.
                    if load.info.frame_request.is_none() {
                        record.note_blank_page(
                            load.info.new_pipeline_id,
                            load.info.parent_pipeline_id,
                            &load.load_data,
                            load.load_data.creation_sandboxing_flag_set |
                                load.info.target_snapshot_params.sandboxing_flags |
                                record.sandboxing_of(load.info.parent_pipeline_id),
                        );
                    }
                },
                M::ScriptLoadedURLInIFrame(load) => {
                    record.note_frame_page(load.info.new_pipeline_id, None)
                },
                _ => {},
            }
            // A question is answered once.
            if let M::ScriptLoadedURLInIFrame(load) = &message.2 &&
                let Some(request) = load.info.frame_request
            {
                record.use_up_frame_load(load.info.browsing_context_id, request);
            }
            // The answer to a request for a canvas passes through the first process once more,
            // so that the canvas is the process's and its sender is the process's gate (check 33).
            let (webview, pipeline, mut content) = message;
            stamp_bodies(record, &mut content);
            let content = match content {
                M::CreateCanvasPaintThread(size, reply) => {
                    match canvas::interpose_creation(
                        record,
                        size.width.saturating_mul(size.height),
                        reply,
                    ) {
                        Ok(reply) => M::CreateCanvasPaintThread(size, reply),
                        Err(refused) => {
                            record.turn_away(CHANNEL, &refused);
                            return None;
                        },
                    }
                },
                content => content,
            };
            Some((webview, pipeline, content))
        },
        Err(refused) => {
            record.refuse_as(
                CHANNEL,
                refused.message,
                refused.reason,
                breaks_a_rule && refused.counts,
            );
            answer_refusal(message.2);
            None
        },
    }
}
