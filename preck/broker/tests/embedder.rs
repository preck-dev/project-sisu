// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The embedder: what a content process says to the user's window (issue #398, F3 and F12 of
//! `docs/design/process-broker.md`; checks 26 to 29, and checks 5 and 11 as they are since #398).
//!
//! One test for each check, and in the tests of the messages a table with one row for each
//! message, made with the same builder (`every`), so that a message that is added to the engine's
//! `EmbedderMsg` has to be built here (the rule has no wildcard arm, and a test reads
//! `docs/design/process-broker/398-embedder-messages.md` and fails if a message has no row there).
//! Each check was shown to be needed by making it pass everything, alone
//! (`docs/design/process-broker/398-embedder-and-clipboard.md`).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use content_security_policy::sandboxing_directive::SandboxingFlagSet;
use embedder_traits::{
    AlertResponse, AllowOrDeny, ClipboardAction, ClipboardImage, ClipboardReader, ConfirmResponse,
    ConsoleLogLevel, ContextMenuAction, Cursor, CursorMetadata, EmbedderControlId,
    EmbedderControlRequest, EmbedderControlResponse, EmbedderMsg, GeolocationRequestOptions,
    GeolocationWatchId, Image, InputEvent, InputEventAndId, InputEventId, KeyboardEvent, LinkLoad,
    LoadStatus, MouseButton, MouseButtonAction, MouseButtonEvent, MouseMoveEvent, Notification,
    PermissionAnswer, PermissionFeature, PermissionSource, PipelineRect, PromptResponse,
    ProtocolHandlerUpdateRegistration, RegisterOrUnregister, SimpleDialogRequest, TouchEvent,
    TouchEventType, TouchId, TouchPointerType, WebViewPoint,
};
use keyboard_types::{Code, Key, KeyState, Location, Modifiers, NamedKey};
use pixels::PixelFormat;
use preck_broker::embedder::{Timing, input_of_answer};
use preck_broker::{
    Allowed, MOST_OPEN_QUESTIONS, MOST_REFUSALS_IN_WINDOW, PASTE_WINDOW, ProcessRecord,
    READ_WINDOW, RELEASED_GRACE, UserInput, WRITE_WINDOW, embedder,
};
use servo_base::Epoch;
use servo_base::generic_channel::{GenericCallback, GenericSender, GenericSharedMemory, channel};
use servo_base::id::{
    CursorId, Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
use servo_constellation_traits::{LoadData, LoadOrigin};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::{MutableOrigin, ServoUrl};
use webrender_api::IdNamespace;
use webrender_api::units::DevicePoint;

#[path = "support/never_ends.rs"]
mod never_ends;

/// Check 50: what a page's script asks of the window without the person, or too often.
#[test]
fn check_50_a_page_that_asks_the_window_too_much_does_not_end_its_process() {
    let world = world();
    let refused_for_ever = |name: &str| {
        never_ends::never_ends(&world.record, || {
            let asked = message(name, world.webview, world.page);
            assert!(embedder::rule(&world.record, asked).is_none(), "{name}");
        });
    };
    refused_for_ever("SetClipboardText");
    refused_for_ever("RequestGeolocationPosition");

    // Questions that the window has not answered.
    let asked = || message("RequestPermission", world.webview, world.page);
    let open: Vec<_> = (0..MOST_OPEN_QUESTIONS)
        .map(|_| embedder::rule(&world.record, asked()).expect("a question within the bound"))
        .collect();
    refused_for_ever("RequestPermission");
    drop(open);
}

/// Check 50: what names a page that the process had and that was closed longer ago than the grace
/// is refused and does not end the process. What names a page that was put into another process
/// does.
#[test]
fn check_50_a_page_that_has_closed_and_still_asks_the_window_does_not_end_its_process() {
    // `control_held`, `watch_held`, `document_that_asks`, `not_counted_if_closed`.
    let world = world();
    let record = &world.record;
    let given_away = PipelineId::new();
    record.give_away_pipeline(given_away);
    // A window that still holds a page of the process, but one that was left for another site's.
    let left_webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let (left_page, closed_there) = (pipeline(1, 4), pipeline(1, 5));
    let own = url("http://www.own.example/page.html");
    record.hold_pipeline(left_page, left_webview, &own);
    record.hold_pipeline(closed_there, left_webview, &own);
    let long_ago = Instant::now() - RELEASED_GRACE * 2;
    record.leave_tab_at(left_page, long_ago);
    // A frame of the same site, whose number the process made, in a window of its own (#1425).
    let frame_webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let (own_frame, never_a_page) = (PipelineId::new(), PipelineId::new());
    record.hold_pipeline_as(own_frame, frame_webview, &own, true, true);
    // The page closed in a window that shows another page of the process, in one that has no other,
    // in the one that was left, and in the frame's, which has no other.
    let closed = [
        (world.webview, world.frame),
        (world.second_webview, world.second_page),
        (left_webview, closed_there),
        (frame_webview, own_frame),
    ];
    for (_, page) in closed {
        record.release_pipeline_at(page, long_ago);
    }

    let read = |webview, page| {
        let reader = ClipboardReader::Page(source(page, false));
        EmbedderMsg::GetClipboardText(webview, reader, callback())
    };
    let named = |webview, page| {
        [
            "HideEmbedderControl",
            "MiddleClickedLink",
            "RequestPermission",
            "ShowEmbedderControl",
            "ShowSimpleDialog",
            "StartGeolocationWatch",
            "StopGeolocationWatch",
        ]
        .map(|name| message(name, webview, page))
        .into_iter()
        .chain([read(webview, page)])
    };
    let counts = |asked: &EmbedderMsg| {
        let refused = embedder::check(record, asked);
        refused.expect_err(asked.into()).counts
    };
    for (webview, page) in closed {
        for asked in named(webview, page) {
            assert!(!counts(&asked), "{asked:?} of a closed page");
        }
        for asked in named(webview, given_away) {
            assert!(counts(&asked), "{asked:?} of another process's page");
        }
    }
    // A window that the process never held a page of (#1489).
    let never_held = WebViewId::new(PainterId::from(IdNamespace(3)));
    for (_, page) in closed {
        for asked in named(never_held, page) {
            assert!(counts(&asked), "{asked:?} for a window of another process");
        }
    }
    for asked in named(frame_webview, never_a_page) {
        assert!(
            counts(&asked),
            "{asked:?} of a number that was never a page"
        );
    }

    let refused = |page| {
        let asked = EmbedderMsg::StopGeolocationWatch(watch(world.webview, page));
        assert!(embedder::rule(record, asked).is_none());
    };
    never_ends::never_ends(record, || refused(world.frame));
    for _ in 0..MOST_REFUSALS_IN_WINDOW {
        refused(given_away);
    }
    assert!(record.why_to_end(Duration::from_secs(60)).is_some());
}

/// How long a test waits for an answer that must come.
const PATIENCE: Duration = Duration::from_secs(60);

/// The namespace of the pipelines that the process makes for itself.
const OWN_NAMESPACE: u32 = 41;

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

fn pipeline(namespace: u32, index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(namespace),
        index: Index::new(index).expect("an index"),
    }
}

/// A content process that holds one site, with a page at the top of a window and an iframe of it,
/// and what is not its own: a window of another process, and a page of it.
struct World {
    record: Arc<ProcessRecord>,
    /// The window of the process's page.
    webview: WebViewId,
    /// The page at the top of that window.
    page: PipelineId,
    /// An iframe of that page, in the same window.
    frame: PipelineId,
    /// A second page at the top of another window of the same process, as a window that the
    /// page opened is.
    second_page: PipelineId,
    second_webview: WebViewId,
    /// A window of another process and its page.
    foreign_webview: WebViewId,
    foreign_page: PipelineId,
}

fn world() -> World {
    // The namespace of ids is one for each thread, and each test runs on a thread of its own: the
    // thread is the content process's, and makes numbers of its own.
    PipelineNamespace::install(PipelineNamespaceId(OWN_NAMESPACE));
    let record = ProcessRecord::quiet("test");
    record.set_own_namespace(PipelineNamespaceId(OWN_NAMESPACE));
    let webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let second_webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let foreign_webview = WebViewId::new(PainterId::from(IdNamespace(4)));
    let (page, frame, second_page) = (pipeline(1, 1), pipeline(1, 2), pipeline(1, 3));
    record.hold_url(&url("http://www.own.example/page.html"));
    record.hold_pipeline(page, webview, &url("http://www.own.example/page.html"));
    record.hold_pipeline_as(
        frame,
        webview,
        &url("http://www.own.example/frame.html"),
        true,
        true,
    );
    record.hold_pipeline(
        second_page,
        second_webview,
        &url("http://www.own.example/other.html"),
    );
    World {
        record,
        webview,
        page,
        frame,
        second_page,
        second_webview,
        foreign_webview,
        foreign_page: pipeline(1, 500),
    }
}

/// The page at `pipeline` in the process, as the web writes its origin.
fn source(pipeline_id: PipelineId, is_frame: bool) -> PermissionSource {
    PermissionSource {
        origin: "http://www.own.example".to_owned(),
        is_frame,
        pipeline_id,
    }
}

fn control(webview_id: WebViewId, pipeline_id: PipelineId) -> EmbedderControlId {
    EmbedderControlId {
        webview_id,
        pipeline_id,
        index: Epoch(1),
    }
}

fn watch(webview_id: WebViewId, pipeline_id: PipelineId) -> GeolocationWatchId {
    GeolocationWatchId {
        webview_id,
        pipeline_id,
        index: 1,
    }
}

fn callback<T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static>()
-> GenericCallback<T> {
    GenericCallback::new_blocking().expect("a callback").0
}

fn sender<T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static>()
-> GenericSender<T> {
    channel::<T>().expect("a channel").0
}

/// An image of one pixel.
fn image() -> Image {
    Image::new(
        1,
        1,
        Arc::new(GenericSharedMemory::from_bytes(&[0, 0, 0, 0])),
        0..4,
        PixelFormat::RGBA8,
    )
}

/// What a test reads of the answer that a refused message was given: the receiver that the sender
/// of the message belongs to is the test's. Waits for it; there must be one.
fn got<T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static>(
    receiver: &servo_base::generic_channel::GenericReceiver<T>,
) -> T {
    match receiver.try_recv_timeout(PATIENCE) {
        Ok(answer) => answer,
        Err(_) => panic!("no answer in {PATIENCE:?}"),
    }
}

fn answered<T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static>() -> (
    GenericSender<T>,
    servo_base::generic_channel::GenericReceiver<T>,
) {
    channel::<T>().expect("a channel")
}

/// One message of the embedder for each kind that the engine builds without the gamepad: the name
/// that the design note's table gives it, and the message, made for a page `page` of the window
/// `webview` (the page's own origin and its own web view, and the channels of a process).
fn every(webview: WebViewId, page: PipelineId) -> Vec<(&'static str, EmbedderMsg)> {
    let dialog_id = control(webview, page);
    vec![
        ("Status", EmbedderMsg::Status(webview, None)),
        (
            "ChangePageTitle",
            EmbedderMsg::ChangePageTitle(webview, None),
        ),
        (
            "MoveTo",
            EmbedderMsg::MoveTo(webview, webrender_api::units::DeviceIntPoint::new(0, 0)),
        ),
        (
            "ResizeTo",
            EmbedderMsg::ResizeTo(webview, webrender_api::units::DeviceIntSize::new(10, 10)),
        ),
        (
            "ShowSimpleDialog",
            EmbedderMsg::ShowSimpleDialog(
                webview,
                SimpleDialogRequest::Alert {
                    page,
                    origin: "http://www.own.example".to_owned(),
                    id: dialog_id,
                    message: "hello".to_owned(),
                    response_sender: sender::<AlertResponse>(),
                },
            ),
        ),
        (
            "AllowProtocolHandlerRequest",
            EmbedderMsg::AllowProtocolHandlerRequest(
                webview,
                ProtocolHandlerUpdateRegistration {
                    scheme: "web+own".to_owned(),
                    url: url("http://www.own.example/%s"),
                    register_or_unregister: RegisterOrUnregister::Register,
                },
                sender::<AllowOrDeny>(),
            ),
        ),
        (
            "AllowUnload",
            EmbedderMsg::AllowUnload(webview, sender::<AllowOrDeny>()),
        ),
        ("ClearClipboard", EmbedderMsg::ClearClipboard(webview)),
        (
            "GetClipboardText",
            EmbedderMsg::GetClipboardText(webview, ClipboardReader::Person, callback()),
        ),
        (
            "ClipboardReadRefused",
            EmbedderMsg::ClipboardReadRefused(webview, source(page, false)),
        ),
        (
            "SetClipboardText",
            EmbedderMsg::SetClipboardText(webview, "text".to_owned()),
        ),
        (
            "SetClipboardImage",
            EmbedderMsg::SetClipboardImage(webview, ClipboardImage::new(1, 1, &[0; 4])),
        ),
        (
            "RegisterCursor",
            EmbedderMsg::RegisterCursor(
                webview,
                servo_base::id::CursorId::new(),
                image(),
                CursorMetadata {
                    url: url("http://www.own.example/cursor.png").into_url(),
                    hotspot: (0, 0),
                },
            ),
        ),
        (
            "SetCursor",
            EmbedderMsg::SetCursor(webview, Cursor::default()),
        ),
        (
            "UnusedMiddlePress",
            EmbedderMsg::UnusedMiddlePress(webview, press()),
        ),
        (
            "MiddleClickedLink",
            EmbedderMsg::MiddleClickedLink(
                webview,
                page,
                url("http://www.own.example/next.html").into_url(),
                url("http://www.own.example/page.html").into_url(),
                Default::default(),
            ),
        ),
        (
            "SetFavicon",
            EmbedderMsg::SetFavicon(
                webview,
                Some((url("http://www.own.example/page.html").into_url(), image())),
            ),
        ),
        (
            "ClearCursors",
            EmbedderMsg::ClearCursors(webview, Vec::new()),
        ),
        (
            "GetWindowRect",
            EmbedderMsg::GetWindowRect(webview, sender()),
        ),
        (
            "GetScreenMetrics",
            EmbedderMsg::GetScreenMetrics(webview, sender()),
        ),
        (
            "NotifyFullscreenStateChanged",
            EmbedderMsg::NotifyFullscreenStateChanged(webview, true),
        ),
        (
            "NotifyNewDocument",
            EmbedderMsg::NotifyNewDocument(webview, page),
        ),
        (
            "NotifyLoadStatusChanged",
            EmbedderMsg::NotifyLoadStatusChanged(webview, LoadStatus::Started, false),
        ),
        (
            "GetSelectedBluetoothDevice",
            EmbedderMsg::GetSelectedBluetoothDevice(webview, Vec::new(), sender()),
        ),
        (
            "RequestPermission",
            EmbedderMsg::RequestPermission(
                webview,
                PermissionFeature::Notifications,
                source(page, false),
                callback(),
            ),
        ),
        (
            "RequestGeolocationPosition",
            EmbedderMsg::RequestGeolocationPosition(
                webview,
                GeolocationRequestOptions {
                    high_accuracy: false,
                },
                callback(),
            ),
        ),
        (
            "StartGeolocationWatch",
            EmbedderMsg::StartGeolocationWatch(
                watch(webview, page),
                GeolocationRequestOptions {
                    high_accuracy: false,
                },
                callback(),
            ),
        ),
        (
            "StopGeolocationWatch",
            EmbedderMsg::StopGeolocationWatch(watch(webview, page)),
        ),
        (
            "OnDevtoolsStarted",
            EmbedderMsg::OnDevtoolsStarted(Ok(7000), "token".to_owned()),
        ),
        (
            "RequestDevtoolsConnection",
            EmbedderMsg::RequestDevtoolsConnection(sender::<AllowOrDeny>()),
        ),
        (
            "ShowNotification",
            EmbedderMsg::ShowNotification(Some(webview), notification()),
        ),
        (
            "ShowConsoleApiMessage",
            EmbedderMsg::ShowConsoleApiMessage(
                Some(webview),
                ConsoleLogLevel::Log,
                "hello".to_owned(),
            ),
        ),
        (
            "ShowEmbedderControl",
            EmbedderMsg::ShowEmbedderControl(
                control(webview, page),
                PipelineRect {
                    rect: Default::default(),
                    pipeline_id: page,
                },
                EmbedderControlRequest::Tooltip(embedder_traits::TooltipRequest {
                    text: "tip".to_owned(),
                }),
            ),
        ),
        (
            "HideEmbedderControl",
            EmbedderMsg::HideEmbedderControl(control(webview, page)),
        ),
        (
            "InputEventsHandled",
            EmbedderMsg::InputEventsHandled(webview, Vec::new()),
        ),
        (
            "AccessibilityTreeUpdate",
            EmbedderMsg::AccessibilityTreeUpdate(
                webview,
                accesskit::TreeUpdate {
                    nodes: Vec::new(),
                    tree: None,
                    tree_id: accesskit::TreeId::ROOT,
                    focus: accesskit::NodeId(0),
                },
                Epoch(1),
            ),
        ),
    ]
}

fn notification() -> Notification {
    Notification {
        origin: "http://www.own.example".to_owned(),
        title: "title".to_owned(),
        body: "body".to_owned(),
        tag: String::new(),
        language: "en".to_owned(),
        require_interaction: false,
        silent: None,
        icon_url: None,
        icon_resource: None,
        badge_url: None,
        badge_resource: None,
        image_url: None,
        image_resource: None,
        actions: Vec::new(),
    }
}

/// A message by name, for a page of a window, from the list above.
fn message(name: &str, webview: WebViewId, page: PipelineId) -> EmbedderMsg {
    every(webview, page)
        .into_iter()
        .find(|(this, _)| *this == name)
        .unwrap_or_else(|| panic!("no message {name}"))
        .1
}

/// What the rule says of `message`: `Ok`, or the reason that it was refused.
fn says(record: &ProcessRecord, message: &EmbedderMsg) -> Result<(), String> {
    match embedder::check(record, message) {
        Ok(_) => Ok(()),
        Err(refused) => {
            let name: &'static str = message.into();
            assert_eq!(refused.message, name, "the refusal names the message");
            Err(refused.reason)
        },
    }
}

/// The number of an input event, as a press of the middle button is named.
fn press() -> InputEventId {
    InputEventAndId::from(InputEvent::EditingAction(ClipboardAction::Copy)).id
}

fn click() -> UserInput {
    UserInput {
        activation: true,
        ..UserInput::default()
    }
}

fn paste() -> UserInput {
    UserInput {
        paste: true,
        ..UserInput::default()
    }
}

/// Which of the messages need nothing but a window that the process holds a page of.
const WINDOW_ONLY: &[&str] = &[
    "Status",
    "ChangePageTitle",
    "MoveTo",
    "ResizeTo",
    "ShowSimpleDialog",
    "AllowProtocolHandlerRequest",
    "AllowUnload",
    "RegisterCursor",
    "SetCursor",
    "UnusedMiddlePress",
    "SetFavicon",
    "ClearCursors",
    "GetWindowRect",
    "GetScreenMetrics",
    "NotifyFullscreenStateChanged",
    "StopGeolocationWatch",
    "ShowConsoleApiMessage",
    "ShowEmbedderControl",
    "HideEmbedderControl",
    "InputEventsHandled",
];

/// The ones that only the first process sends.
const FIRST_PROCESS_ONLY: &[&str] = &[
    "ClipboardReadRefused",
    "OnDevtoolsStarted",
    "RequestDevtoolsConnection",
    "GetSelectedBluetoothDevice",
    "NotifyLoadStatusChanged",
    "NotifyNewDocument",
];

/// The ones that need more than a window (the clipboard, a permission, what follows an "allow", and
/// the accessibility tree, which is the active top-level page's own).
const MORE_THAN_A_WINDOW: &[&str] = &[
    "ClearClipboard",
    "GetClipboardText",
    "SetClipboardText",
    "SetClipboardImage",
    "RequestPermission",
    "RequestGeolocationPosition",
    "StartGeolocationWatch",
    "ShowNotification",
    "AccessibilityTreeUpdate",
    "MiddleClickedLink",
];

/// The list is of every kind of message that the engine builds without the gamepad (36 of the 38
/// of section 5.6), and each kind is in one class of the three above and in no other.
#[test]
fn every_message_is_built_here_once_and_is_in_one_class() {
    let world = world();
    let all = every(world.webview, world.page);
    let names: Vec<&str> = all.iter().map(|(name, _)| *name).collect();
    let unique: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(names.len(), 36);
    assert_eq!(unique.len(), 36, "{names:?}");
    // Each name is the variant's own name (the one that a refusal carries).
    for (name, message) in &all {
        let variant: &'static str = message.into();
        assert_eq!(*name, variant);
    }
    let classes = [WINDOW_ONLY, FIRST_PROCESS_ONLY, MORE_THAN_A_WINDOW].concat();
    let in_classes: BTreeSet<&str> = classes.iter().copied().collect();
    assert_eq!(
        classes.len(),
        in_classes.len(),
        "a message is in two classes"
    );
    assert_eq!(unique, in_classes);
}

/// Section 5.6 of the design note, on its own page, has a row for each message: the 29 that F3
/// listed, the two that were checked, the two that the list left out (the cursors), the two of the
/// middle button, the news of a refused read (issue #1061), the one for a new document and the
/// copied picture (issue #2575), 38 in all, and 36 of them built here (the other two, the gamepad's, only with its feature).
#[test]
fn section_5_6_of_the_design_note_has_a_row_for_every_message() {
    let section = include_str!("../../../docs/design/process-broker/398-embedder-messages.md");
    // A row of a table whose first cell is one message in backticks.
    let rows: Vec<&str> = section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect();
    let named = |row: &str| -> String {
        row.trim_start_matches("| `")
            .split('`')
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    let row_names: Vec<String> = rows.iter().map(|row| named(row)).collect();
    let unique: BTreeSet<&String> = row_names.iter().collect();
    assert_eq!(
        row_names.len(),
        unique.len(),
        "a message has two rows: {row_names:?}"
    );
    assert_eq!(
        row_names.len(),
        38,
        "29 listed by F3, 2 checked, 2 cursors, 2 of the middle button, the refused read, 1 for a \
         new document, 1 for a picture: {row_names:?}"
    );
    let world = world();
    for (name, _) in every(world.webview, world.page) {
        assert!(
            unique.contains(&name.to_owned()),
            "section 5.6 has no row for {name}"
        );
    }
    for name in ["PlayGamepadHapticEffect", "StopGamepadHapticEffect"] {
        assert!(
            unique.contains(&name.to_owned()),
            "section 5.6 has no row for {name}"
        );
    }
    // The table of the 29 that the first version of the note passed on has exactly 29 rows: the
    // rows between its heading line and the next one.
    let listed = section
        .split("**The 29 that F3 listed")
        .nth(1)
        .expect("the heading of the 29")
        .split("**The two that")
        .next()
        .expect("what follows it");
    let listed_rows = listed
        .lines()
        .filter(|line| line.starts_with("| `"))
        .count();
    assert_eq!(listed_rows, 29);
}

/// Check 26, the window that a message is for: `window_held`, `optional_window_held`,
/// `control_held` and `watch_held` in `src/embedder.rs`.
#[test]
fn check_26_a_message_may_speak_only_for_a_window_the_process_holds_a_page_of() {
    let world = world();
    // For its own window and page, the messages that need only that go on.
    for (name, message) in every(world.webview, world.page) {
        if WINDOW_ONLY.contains(&name) {
            says(&world.record, &message).unwrap_or_else(|reason| panic!("{name}: {reason}"));
        }
    }
    // For the window of another process, every message that names a window is refused, and the
    // refusal names the window. (A page of its own named with the foreign window is a pair that
    // the constellation did not make: refused too.)
    for (name, message) in every(world.foreign_webview, world.foreign_page) {
        if FIRST_PROCESS_ONLY.contains(&name) {
            continue;
        }
        let reason = says(&world.record, &message)
            .expect_err(&format!("{name} for another process's window"));
        assert!(
            reason.contains("holds no page") || reason.contains("not a page of its own"),
            "{name}: {reason}"
        );
    }
    // A window that the process holds, with a page of another window: a control and a watch name
    // the pair, and the pair is not one that the process holds. The messages that name the window
    // only are as before.
    for name in [
        "ShowEmbedderControl",
        "HideEmbedderControl",
        "StartGeolocationWatch",
        "StopGeolocationWatch",
        "ShowSimpleDialog",
    ] {
        let wrong_pair = message(name, world.webview, world.foreign_page);
        let reason = says(&world.record, &wrong_pair)
            .expect_err(&format!("{name} for a page of another window"));
        assert!(reason.contains("not a page of its own"), "{name}: {reason}");
    }
    // A dialog names its window twice, and the two must be one.
    let mismatched = EmbedderMsg::ShowSimpleDialog(
        world.webview,
        SimpleDialogRequest::Confirm {
            page: world.second_page,
            origin: "http://www.own.example".to_owned(),
            id: control(world.second_webview, world.second_page),
            message: "hello".to_owned(),
            response_sender: sender::<ConfirmResponse>(),
        },
    );
    let reason =
        says(&world.record, &mismatched).expect_err("a dialog for another window's control");
    assert!(reason.contains("for a control of the window"), "{reason}");
    // A page that the constellation closed lately is still named for a while (the process has not
    // heard), and a window of a page that is gone for long is not.
    world.record.release_pipeline(world.page);
    world.record.release_pipeline(world.frame);
    assert!(says(&world.record, &message("Status", world.webview, world.page)).is_ok());
    // The messages whose window is optional (a worker's console message, a service worker's
    // notification) go on with none, and are held to the window when they name one.
    let no_window =
        EmbedderMsg::ShowConsoleApiMessage(None, ConsoleLogLevel::Log, "hello".to_owned());
    assert!(says(&world.record, &no_window).is_ok());
    let foreign = EmbedderMsg::ShowConsoleApiMessage(
        Some(world.foreign_webview),
        ConsoleLogLevel::Log,
        "hello".to_owned(),
    );
    assert!(says(&world.record, &foreign).is_err());
    // The refusal is logged, with the channel, and counted.
    let before = world.record.refused();
    let message = message("SetCursor", world.foreign_webview, world.foreign_page);
    assert!(embedder::rule(&world.record, message).is_none());
    assert_eq!(world.record.refused(), before + 1);
    let refusals = world.record.refusals();
    let last = refusals.last().expect("a refusal");
    assert_eq!(last.channel, "embedder");
    assert_eq!(last.message, "SetCursor");
}

/// The window keeps the pictures of cursors by their numbers: a process names only those that it
/// numbered, also in a window that it holds a page of (#1600).
#[test]
fn a_process_names_only_the_cursors_that_it_numbered() {
    let world = world();
    let webview = world.webview;
    let own = CursorId::new();
    let anothers = CursorId {
        namespace_id: PipelineNamespaceId(OWN_NAMESPACE + 1),
        index: own.index,
    };
    let messages = |id| {
        let metadata = CursorMetadata {
            url: url("http://www.own.example/cursor.png").into_url(),
            hotspot: (0, 0),
        };
        [
            EmbedderMsg::RegisterCursor(webview, id, image(), metadata),
            EmbedderMsg::SetCursor(webview, Cursor::Image(id)),
            EmbedderMsg::ClearCursors(webview, vec![own, id]),
        ]
    };
    for message in messages(own) {
        assert!(embedder::rule(&world.record, message).is_some());
    }
    assert_eq!(world.record.refused(), 0);
    for (count, message) in messages(anothers).into_iter().enumerate() {
        assert!(embedder::rule(&world.record, message).is_none());
        assert_eq!(world.record.refused(), count + 1);
    }
}

/// A command of the window is no click on the page, and a link to a file is only said by a
/// process that holds a page of a file. Neither is counted, and neither uses an act up.
#[test]
fn a_middle_clicked_link_is_dropped_without_a_click_or_a_file_page() {
    let world = world();
    let link = message("MiddleClickedLink", world.webview, world.page);
    world.record.note_input(
        world.page,
        UserInput {
            command: true,
            ..Default::default()
        },
    );
    let fate =
        |link: &EmbedderMsg| embedder::check(&world.record, link).map_err(|refused| refused.reason);
    assert_eq!(fate(&link), Ok(Timing::TooLate));

    world.record.note_input(world.page, click());
    let to_a_file = EmbedderMsg::MiddleClickedLink(
        world.webview,
        world.page,
        url("file:///tmp/secret.html").into_url(),
        url("http://www.own.example/page.html").into_url(),
        Default::default(),
    );
    assert_eq!(fate(&to_a_file), Ok(Timing::TooLate));
    assert_eq!(fate(&link), Ok(Timing::InTime));
}

/// A link that was clicked with the middle button opens a tab, so the message is passed on only
/// after an act of the person (issue #1227). Without one it is dropped and not counted.
#[test]
fn a_middle_clicked_link_takes_an_act_of_the_person() {
    let world = world();
    let link = message("MiddleClickedLink", world.webview, world.page);
    let fate = || embedder::check(&world.record, &link).map_err(|refused| refused.reason);
    assert_eq!(fate(), Ok(Timing::TooLate));
    world.record.note_input(world.page, click());
    assert_eq!(fate(), Ok(Timing::InTime));
}

/// One act of the person opens at most one tab. Two clicks that a busy page says afterwards
/// open two, and a link leaves the page its read of the clipboard.
#[test]
fn one_act_of_the_person_passes_one_middle_clicked_link() {
    let world = world();
    let link = message("MiddleClickedLink", world.webview, world.page);
    let fate = || embedder::check(&world.record, &link).map_err(|refused| refused.reason);
    world.record.note_input(world.page, click());
    assert_eq!(fate(), Ok(Timing::InTime));
    assert_eq!(fate(), Ok(Timing::TooLate));
    assert!(
        world
            .record
            .use_activation(world.page, world.webview, WRITE_WINDOW)
    );

    world.record.note_input(world.page, click());
    world.record.note_input(world.page, click());
    assert_eq!(fate(), Ok(Timing::InTime));
    assert_eq!(fate(), Ok(Timing::InTime));
    assert_eq!(fate(), Ok(Timing::TooLate));
}

/// A document is believed to be a file only at an address that it was put at.
#[test]
fn a_middle_clicked_link_is_refused_from_a_false_file_address() {
    let world = world();
    world.record.note_input(world.page, click());
    let link = EmbedderMsg::MiddleClickedLink(
        world.webview,
        world.page,
        url("file:///tmp/secret.html").into_url(),
        url("file:///tmp/page.html").into_url(),
        Default::default(),
    );
    assert!(embedder::check(&world.record, &link).is_err());
}

/// The new tab's request is made for the origin that the message names, so it is one of the
/// sender's (issue #1348).
#[test]
fn a_middle_clicked_link_is_refused_with_the_origin_of_another_site() {
    let world = world();
    world.record.note_input(world.page, click());
    let link_from = |origin: &str| {
        EmbedderMsg::MiddleClickedLink(
            world.webview,
            world.page,
            url("http://www.own.example/next.html").into_url(),
            url("http://www.own.example/page.html").into_url(),
            LinkLoad {
                origin: Some(MutableOrigin::new(url(origin).origin()).snapshot()),
                ..Default::default()
            },
        )
    };
    let other = link_from("http://www.other.example/");
    assert!(embedder::check(&world.record, &other).is_err());
    let own = link_from("http://www.own.example/");
    assert!(embedder::check(&world.record, &own).is_ok());
}

/// Check 27, what only the first process sends: `first_process_only` in `src/embedder.rs`.
#[test]
fn check_27_what_only_the_first_process_sends_is_refused_and_answered() {
    let world = world();
    for name in FIRST_PROCESS_ONLY {
        let reason = says(&world.record, &message(name, world.webview, world.page))
            .expect_err(&format!("{name} from a content process"));
        assert!(
            reason.contains("only the first process"),
            "{name}: {reason}"
        );
    }
    // The two with a channel for the answer are answered: the connection is denied, and no
    // Bluetooth device is chosen.
    let (devtools, devtools_answer) = answered::<AllowOrDeny>();
    let refused = embedder::rule(
        &world.record,
        EmbedderMsg::RequestDevtoolsConnection(devtools),
    );
    assert!(refused.is_none());
    assert_eq!(got(&devtools_answer), AllowOrDeny::Deny);
    let (device, device_answer) = answered::<Option<String>>();
    let refused = embedder::rule(
        &world.record,
        EmbedderMsg::GetSelectedBluetoothDevice(world.webview, Vec::new(), device),
    );
    assert!(refused.is_none());
    assert_eq!(got(&device_answer), None);
    // The port and the token of the developer tools are not put in front of the window.
    let started = EmbedderMsg::OnDevtoolsStarted(Ok(1), "attacker".to_owned());
    assert!(embedder::rule(&world.record, started).is_none());
    assert_eq!(world.record.refused(), 3);
}

/// Check 28 for a picture (issue #2575): its sizes are those of its pixels and within the
/// limit, or the window is given nothing.
#[test]
fn check_28_a_picture_is_passed_on_only_with_sizes_that_fit_its_pixels() {
    let world = world();
    let picture = |width, height, bytes| {
        EmbedderMsg::SetClipboardImage(
            world.webview,
            ClipboardImage::new(width, height, &vec![0; bytes]),
        )
    };
    copy_picture_chosen(&world);
    says(&world.record, &picture(2, 3, 24)).unwrap_or_else(|reason| panic!("{reason}"));
    copy_picture_chosen(&world);
    for (width, height, bytes) in [(2, 3, 23), (2, 3, 25), (0, 3, 0), (u32::MAX, u32::MAX, 4)] {
        let reason = says(&world.record, &picture(width, height, bytes))
            .expect_err(&format!("{width} by {height} of {bytes} bytes"));
        assert!(reason.contains("pixels"), "{reason}");
    }
    assert_eq!(ClipboardImage::byte_length(8192, 8192), Some(256 << 20));
    assert_eq!(ClipboardImage::byte_length(8192, 8193), None);
}

/// The person chooses `action` in the menu of the world's page.
fn chosen(world: &World, action: ContextMenuAction) {
    let answer = EmbedderControlResponse::ContextMenu(Some(action));
    world
        .record
        .note_input(world.page, input_of_answer(&answer));
}

fn copy_picture_chosen(world: &World) {
    chosen(world, ContextMenuAction::CopyImage);
}

/// Check 28 for a picture: one choice of "Copy picture" lets one picture by. Nothing else does.
#[test]
fn check_28_a_picture_takes_its_own_choice_in_the_menu_and_uses_it_up() {
    let world = world();
    let picture = || message("SetClipboardImage", world.webview, world.page);
    // Whether the refusal counts against the process.
    let refused_and = |why: &str, counted: bool| {
        let before = world.record.counted_refusals();
        assert!(
            embedder::rule(&world.record, picture()).is_none(),
            "{why}: passed on"
        );
        let after = before + usize::from(counted);
        assert_eq!(world.record.counted_refusals(), after, "{why}");
        let refusals = world.record.refusals();
        let reason = &refusals.last().expect(why).reason;
        assert!(reason.contains("has not been chosen"), "{why}: {reason}");
    };
    // One that nobody chose is what a taken-over process sends.
    let refused = |why: &str| refused_and(why, true);
    refused("nothing done");
    world.record.note_input(world.page, click());
    refused("a click alone");
    chosen(&world, ContextMenuAction::CopyImageLink);
    refused("another choice");

    copy_picture_chosen(&world);
    says(&world.record, &picture()).unwrap_or_else(|reason| panic!("{reason}"));
    refused("a second picture for one choice");
    // The choice still lets text be written, as any choice does.
    says(
        &world.record,
        &message("SetClipboardText", world.webview, world.page),
    )
    .unwrap_or_else(|reason| panic!("{reason}"));

    // The choice is for the window that the menu was in, and does not last.
    copy_picture_chosen(&world);
    let elsewhere = message("SetClipboardImage", world.second_webview, world.second_page);
    assert!(says(&world.record, &elsewhere).is_err());
    let answer = EmbedderControlResponse::ContextMenu(Some(ContextMenuAction::CopyImage));
    world.record.note_input_at(
        world.page,
        input_of_answer(&answer),
        Instant::now() - WRITE_WINDOW - Duration::from_secs(2),
    );
    // A page that was busy answers a choice too late: that is not held against it.
    refused_and("an old choice", false);
    refused("a second late picture for one choice");
}

/// Check 28, writing to the clipboard: `written` in `src/embedder.rs`.
#[test]
fn check_28_the_clipboard_is_written_only_after_the_user_acted_on_the_window() {
    let world = world();
    for name in ["SetClipboardText", "ClearClipboard"] {
        let write = || message(name, world.webview, world.page);
        let reason = says(&world.record, &write()).expect_err(&format!("{name}, no act yet"));
        assert!(reason.contains("done nothing"), "{name}: {reason}");
    }
    // An act of the user on another window does not count.
    world.record.note_input(world.second_page, click());
    assert!(
        says(
            &world.record,
            &message("SetClipboardText", world.webview, world.page)
        )
        .is_err()
    );
    assert!(
        says(
            &world.record,
            &message("SetClipboardText", world.second_webview, world.second_page)
        )
        .is_ok()
    );
    // A click on any page of the window counts (a write names the window, not the page), and a
    // write does not use it up: the page's script holds a write to the same five seconds.
    world.record.note_input(world.frame, click());
    for _ in 0..3 {
        for name in ["SetClipboardText", "ClearClipboard"] {
            says(&world.record, &message(name, world.webview, world.page))
                .unwrap_or_else(|reason| panic!("{name}: {reason}"));
        }
    }
    // Seven seconds later it does not.
    world.record.note_input_at(
        world.frame,
        click(),
        Instant::now() - WRITE_WINDOW - Duration::from_secs(2),
    );
    assert!(
        says(
            &world.record,
            &message("SetClipboardText", world.webview, world.page)
        )
        .is_err()
    );
    // A copy or a cut of the window, and a choice in its menu, let the page write too. A paste
    // does not.
    world.record.note_input(world.page, paste());
    assert!(
        says(
            &world.record,
            &message("ClearClipboard", world.webview, world.page)
        )
        .is_err()
    );
    world.record.note_input(
        world.page,
        UserInput {
            command: true,
            ..UserInput::default()
        },
    );
    assert!(
        says(
            &world.record,
            &message("ClearClipboard", world.webview, world.page)
        )
        .is_ok()
    );
    // A refused write is logged and counted, and has no answer to wait for.
    let idle = world.record.refused();
    let write = message(
        "SetClipboardText",
        world.foreign_webview,
        world.foreign_page,
    );
    assert!(embedder::rule(&world.record, write).is_none());
    assert_eq!(world.record.refused(), idle + 1);
}

/// What the constellation notes of an input event: `input_of` in `src/embedder.rs`.
#[test]
fn what_kind_of_act_an_input_event_of_the_user_is() {
    let point = WebViewPoint::Device(DevicePoint::new(1.0, 1.0));
    let key = |state, key, modifiers| {
        InputEvent::Keyboard(KeyboardEvent::new_without_event(
            state,
            key,
            Code::KeyV,
            Location::Standard,
            modifiers,
            false,
            false,
        ))
    };
    let letter = |text: &str| Key::Character(text.to_owned());
    let only_activation = UserInput {
        activation: true,
        ..UserInput::default()
    };
    let both = UserInput {
        activation: true,
        paste: true,
        command: false,
        picture: false,
    };
    let nothing = UserInput::default();

    // A mouse button goes down: an activation. It goes up: nothing (one press is one act).
    let mouse = |action| {
        InputEvent::MouseButton(MouseButtonEvent::new(action, MouseButton::Primary, point))
    };
    assert_eq!(
        embedder::input_of(&mouse(MouseButtonAction::Down)),
        only_activation
    );
    assert_eq!(embedder::input_of(&mouse(MouseButtonAction::Up)), nothing);
    // A touch ends: an activation; it starts or moves: nothing.
    let touch = |event_type| {
        InputEvent::Touch(TouchEvent::new(
            event_type,
            TouchId(1),
            point,
            TouchPointerType::Touch,
        ))
    };
    assert_eq!(
        embedder::input_of(&touch(TouchEventType::Up)),
        only_activation
    );
    assert_eq!(embedder::input_of(&touch(TouchEventType::Down)), nothing);
    assert_eq!(embedder::input_of(&touch(TouchEventType::Move)), nothing);
    // A key goes down: an activation, unless it is Escape or a modifier. It goes up: nothing.
    assert_eq!(
        embedder::input_of(&key(KeyState::Down, letter("a"), Modifiers::empty())),
        only_activation
    );
    assert_eq!(
        embedder::input_of(&key(KeyState::Up, letter("a"), Modifiers::empty())),
        nothing
    );
    for named in [
        NamedKey::Escape,
        NamedKey::Shift,
        NamedKey::Control,
        NamedKey::Meta,
    ] {
        assert_eq!(
            embedder::input_of(&key(KeyState::Down, Key::Named(named), Modifiers::empty())),
            nothing,
            "{named:?}"
        );
    }
    assert_eq!(
        embedder::input_of(&key(
            KeyState::Down,
            Key::Named(NamedKey::Enter),
            Modifiers::empty()
        )),
        only_activation
    );
    // Ctrl+V and Cmd+V, in either case: an activation and a paste. V alone and Ctrl+C are not.
    for modifiers in [
        Modifiers::CONTROL,
        Modifiers::META,
        Modifiers::CONTROL | Modifiers::SHIFT,
    ] {
        for text in ["v", "V"] {
            assert_eq!(
                embedder::input_of(&key(KeyState::Down, letter(text), modifiers)),
                both,
                "{modifiers:?} {text}"
            );
        }
    }
    assert_eq!(
        embedder::input_of(&key(KeyState::Down, letter("v"), Modifiers::empty())),
        only_activation
    );
    assert_eq!(
        embedder::input_of(&key(KeyState::Down, letter("c"), Modifiers::CONTROL)),
        only_activation
    );
    assert_eq!(
        embedder::input_of(&key(KeyState::Up, letter("v"), Modifiers::CONTROL)),
        nothing
    );
    // The window's own commands: paste is a paste, copy and cut are commands, and none of them is
    // an activation (a menu is not the page).
    assert_eq!(
        embedder::input_of(&InputEvent::EditingAction(ClipboardAction::Paste)),
        paste()
    );
    for action in [ClipboardAction::Copy, ClipboardAction::Cut] {
        assert_eq!(
            embedder::input_of(&InputEvent::EditingAction(action)),
            UserInput {
                command: true,
                ..UserInput::default()
            }
        );
    }
    // A move of the pointer is no act.
    assert_eq!(
        embedder::input_of(&InputEvent::MouseMove(MouseMoveEvent::new(point))),
        nothing
    );
}

/// Check 5, the clipboard read for the person: `read_of_the_clipboard` and
/// `ProcessRecord::use_paste`.
#[test]
fn check_5_the_person_reads_only_after_a_paste_and_a_paste_is_one_read() {
    let world = world();
    let read = || message("GetClipboardText", world.webview, world.page);
    // No act at all, and a click: the person does not read (before #398 any act in the last five
    // seconds was enough, and the first process believed the process that said "the person").
    let reason = says(&world.record, &read()).expect_err("nothing was done");
    assert!(reason.contains("no paste command"), "{reason}");
    world.record.note_input(world.page, click());
    assert!(says(&world.record, &read()).is_err(), "a click is no paste");
    // A paste, given to any page of the window, is one read.
    world.record.note_input(world.frame, paste());
    assert!(says(&world.record, &read()).is_ok());
    let reason = says(&world.record, &read()).expect_err("the paste is used up");
    assert!(reason.contains("no paste command"), "{reason}");
    // A paste given to a page of another window of the process is not for this window.
    world.record.note_input(world.second_page, paste());
    assert!(says(&world.record, &read()).is_err());
    assert!(
        says(
            &world.record,
            &message("GetClipboardText", world.second_webview, world.second_page)
        )
        .is_ok()
    );
    // A paste older than the window is not one, and a new one is.
    world.record.note_input_at(
        world.page,
        paste(),
        Instant::now() - PASTE_WINDOW - Duration::from_secs(1),
    );
    assert!(says(&world.record, &read()).is_err());
    world.record.note_input(world.page, paste());
    assert!(says(&world.record, &read()).is_ok());
    // The refusal is answered with an error that says the broker refused it.
    let (callback, answer) =
        GenericCallback::<Result<String, String>>::new_blocking().expect("a callback");
    let refused = embedder::rule(
        &world.record,
        EmbedderMsg::GetClipboardText(world.webview, ClipboardReader::Person, callback),
    );
    assert!(refused.is_none());
    let error = got(&answer).expect_err("an error");
    assert!(error.contains("broker"), "{error}");
}

/// Check 5, the clipboard read for a page: `read_of_the_clipboard` and
/// `ProcessRecord::use_activation`. The page test of the window has the same cases
/// (`preck/shell/tests/permission_page.rs`).
#[test]
fn check_5_a_page_reads_only_with_its_own_unused_activation_and_not_four_seconds_later() {
    let world = world();
    let read = |page: PipelineId, webview: WebViewId, is_frame: bool| {
        let (callback, _answer) =
            GenericCallback::<Result<String, String>>::new_blocking().expect("a callback");
        EmbedderMsg::GetClipboardText(
            webview,
            ClipboardReader::Page(source(page, is_frame)),
            callback,
        )
    };
    let top = || read(world.page, world.webview, false);
    let reason = says(&world.record, &top()).expect_err("no act yet");
    assert!(reason.contains("done nothing"), "{reason}");

    // A click on the page: one read, and then the click is used up (consumed by use).
    world.record.note_input(world.page, click());
    assert!(says(&world.record, &top()).is_ok());
    let reason = says(&world.record, &top()).expect_err("the click is used up");
    assert!(reason.contains("has not used"), "{reason}");
    // A second click is a second activation.
    world.record.note_input(world.page, click());
    assert!(says(&world.record, &top()).is_ok());

    // The activation is the document's: a click on the page does not let its iframe read, nor the
    // page of another window (per document).
    world.record.note_input(world.page, click());
    assert!(says(&world.record, &read(world.frame, world.webview, true)).is_err());
    assert!(
        says(
            &world.record,
            &read(world.second_page, world.second_webview, false)
        )
        .is_err()
    );
    // ... and the page of this window cannot be named with another window's number.
    assert!(
        says(
            &world.record,
            &read(world.page, world.second_webview, false)
        )
        .is_err()
    );
    assert!(says(&world.record, &top()).is_ok());

    // F12: a read in a timer four seconds after a click is refused; one a second after it is not.
    world
        .record
        .note_input_at(world.page, click(), Instant::now() - Duration::from_secs(4));
    assert!(READ_WINDOW < Duration::from_secs(4));
    let reason = says(&world.record, &top()).expect_err("a read four seconds after a click");
    assert!(reason.contains("has not used"), "{reason}");
    world
        .record
        .note_input_at(world.page, click(), Instant::now() - Duration::from_secs(1));
    assert!(READ_WINDOW > Duration::from_secs(1));
    assert!(says(&world.record, &top()).is_ok());

    // A paste is not an activation of the page's own (a paste command from the window), and a
    // copy is not either.
    world.record.note_input(
        world.page,
        UserInput {
            paste: true,
            command: true,
            ..UserInput::default()
        },
    );
    assert!(says(&world.record, &top()).is_err());

    // The document that reads is held to check 11 first: another site's origin is refused with
    // the activation unused.
    world.record.note_input(world.page, click());
    let other_site = EmbedderMsg::GetClipboardText(
        world.webview,
        ClipboardReader::Page(PermissionSource {
            origin: "https://shop.other.example".to_owned(),
            is_frame: false,
            pipeline_id: world.page,
        }),
        callback(),
    );
    assert!(says(&world.record, &other_site).is_err());
    assert!(
        says(&world.record, &top()).is_ok(),
        "the refusal used nothing up"
    );
}

/// Issue #1061: the window is told of a page's read that is refused for want of an act, so
/// that it can show that the page asked. It gets the document and no way to answer, at most
/// once a second for a page, and nothing of a read in another document's name.
#[test]
fn a_page_read_refused_for_want_of_an_act_is_told_to_the_window_and_no_other_refusal_is() {
    let world = world();
    let read = |reader: ClipboardReader| {
        let (callback, answer) =
            GenericCallback::<Result<String, String>>::new_blocking().expect("a callback");
        let passed = embedder::rule(
            &world.record,
            EmbedderMsg::GetClipboardText(world.webview, reader, callback),
        );
        (passed, answer)
    };
    let own = || ClipboardReader::Page(source(world.page, false));
    let other = ClipboardReader::Page(PermissionSource {
        origin: "https://shop.other.example".to_owned(),
        is_frame: false,
        pipeline_id: world.page,
    });
    assert!(read(other).0.is_none(), "another document's name");
    assert!(read(ClipboardReader::Person).0.is_none(), "no paste");

    let (passed, answer) = read(own());
    match passed {
        Some(EmbedderMsg::ClipboardReadRefused(webview, told)) => {
            assert_eq!(webview, world.webview);
            assert_eq!(told.pipeline_id, world.page);
        },
        other => panic!("{:?}", other.as_ref().map(<&'static str>::from)),
    }
    assert!(answer.recv().expect("an answer").is_err());
    let (passed, answer) = read(own());
    assert!(passed.is_none(), "told twice within a second");
    assert!(answer.recv().expect("an answer").is_err());
    thread::sleep(Duration::from_millis(1100));
    assert!(read(own()).0.is_some(), "a second later");

    // Check 44: nothing is told of a page that the window has not shown for a while.
    thread::sleep(Duration::from_millis(1100));
    let long_ago = Instant::now()
        .checked_sub(RELEASED_GRACE + Duration::from_secs(1))
        .expect("a time before now");
    world.record.leave_tab_at(world.page, long_ago);
    assert!(read(own()).0.is_none(), "a page in the session history");
    world.record.enter_tab(world.page);

    // A read that has its act goes on as itself.
    world.record.note_input(world.page, click());
    assert!(matches!(
        read(own()).0,
        Some(EmbedderMsg::GetClipboardText(..))
    ));
}

/// Check 11, what a process may say about the document that asks for a permission, besides its
/// origin: `document_that_asks`, `ProcessRecord::is_frame` and `open_question`.
#[test]
fn check_11_the_page_and_the_frame_flag_of_a_permission_request_are_the_constellations() {
    let world = world();
    let ask = |webview: WebViewId, page: PipelineId, is_frame: bool| {
        EmbedderMsg::RequestPermission(
            webview,
            PermissionFeature::Camera,
            source(page, is_frame),
            callback(),
        )
    };
    // The page at the top of its window, an iframe of it: each as what the constellation made it.
    assert!(says(&world.record, &ask(world.webview, world.page, false)).is_ok());
    assert!(says(&world.record, &ask(world.webview, world.frame, true)).is_ok());
    // A frame that says it is the page, and a page that says it is a frame: the window would word
    // the question for the wrong document.
    let reason = says(&world.record, &ask(world.webview, world.frame, false)).expect_err("a frame");
    assert!(reason.contains("is not a frame"), "{reason}");
    let reason = says(&world.record, &ask(world.webview, world.page, true)).expect_err("a page");
    assert!(reason.contains("is a frame"), "{reason}");
    // A page that it does not hold, and one that is in another of its windows, in the name of
    // this one: refused.
    let reason = says(
        &world.record,
        &ask(world.webview, world.foreign_page, false),
    )
    .expect_err("a page of another process");
    assert!(reason.contains("not a page of its own"), "{reason}");
    assert!(says(&world.record, &ask(world.webview, world.second_page, false)).is_err());
    // The window that it speaks for is the one that it holds (check 26).
    assert!(
        says(
            &world.record,
            &ask(world.foreign_webview, world.page, false)
        )
        .is_err()
    );
    // A refused request is answered `NotNow`, so that the document remembers nothing.
    let (callback, answer) =
        GenericCallback::<PermissionAnswer>::new_blocking().expect("a callback");
    let refused = embedder::rule(
        &world.record,
        EmbedderMsg::RequestPermission(
            world.webview,
            PermissionFeature::Camera,
            source(world.frame, false),
            callback,
        ),
    );
    assert!(refused.is_none());
    assert_eq!(got(&answer), PermissionAnswer::NotNow);
}

/// Check 11, how many questions of a process the window has open at once: `open_question`, and
/// the answer's way back through the first process (`watch_the_answer`).
#[test]
fn check_11_a_process_has_at_most_so_many_questions_open() {
    let world = world();
    let ask = || {
        let (callback, answer) =
            GenericCallback::<PermissionAnswer>::new_blocking().expect("a callback");
        (
            EmbedderMsg::RequestPermission(
                world.webview,
                PermissionFeature::Camera,
                source(world.page, false),
                callback,
            ),
            answer,
        )
    };
    let mut open = Vec::new();
    // The number is sixteen, written out: a question 16 is let by, and a question 17 is refused.
    assert_eq!(MOST_OPEN_QUESTIONS, 16);
    for number in 1..=16 {
        let (message, answer) = ask();
        let Some(EmbedderMsg::RequestPermission(_, _, _, window_side)) =
            embedder::rule(&world.record, message)
        else {
            panic!("question {number} is allowed");
        };
        open.push((window_side, answer));
    }
    // The seventeenth is refused, and answered, with no question put to the window.
    let (message, answer) = ask();
    assert!(embedder::rule(&world.record, message).is_none());
    assert_eq!(got(&answer), PermissionAnswer::NotNow);
    let refusals = world.record.refusals();
    assert!(
        refusals
            .last()
            .expect("a refusal")
            .reason
            .contains("questions open"),
        "{refusals:#?}"
    );
    // The window answers one: the process gets the answer, and may ask again.
    let (window_side, answer) = open.pop().expect("a question");
    window_side
        .send(PermissionAnswer::Deny)
        .expect("the answer goes back");
    assert_eq!(got(&answer), PermissionAnswer::Deny);
    // The count goes down on the router thread of the first process, as the answer passes it:
    // the process may ask again as soon as it has been answered.
    let (message, _answer) = ask();
    assert!(
        embedder::rule(&world.record, message).is_some(),
        "a question closes when the window answers it"
    );
}

/// Check 29, what follows the person's "allow": `allowed` in `src/embedder.rs` and
/// `watch_the_answer`.
#[test]
fn check_29_a_position_and_a_notification_follow_only_an_allow_that_the_window_gave() {
    let world = world();
    let position = || message("RequestGeolocationPosition", world.webview, world.page);
    let start = || message("StartGeolocationWatch", world.webview, world.page);
    let notify = || message("ShowNotification", world.webview, world.page);
    // Nothing was allowed: no position, no watch, no notification. A watch may be stopped.
    for (name, message) in [
        ("RequestGeolocationPosition", position()),
        ("StartGeolocationWatch", start()),
        ("ShowNotification", notify()),
    ] {
        let reason = says(&world.record, &message).expect_err(name);
        assert!(reason.contains("has not allowed"), "{name}: {reason}");
    }
    assert!(
        says(
            &world.record,
            &message("StopGeolocationWatch", world.webview, world.page)
        )
        .is_ok()
    );

    // The window answers a request for the geolocation: "not now" and "deny" change nothing.
    let ask = |feature| {
        let (callback, answer) =
            GenericCallback::<PermissionAnswer>::new_blocking().expect("a callback");
        let message = EmbedderMsg::RequestPermission(
            world.webview,
            feature,
            source(world.page, false),
            callback,
        );
        let Some(EmbedderMsg::RequestPermission(_, _, _, window_side)) =
            embedder::rule(&world.record, message)
        else {
            panic!("a question that is allowed");
        };
        (window_side, answer)
    };
    for no in [PermissionAnswer::NotNow, PermissionAnswer::Deny] {
        let (window_side, answer) = ask(PermissionFeature::Geolocation);
        window_side.send(no).expect("the answer goes back");
        assert_eq!(got(&answer), no);
        assert!(says(&world.record, &position()).is_err(), "{no:?}");
    }
    // An "allow" for another feature does not allow it.
    let (window_side, answer) = ask(PermissionFeature::Camera);
    window_side
        .send(PermissionAnswer::Allow)
        .expect("the answer goes back");
    assert_eq!(got(&answer), PermissionAnswer::Allow);
    assert!(says(&world.record, &position()).is_err());
    // An "allow" for the geolocation allows a position and a watch in that window, not in
    // another, and not a notification.
    let (window_side, answer) = ask(PermissionFeature::Geolocation);
    window_side
        .send(PermissionAnswer::Allow)
        .expect("the answer goes back");
    assert_eq!(got(&answer), PermissionAnswer::Allow);
    assert!(says(&world.record, &position()).is_ok());
    assert!(says(&world.record, &start()).is_ok());
    assert!(says(&world.record, &notify()).is_err());
    assert!(
        says(
            &world.record,
            &message(
                "RequestGeolocationPosition",
                world.second_webview,
                world.second_page
            )
        )
        .is_err()
    );
    // A watch is named by its page and window, which are held (check 26) and which the "allow"
    // was for.
    let foreign_watch = message("StartGeolocationWatch", world.webview, world.foreign_page);
    assert!(says(&world.record, &foreign_watch).is_err());
    // A notification follows an "allow" for notifications, in that window; one that is for no
    // window (a service worker's) follows an "allow" of any window of the process.
    let none_window = || EmbedderMsg::ShowNotification(None, notification());
    assert!(says(&world.record, &none_window()).is_err());
    let (window_side, answer) = ask(PermissionFeature::Notifications);
    window_side
        .send(PermissionAnswer::Allow)
        .expect("the answer goes back");
    assert_eq!(got(&answer), PermissionAnswer::Allow);
    assert!(says(&world.record, &notify()).is_ok());
    assert!(says(&world.record, &none_window()).is_ok());
    let elsewhere = message("ShowNotification", world.second_webview, world.second_page);
    assert!(says(&world.record, &elsewhere).is_err());
    // The refusals are answered where the sender waits: a position gets an error.
    let (callback, answer) =
        GenericCallback::<embedder_traits::GeolocationResult>::new_blocking().expect("a callback");
    let refused = embedder::rule(
        &world.record,
        EmbedderMsg::RequestGeolocationPosition(
            world.second_webview,
            GeolocationRequestOptions {
                high_accuracy: false,
            },
            callback,
        ),
    );
    assert!(refused.is_none());
    let error = got(&answer).err().expect("an error");
    assert!(error.message.contains("broker"), "{}", error.message);
}

/// The tree of the page `page`, as the window's accessibility tree is grafted: its number is made
/// from the page's number.
fn tree_of(page: PipelineId) -> accesskit::TreeId {
    accesskit::TreeId::from(page)
}

/// An update of the accessibility tree `tree_id` for `webview`, with the epoch `epoch`.
fn tree_update(webview: WebViewId, tree_id: accesskit::TreeId, epoch: u32) -> EmbedderMsg {
    EmbedderMsg::AccessibilityTreeUpdate(
        webview,
        accesskit::TreeUpdate {
            nodes: Vec::new(),
            tree: None,
            tree_id,
            focus: accesskit::NodeId(0),
        },
        Epoch(epoch),
    )
}

/// A record of a process that holds `pages` (a page, and whether it is an iframe), all in
/// `webview`, and nothing else.
fn record_of(webview: WebViewId, pages: &[(PipelineId, bool)]) -> Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    record.set_own_namespace(PipelineNamespaceId(OWN_NAMESPACE));
    record.hold_url(&url("http://www.own.example/page.html"));
    for (page, is_frame) in pages {
        record.hold_pipeline_as(
            *page,
            webview,
            &url("http://www.own.example/page.html"),
            *is_frame,
            true,
        );
    }
    record
}

/// Whether the rule drops the message `name` for the window `webview`: it does not pass it on,
/// and does not count a refusal.
fn dropped(record: &Arc<ProcessRecord>, name: &str, webview: WebViewId, page: PipelineId) -> bool {
    let before = record.refused();
    let passed = embedder::rule(record, message(name, webview, page));
    passed.is_none() && record.refused() == before
}

/// Check 26, a late message (issue #695): a page sends its title, the next page takes the
/// tab, and the first process reads the message then. It is not passed on and not counted.
#[test]
fn check_26_a_late_title_of_a_page_that_lost_the_tab_is_dropped_and_not_counted() {
    let world = world();
    let (webview, page, next) = (world.webview, world.page, pipeline(1, 10));
    for name in ["ChangePageTitle", "SetFavicon"] {
        // The next page is in the same process: its messages are the tab's, so what comes from
        // the process is passed on, as before.
        let same = record_of(webview, &[(page, false), (next, false)]);
        same.activate_top_level(page, Epoch(1));
        same.activate_top_level(next, Epoch(2));
        assert!(
            embedder::rule(&same, message(name, webview, page)).is_some(),
            "{name}: the process still has the tab"
        );

        // The next page is in another process, and the constellation keeps the old one in the
        // session history.
        let left = record_of(webview, &[(page, false)]);
        left.activate_top_level(page, Epoch(1));
        assert!(
            embedder::rule(&left, message(name, webview, page)).is_some(),
            "{name}: in time"
        );
        left.leave_top_level(page);
        assert!(dropped(&left, name, webview, page), "{name}: left");
        // And then closes it.
        left.release_pipeline(page);
        assert!(dropped(&left, name, webview, page), "{name}: left, closed");

        // The next page is in another process, and the old one is closed at once: the first,
        // empty page of a window, or one whose navigation was not finished.
        let closed = record_of(webview, &[(page, false)]);
        closed.release_pipeline(page);
        assert!(dropped(&closed, name, webview, page), "{name}: closed");

        // A process that never had the tab is refused: it held an iframe of it, also one that
        // was closed just now.
        let frame = record_of(webview, &[(world.frame, true)]);
        for closed_too in [false, true] {
            if closed_too {
                frame.release_pipeline(world.frame);
            }
            let before = frame.refused();
            assert!(embedder::rule(&frame, message(name, webview, page)).is_none());
            assert_eq!(frame.refused(), before + 1, "{name}: an iframe");
        }
        // And so is one that had the tab longer than the grace ago.
        let long_ago = record_of(webview, &[(page, false), (world.frame, true)]);
        long_ago.release_pipeline_at(page, Instant::now() - Duration::from_secs(11));
        let before = long_ago.refused();
        assert!(embedder::rule(&long_ago, message(name, webview, page)).is_none());
        assert_eq!(long_ago.refused(), before + 1, "{name}: long ago");

        // Having had one window's tab says nothing about another window, of which the process
        // holds an iframe: with the page left, and with it closed.
        let (other, frame_there) = (world.second_webview, pipeline(1, 20));
        let two = record_of(webview, &[(page, false)]);
        two.hold_pipeline_as(
            frame_there,
            other,
            &url("http://www.own.example/frame.html"),
            true,
            true,
        );
        two.activate_top_level(page, Epoch(1));
        two.leave_top_level(page);
        for closed_too in [false, true] {
            if closed_too {
                two.release_pipeline(page);
            }
            let before = two.refused();
            assert!(embedder::rule(&two, message(name, other, frame_there)).is_none());
            assert_eq!(two.refused(), before + 1, "{name}: another window");
        }
    }
}

/// Check 15, the address that comes with an icon (issue #1627): the window shows the icon on the
/// pages of that address's site, so it is one that the page may give a history entry of its own.
#[test]
fn check_15_the_address_of_an_icon_is_one_that_its_page_may_say_it_is_at() {
    let world = world();
    let (webview, page) = (world.webview, world.page);
    let icon = |webview, address: &str| {
        EmbedderMsg::SetFavicon(webview, Some((url(address).into_url(), image())))
    };
    let record = record_of(webview, &[(page, false)]);
    record.activate_top_level(page, Epoch(1));
    // A second site that the process holds, by a page in another window.
    let bank = "http://bank.example/";
    record.hold_url(&url(bank));
    record.hold_pipeline(world.second_page, world.second_webview, &url(bank));

    let pushed = "http://www.own.example/pushed";
    record.note_history_address(page, &url(pushed));
    for own in ["http://www.own.example/another/path", pushed] {
        assert!(
            embedder::rule(&record, icon(webview, own)).is_some(),
            "{own}"
        );
    }
    assert!(embedder::rule(&record, EmbedderMsg::SetFavicon(webview, None)).is_some());

    // A blank popup that its opener writes with `document.open()` is at the opener's address.
    let (popup, popup_webview) = (
        pipeline(1, 20),
        WebViewId::new(PainterId::from(IdNamespace(3))),
    );
    let mut blank = LoadData::new_for_no_page(url("about:blank"));
    blank.load_origin = LoadOrigin::Script(
        MutableOrigin::new(url("http://www.own.example/page.html").origin()).snapshot(),
    );
    record.note_blank_page(popup, page, &blank, SandboxingFlagSet::empty());
    record.hold_pipeline(popup, popup_webview, &url("about:blank"));
    let lent = "http://www.own.example/page.html";
    assert!(embedder::rule(&record, icon(popup_webview, lent)).is_some());
    assert_eq!(record.refused(), 0);

    for (refused, other) in [
        "http://cdn.own.example/a",
        "about:blank",
        "data:text/html,a",
        "file:///tmp/x",
        bank,
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            embedder::rule(&record, icon(webview, other)).is_none(),
            "{other}"
        );
        assert_eq!(record.refused(), refused + 1, "{other}");
    }

    // The next page of the window is loading: the old page's icon is late, not refused.
    let counted = record.refused();
    let next = "http://cdn.own.example/a";
    record.hold_pipeline(pipeline(1, 21), webview, &url(next));
    record.leave_top_level(page);
    assert!(embedder::rule(&record, icon(webview, lent)).is_none());
    assert!(embedder::rule(&record, icon(webview, next)).is_some());
    assert_eq!(record.refused(), counted, "a page that was left");

    // The old page is closed, not left: its icon is late all the same.
    record.release_pipeline(page);
    assert!(embedder::rule(&record, icon(webview, lent)).is_none());
    assert_eq!(record.refused(), counted, "a page that was closed");

    // No page at the top any more: dropped before the address is looked at.
    record.release_pipeline(pipeline(1, 21));
    assert!(embedder::rule(&record, icon(webview, bank)).is_none());
    assert_eq!(record.refused(), counted, "a late message");
}

/// Check 26, the accessibility tree: `accessibility_of_the_active_page` in `src/embedder.rs`, and
/// what the constellation tells the record (`ProcessRecord::activate_top_level` and
/// `leave_top_level`, from `set_frame_tree_for_webview`).
#[test]
fn check_26_only_the_active_top_level_page_updates_the_accessibility_tree() {
    let world = world();
    let (webview, page, record) = (world.webview, world.page, &world.record);
    // The page is at the top of its window, and the constellation has not made it the window's
    // page: it has no tree to send yet.
    let reason = says(record, &tree_update(webview, tree_of(page), 1)).expect_err("not active");
    assert!(reason.contains("no active top-level page"), "{reason}");

    // Made the window's page, at epoch 3: its own tree goes on, with that epoch, or an older one
    // (sent before the change; the window discards it), and not with a higher one, which the
    // constellation never made.
    record.activate_top_level(page, Epoch(3));
    assert!(says(record, &tree_update(webview, tree_of(page), 3)).is_ok());
    assert!(says(record, &tree_update(webview, tree_of(page), 2)).is_ok());
    assert!(says(record, &tree_update(webview, tree_of(page), 4)).is_err());
    // It is that page's tree and no other: not an iframe's, not another window's page's, not a
    // page that the process does not hold, not the root's.
    for (what, wrong) in [
        ("an iframe's", tree_of(world.frame)),
        ("another window's", tree_of(world.second_page)),
        ("a page of another process's", tree_of(world.foreign_page)),
        ("the root's", accesskit::TreeId::ROOT),
    ] {
        let reason = says(record, &tree_update(webview, wrong, 3))
            .expect_err(&format!("{what} tree for this window"));
        assert!(
            reason.contains("no active top-level page"),
            "{what}: {reason}"
        );
    }
    // Not for a window that the process holds no page of.
    assert!(
        says(
            record,
            &tree_update(world.foreign_webview, tree_of(page), 3)
        )
        .is_err()
    );
    // An iframe is never made the window's page, whatever the constellation says of it.
    record.activate_top_level(world.frame, Epoch(5));
    assert!(says(record, &tree_update(webview, tree_of(world.frame), 5)).is_err());
    assert!(says(record, &tree_update(webview, tree_of(page), 5)).is_err());
    assert!(says(record, &tree_update(webview, tree_of(page), 3)).is_ok());

    // A navigation: the next page is put into the process (waiting: no tree yet), and made the
    // window's page; the one that was is a page of the session history, still held, and has no
    // tree to send.
    let next = pipeline(1, 10);
    record.hold_pipeline(next, webview, &url("http://www.own.example/next.html"));
    assert!(says(record, &tree_update(webview, tree_of(next), 4)).is_err());
    record.activate_top_level(next, Epoch(4));
    assert!(record.holds_pipeline_of(page, webview), "still held");
    assert!(says(record, &tree_update(webview, tree_of(page), 3)).is_err());
    assert!(says(record, &tree_update(webview, tree_of(next), 4)).is_ok());
    assert!(says(record, &tree_update(webview, tree_of(next), 5)).is_err());
    // Back in the history: the first page is the window's again, with the new epoch.
    record.leave_top_level(next);
    record.activate_top_level(page, Epoch(5));
    assert!(says(record, &tree_update(webview, tree_of(next), 4)).is_err());
    assert!(says(record, &tree_update(webview, tree_of(page), 5)).is_ok());
    // No page is the window's after the constellation says that it left.
    record.leave_top_level(page);
    assert!(says(record, &tree_update(webview, tree_of(page), 5)).is_err());
    // A page that was closed is not the window's page, in its grace or after.
    record.activate_top_level(next, Epoch(6));
    assert!(says(record, &tree_update(webview, tree_of(next), 6)).is_ok());
    record.release_pipeline(next);
    assert!(says(record, &tree_update(webview, tree_of(next), 6)).is_err());

    // A process that holds only an iframe of the window has no tree to send for it.
    let frame_only = record_of(webview, &[(world.frame, true)]);
    frame_only.activate_top_level(world.frame, Epoch(1));
    assert!(says(&frame_only, &tree_update(webview, tree_of(world.frame), 1)).is_err());
    // A refusal is logged with the channel and the message, like any other.
    let before = frame_only.refused();
    assert!(embedder::rule(&frame_only, tree_update(webview, tree_of(world.frame), 1)).is_none());
    assert_eq!(frame_only.refused(), before + 1);
    assert_eq!(
        frame_only.refusals().last().expect("a refusal").message,
        "AccessibilityTreeUpdate"
    );
}

/// Check 26, the tab's own things: `top_page_held` in `src/embedder.rs`.
#[test]
fn check_26_a_frame_or_a_page_that_left_the_tab_does_not_set_its_title_or_icon() {
    let world = world();
    let (webview, page, frame) = (world.webview, world.page, world.frame);
    let (next, third) = (pipeline(1, 10), pipeline(1, 11));
    let top = |record: &ProcessRecord, name: &str| says(record, &message(name, webview, page));
    // Since issue #695 a process that had the tab a moment ago is not refused: the message is
    // dropped.
    let late =
        |record: &Arc<ProcessRecord>, name: &'static str| dropped(record, name, webview, page);
    for name in ["ChangePageTitle", "SetFavicon"] {
        // A page at the top whose navigation has started and that is not yet the window's page,
        // and one that is.
        let waiting = record_of(webview, &[(page, false)]);
        assert!(top(&waiting, name).is_ok(), "{name}: loading");
        waiting.activate_top_level(page, Epoch(1));
        assert!(top(&waiting, name).is_ok(), "{name}: active");

        // A process that holds only an iframe of the window: it does not.
        let frame_only = record_of(webview, &[(frame, true)]);
        let reason = top(&frame_only, name).expect_err(&format!("{name}: an iframe"));
        assert!(
            reason.contains("page there that is the window's page"),
            "{reason}"
        );
        frame_only.activate_top_level(frame, Epoch(1));
        assert!(
            top(&frame_only, name).is_err(),
            "{name}: an iframe, made active"
        );
        // An iframe next to a page that was left is no better.
        let history = record_of(webview, &[(page, false), (frame, true), (next, false)]);
        history.activate_top_level(page, Epoch(1));
        assert!(top(&history, name).is_ok(), "{name}: the page is active");
        history.activate_top_level(next, Epoch(2));
        assert!(
            top(&history, name).is_ok(),
            "{name}: the next page is active"
        );
        // The next page is closed: what is left is a page of the history and an iframe.
        history.release_pipeline(next);
        assert!(late(&history, name), "{name}: a page in the history");

        // A page that the constellation closed, in its grace and after it, and a page that it
        // says it left.
        let closed = record_of(webview, &[(page, false)]);
        closed.activate_top_level(page, Epoch(1));
        closed.release_pipeline(page);
        assert!(late(&closed, name), "{name}: closed, in the grace");
        let closed_long_ago = record_of(webview, &[(page, false)]);
        closed_long_ago.activate_top_level(page, Epoch(1));
        closed_long_ago.release_pipeline_at(page, Instant::now() - Duration::from_secs(11));
        let reason = top(&closed_long_ago, name).expect_err(&format!("{name}: closed long ago"));
        assert!(reason.contains("holds no page"), "{reason}");
        let left = record_of(webview, &[(page, false), (third, false)]);
        left.activate_top_level(page, Epoch(1));
        left.leave_top_level(page);
        assert!(
            top(&left, name).is_ok(),
            "{name}: the third page is still loading"
        );
        left.release_pipeline(third);
        assert!(late(&left, name), "{name}: left");

        // A window that the process holds no page of is refused first, as before.
        let elsewhere = says(
            &waiting,
            &message(name, world.foreign_webview, world.foreign_page),
        )
        .expect_err(&format!("{name}: another window"));
        assert!(elsewhere.contains("holds no page"), "{elsewhere}");
    }
}

/// Check 26, the time that a closed page is named for: `RELEASED_GRACE`, and the readers of
/// `ProcessRecord` that look at the pages that were closed.
#[test]
fn check_26_a_page_that_was_closed_is_named_for_ten_seconds_and_no_longer() {
    assert_eq!(RELEASED_GRACE, Duration::from_secs(10));
    let world = world();
    let ago = |seconds| Instant::now() - Duration::from_secs(seconds);
    let (webview, page) = (world.second_webview, world.second_page);
    // The page that was closed was the only page of its window in the process.
    let closed = |seconds: u64| {
        let record = record_of(webview, &[(page, false)]);
        record.release_pipeline_at(page, ago(seconds));
        record
    };
    let named = |record: &ProcessRecord| {
        [
            "Status",
            "ShowSimpleDialog",
            "ShowEmbedderControl",
            "RequestPermission",
        ]
        .map(|name| (name, says(record, &message(name, webview, page))))
    };

    // Closed a moment ago, and nine seconds ago: the process has not heard yet, and is not refused.
    for seconds in [0, 9] {
        for (name, said) in named(&closed(seconds)) {
            assert!(said.is_ok(), "{name}, closed {seconds} s ago: {said:?}");
        }
    }
    // Closed eleven seconds ago: it is not a page that the process holds, and the window that it
    // was the only page of is not one that the process holds a page of. The control is not the
    // process's, the question is not asked by a page of its own.
    for (name, said) in named(&closed(11)) {
        let reason = said.expect_err(&format!("{name}, closed 11 s ago"));
        assert!(
            reason.contains("holds no page") || reason.contains("not a page of its own"),
            "{name}: {reason}"
        );
    }
    // The window's other pages are not affected: a window that the process still holds a page of is
    // still its own.
    world.record.release_pipeline_at(world.frame, ago(11));
    assert!(says(&world.record, &message("Status", world.webview, world.page)).is_ok());
    // What is closed longer ago than the grace is forgotten when the next page is closed.
    world.record.release_pipeline(world.page);
    assert!(says(&world.record, &message("Status", world.webview, world.page)).is_ok());
    assert!(!world.record.holds_pipeline_of(world.frame, world.webview));
}

/// Check 26, one window and not another: a page that the process holds at the top of one window
/// gives it no say over the title, icon and load status of another window of which it holds only
/// an iframe (`speaks_for_the_top_of` in `src/record.rs` looks at the window).
#[test]
fn check_26_a_top_page_of_one_window_does_not_speak_for_another_window_of_the_process() {
    let world = world();
    let (a, b) = (world.webview, world.second_webview);
    let (page_a, frame_b) = (world.page, pipeline(1, 20));
    // One process: the active top-level page of window A, and an iframe, only, in window B (an
    // iframe of another site, in a page that another process holds at the top of B).
    let record = record_of(a, &[(page_a, false)]);
    record.hold_pipeline_as(
        frame_b,
        b,
        &url("http://www.own.example/frame-b.html"),
        true,
        true,
    );
    record.activate_top_level(page_a, Epoch(1));
    for name in ["ChangePageTitle", "SetFavicon"] {
        assert!(
            says(&record, &message(name, a, page_a)).is_ok(),
            "{name}: window A, whose page it holds"
        );
        let reason = says(&record, &message(name, b, frame_b))
            .expect_err(&format!("{name}: window B, of which it holds an iframe"));
        assert!(
            reason.contains("page there that is the window's page"),
            "{name}: {reason}"
        );
    }
    // Made active by the constellation, an iframe is still not window B's page.
    record.activate_top_level(frame_b, Epoch(2));
    for name in ["ChangePageTitle", "SetFavicon"] {
        assert!(says(&record, &message(name, b, frame_b)).is_err(), "{name}");
    }
}

/// Check 26, a navigation in one window leaves the active pages of the other windows of the same
/// process alone: `activate_top_level` in `src/record.rs`. (A page that a page opened with
/// `window.open` is in the process of its opener, in a window of its own.)
#[test]
fn check_26_a_navigation_in_one_window_leaves_the_active_pages_of_the_others() {
    let world = world();
    let (a, b) = (world.webview, world.second_webview);
    let (page_a, page_b, next_a) = (world.page, world.second_page, pipeline(1, 30));
    let record = record_of(a, &[(page_a, false), (next_a, false)]);
    record.hold_pipeline(page_b, b, &url("http://www.own.example/other.html"));
    record.activate_top_level(page_a, Epoch(3));
    record.activate_top_level(page_b, Epoch(7));
    // Both windows' pages speak for their windows, with the epochs that were set for them.
    for name in ["ChangePageTitle", "SetFavicon"] {
        assert!(
            says(&record, &message(name, a, page_a)).is_ok(),
            "{name}: A"
        );
        assert!(
            says(&record, &message(name, b, page_b)).is_ok(),
            "{name}: B"
        );
    }
    assert!(says(&record, &tree_update(a, tree_of(page_a), 3)).is_ok());
    assert!(says(&record, &tree_update(b, tree_of(page_b), 7)).is_ok());

    // A navigation in window A: its next page is made active, at the next epoch.
    record.activate_top_level(next_a, Epoch(4));
    // Window B's page is still the window's page, with its own epoch (and not a higher one).
    assert!(says(&record, &tree_update(b, tree_of(page_b), 7)).is_ok());
    assert!(says(&record, &tree_update(b, tree_of(page_b), 8)).is_err());
    assert!(says(&record, &message("ChangePageTitle", b, page_b)).is_ok());
    assert!(says(&record, &message("SetFavicon", b, page_b)).is_ok());
    // Window A's old page is left (its tree is refused, the next page's goes on), and the page
    // that took its place speaks for the window.
    assert!(says(&record, &tree_update(a, tree_of(page_a), 3)).is_err());
    assert!(says(&record, &tree_update(a, tree_of(next_a), 4)).is_ok());
    assert!(says(&record, &message("ChangePageTitle", a, next_a)).is_ok());
    // A page does not take the place of a page of another window: the page of A is not B's.
    assert!(says(&record, &tree_update(b, tree_of(page_a), 3)).is_err());
}

/// Check 29, the notification's origin: `ShowNotification` in `src/embedder.rs`.
#[test]
fn check_29_a_notification_names_only_an_origin_of_the_process() {
    let world = world();
    // The window allowed notifications, so that only the origin is in question.
    world
        .record
        .note_allowed(world.webview, Allowed::Notifications);
    let from = |webview: Option<WebViewId>, origin: &str| {
        EmbedderMsg::ShowNotification(
            webview,
            Notification {
                origin: origin.to_owned(),
                ..notification()
            },
        )
    };
    for webview in [Some(world.webview), None] {
        // The process's own site, in any host and port of it, goes on.
        for own in [
            "http://www.own.example",
            "https://x.own.example:8443",
            "null",
        ] {
            assert!(
                says(&world.record, &from(webview, own)).is_ok(),
                "{own} in {webview:?}"
            );
        }
        // Another site's, and text that is not an origin as the web writes it, is refused.
        for other in [
            "http://bank.example",
            "https://bank.example:8443",
            "http://own.example.bank.example",
            "http://www.own.example/path",
            "HTTP://WWW.OWN.EXAMPLE",
            "www.own.example",
            "",
        ] {
            let reason = says(&world.record, &from(webview, other))
                .expect_err(&format!("{other:?} in {webview:?}"));
            assert!(reason.contains("whose site it does not hold"), "{reason}");
        }
    }
    // The origin is checked besides the allow, not instead of it: an own origin with no allow in
    // the window is refused as before.
    let elsewhere = from(Some(world.second_webview), "http://www.own.example");
    let reason = says(&world.record, &elsewhere).expect_err("no allow in that window");
    assert!(reason.contains("has not allowed"), "{reason}");
}

/// The box names the site by the origin that the message carries (check 26).
#[test]
fn check_26_a_dialog_names_only_an_origin_of_the_process() {
    let world = world();
    let named = |origin: &str| {
        EmbedderMsg::ShowSimpleDialog(
            world.webview,
            SimpleDialogRequest::Alert {
                origin: origin.to_owned(),
                page: world.page,
                id: control(world.webview, world.page),
                message: "hello".to_owned(),
                response_sender: sender::<AlertResponse>(),
            },
        )
    };
    says(&world.record, &named("http://www.own.example")).expect("its own site");
    says(&world.record, &named("null")).expect("an opaque origin names no site");
    let reason = says(&world.record, &named("https://bank.example"))
        .expect_err("another site's name over the tab");
    assert!(reason.contains("does not hold"), "{reason}");
}

/// A dialog is a frame's if the constellation made its document one, and a frame's passes only
/// from the process that holds the window's top page now (check 26).
#[test]
fn check_26_a_dialog_of_a_frame_comes_from_the_process_of_the_top_page() {
    let world = world();
    let asked = |webview, document, page| {
        EmbedderMsg::ShowSimpleDialog(
            webview,
            SimpleDialogRequest::Alert {
                origin: "http://www.own.example".to_owned(),
                page,
                id: control(webview, document),
                message: "hello".to_owned(),
                response_sender: sender::<AlertResponse>(),
            },
        )
    };
    says(
        &world.record,
        &asked(world.webview, world.frame, world.page),
    )
    .expect("a frame of the window's page");

    let reason = says(
        &world.record,
        &asked(world.webview, world.frame, world.frame),
    )
    .expect_err("a frame that says it is the page");
    assert!(reason.contains("constellation made it one"), "{reason}");
    let reason = says(
        &world.record,
        &asked(world.webview, world.page, world.frame),
    )
    .expect_err("the page that says it is a frame");
    assert!(reason.contains("made it a page at the top"), "{reason}");

    // A frame in a window whose top page is another process's.
    let webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let frame = PipelineId::new();
    world.record.hold_pipeline_as(
        frame,
        webview,
        &url("http://www.own.example/frame.html"),
        true,
        true,
    );
    let reason = says(&world.record, &asked(webview, frame, world.page))
        .expect_err("a box over another site's page");
    assert!(reason.contains("top of the window"), "{reason}");
}

/// What a refused message is answered, where its sender waits (`answer_refusal`): a process that
/// is refused is not left waiting, and one that is told no does what a page told no does.
#[test]
fn a_refused_message_is_answered_where_its_sender_waits() {
    let world = world();
    let foreign = |name: &str| message(name, world.foreign_webview, world.foreign_page);

    let (alert, alert_answer) = answered::<AlertResponse>();
    let refused = embedder::rule(
        &world.record,
        EmbedderMsg::ShowSimpleDialog(
            world.foreign_webview,
            SimpleDialogRequest::Alert {
                page: world.foreign_page,
                origin: "http://www.own.example".to_owned(),
                id: control(world.foreign_webview, world.foreign_page),
                message: "hello".to_owned(),
                response_sender: alert,
            },
        ),
    );
    assert!(refused.is_none());
    assert!(got(&alert_answer) == AlertResponse::Ok);
    let (confirm, confirm_answer) = answered::<ConfirmResponse>();
    let refused = embedder::rule(
        &world.record,
        EmbedderMsg::ShowSimpleDialog(
            world.foreign_webview,
            SimpleDialogRequest::Confirm {
                page: world.foreign_page,
                origin: "http://www.own.example".to_owned(),
                id: control(world.foreign_webview, world.foreign_page),
                message: "hello".to_owned(),
                response_sender: confirm,
            },
        ),
    );
    assert!(refused.is_none());
    assert!(got(&confirm_answer) == ConfirmResponse::Cancel);
    let (prompt, prompt_answer) = answered::<PromptResponse>();
    let refused = embedder::rule(
        &world.record,
        EmbedderMsg::ShowSimpleDialog(
            world.foreign_webview,
            SimpleDialogRequest::Prompt {
                page: world.foreign_page,
                origin: "http://www.own.example".to_owned(),
                id: control(world.foreign_webview, world.foreign_page),
                message: "hello".to_owned(),
                default: String::new(),
                response_sender: prompt,
            },
        ),
    );
    assert!(refused.is_none());
    assert!(got(&prompt_answer) == PromptResponse::Cancel);

    let (unload, unload_answer) = answered::<AllowOrDeny>();
    assert!(
        embedder::rule(
            &world.record,
            EmbedderMsg::AllowUnload(world.foreign_webview, unload)
        )
        .is_none()
    );
    assert_eq!(got(&unload_answer), AllowOrDeny::Allow);
    let (handler, handler_answer) = answered::<AllowOrDeny>();
    let refused = embedder::rule(
        &world.record,
        EmbedderMsg::AllowProtocolHandlerRequest(
            world.foreign_webview,
            ProtocolHandlerUpdateRegistration {
                scheme: "web+own".to_owned(),
                url: url("http://www.own.example/%s"),
                register_or_unregister: RegisterOrUnregister::Register,
            },
            handler,
        ),
    );
    assert!(refused.is_none());
    assert_eq!(got(&handler_answer), AllowOrDeny::Deny);
    let (rect, rect_answer) = answered();
    assert!(
        embedder::rule(
            &world.record,
            EmbedderMsg::GetWindowRect(world.foreign_webview, rect)
        )
        .is_none()
    );
    let _ = got(&rect_answer);
    let (metrics, metrics_answer) = answered();
    assert!(
        embedder::rule(
            &world.record,
            EmbedderMsg::GetScreenMetrics(world.foreign_webview, metrics)
        )
        .is_none()
    );
    let _ = got(&metrics_answer);
    // What is not answered is not waited for.
    assert!(embedder::rule(&world.record, foreign("Status")).is_none());
}
