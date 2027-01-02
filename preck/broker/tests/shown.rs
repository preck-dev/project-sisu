// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What shows something in a tab, or asks the person something there, comes from a page that the tab
//! shows now (issue #802, check 44:
//! `docs/design/process-broker/802-what-a-tab-shows.md`).
//!
//! A page that another page took the place of stays in its process, in the session history, and the
//! tab may show another site. One table has a row for each message that is asked about, on every
//! channel, and each test goes through all of them. The display list, whose page comes with its
//! data, has a test of its own in `tests/display_list.rs`.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use embedder_traits::{
    AlertResponse, AllowOrDeny, ClipboardAction, ClipboardReader, ConfirmResponse, ConsoleLogLevel,
    Cursor, EmbedderControlId, EmbedderControlRequest, EmbedderControlResponse, EmbedderMsg,
    FilePickerRequest, InputEvent, InputEventAndId, InputEventId, MediaMetadata, MediaSessionEvent,
    PermissionAnswer, PermissionFeature, PermissionSource, PipelineRect, PromptResponse,
    ProtocolHandlerUpdateRegistration, RegisterOrUnregister, SimpleDialogRequest, TooltipRequest,
    WakeLockType,
};
use net_traits::CoreResourceMsg;
use net_traits::filemanager_thread::FileManagerThreadMsg;
use paint_api::PaintMessage;
use preck_broker::{
    ProcessRecord, RELEASED_GRACE, Shown, UserInput, constellation, embedder, paint, resource,
};
use servo_base::Epoch;
use servo_base::generic_channel::{GenericCallback, GenericReceiver, GenericSender, channel};
use servo_base::id::{
    BrowsingContextId, Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId,
    WebViewId,
};
use servo_constellation_traits::{
    AuxiliaryWebViewCreationRequest, AuxiliaryWebViewCreationResponse, HistoryTraversalSource,
    KeyboardScroll, LoadData, NavigationHistoryBehavior, RemoteFocusOperation,
    ScriptToConstellationMessage, SessionHistoryTraversalRequest, TraversalDirection,
};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::units::LayoutVector2D;
use webrender_api::{ExternalScrollId, IdNamespace};

const OWN: &str = "http://www.own.example/page.html";
const OWN_NAMESPACE: u32 = 9;
const PATIENCE: Duration = Duration::from_secs(60);

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

fn page(index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: Index::new(index).expect("an index"),
    }
}

/// `N` tabs, each in a window of its own. (The namespace of ids is one for each thread, and each
/// test runs on a thread of its own, so a test calls this once.)
fn tabs<const N: usize>() -> [WebViewId; N] {
    PipelineNamespace::install(PipelineNamespaceId(OWN_NAMESPACE));
    std::array::from_fn(|at| WebViewId::new(PainterId::from(IdNamespace(at as u32 + 3))))
}

/// A process of the site of `OWN`, which holds no page yet.
fn process() -> Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    record.set_own_namespace(PipelineNamespaceId(OWN_NAMESPACE));
    record.hold_url(&url(OWN));
    record
}

/// The process of one page of `OWN`, `page(1)`, at the top of `tab`.
fn process_with_a_page_in(tab: WebViewId) -> Arc<ProcessRecord> {
    let record = process();
    record.hold_pipeline(page(1), tab, &url(OWN));
    record
}

/// Longer ago than an honest page needs to hear that it was left.
fn long_ago() -> Instant {
    Instant::now() - RELEASED_GRACE - Duration::from_secs(1)
}

/// What a page of a process says on one of its channels.
enum Said {
    Embedder(EmbedderMsg),
    Network(CoreResourceMsg),
    Paint(PaintMessage),
    Constellation(constellation::Message),
}

/// What the gate does with it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fate {
    Passed,
    /// Not passed on, and not counted.
    Dropped,
    /// Not passed on, and counted.
    Refused,
}

/// Whether the embedder's gate passes `message` on. The news that a page's read of the clipboard
/// was refused (issue #1061) is not the read.
fn embedder_passes(record: &Arc<ProcessRecord>, message: EmbedderMsg) -> bool {
    embedder::rule(record, message)
        .is_some_and(|passed| !matches!(passed, EmbedderMsg::ClipboardReadRefused(..)))
}

fn fate(record: &Arc<ProcessRecord>, said: Said) -> Fate {
    let before = record.refused();
    let passed = match said {
        Said::Embedder(message) => embedder_passes(record, message),
        Said::Network(message) => resource::rule(record, message).is_some(),
        Said::Paint(message) => paint::rule(record, message).is_some(),
        Said::Constellation(message) => constellation::rule(record, message).is_some(),
    };
    match (passed, record.refused() - before) {
        (true, 0) => Fate::Passed,
        (false, 0) => Fate::Dropped,
        (false, 1) => Fate::Refused,
        (passed, counted) => panic!("passed: {passed}, and {counted} refusals"),
    }
}

fn sender<T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static>()
-> GenericSender<T> {
    channel::<T>().expect("a channel").0
}

fn callback<T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static>()
-> GenericCallback<T> {
    GenericCallback::new_blocking().expect("a callback").0
}

fn control(tab: WebViewId, page: PipelineId) -> EmbedderControlId {
    EmbedderControlId {
        webview_id: tab,
        pipeline_id: page,
        index: Epoch(1),
    }
}

fn source(page: PipelineId, is_frame: bool) -> PermissionSource {
    PermissionSource {
        origin: "http://www.own.example".to_owned(),
        is_frame,
        pipeline_id: page,
    }
}

fn permission(
    tab: WebViewId,
    page: PipelineId,
    is_frame: bool,
    answer: GenericCallback<PermissionAnswer>,
) -> EmbedderMsg {
    EmbedderMsg::RequestPermission(
        tab,
        PermissionFeature::Geolocation,
        source(page, is_frame),
        answer,
    )
}

fn picker(
    tab: WebViewId,
    page: PipelineId,
) -> (CoreResourceMsg, mpsc::Receiver<EmbedderControlResponse>) {
    let (sender, answer) = mpsc::channel();
    let callback = profile_traits::generic_callback::GenericCallback::new(move |message| {
        if let Ok(message) = message {
            let _ = sender.send(message);
        }
    })
    .expect("a callback");
    let request = FilePickerRequest {
        origin: url(OWN).origin(),
        current_paths: Vec::new(),
        filter_patterns: Vec::new(),
        allow_select_multiple: false,
        accept_current_paths_for_testing: false,
        select_directory: false,
    };
    let select = FileManagerThreadMsg::SelectFiles(control(tab, page), request, callback);
    (CoreResourceMsg::ToFileManager(select), answer)
}

fn load(page: PipelineId) -> ScriptToConstellationMessage {
    let mut load = LoadData::new_for_no_page(url(OWN));
    load.creator_pipeline_id = Some(page);
    ScriptToConstellationMessage::LoadUrl(load, NavigationHistoryBehavior::Push, Default::default())
}

fn open_a_window(
    tab: WebViewId,
    page: PipelineId,
    answer: GenericSender<Option<AuxiliaryWebViewCreationResponse>>,
) -> ScriptToConstellationMessage {
    ScriptToConstellationMessage::CreateAuxiliaryWebView(AuxiliaryWebViewCreationRequest {
        load_data: LoadData::new_for_no_page(url(OWN)),
        opener_webview_id: tab,
        opener_pipeline_id: page,
        noopener: false,
        name: None,
        response_sender: answer,
    })
}

fn go_back(tab: WebViewId) -> ScriptToConstellationMessage {
    ScriptToConstellationMessage::TraverseHistory(SessionHistoryTraversalRequest::new(
        tab,
        TraversalDirection::Back(1),
        HistoryTraversalSource::Script,
    ))
}

/// Whose word a message is, besides the page's own.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Of {
    /// Any page of the tab may say it, a frame too.
    AnyPage,
    /// Only the page at the top.
    TheTop,
}

/// The number of an input event, as a press of the middle button is named.
fn press() -> InputEventId {
    InputEventAndId::from(InputEvent::EditingAction(ClipboardAction::Copy)).id
}

/// Every message that shows something in a tab or asks the person something there: its name, whose
/// word it is, whether a page that was **just** left still has it passed on, and the message, of
/// `page` in `tab`. (The title, the icon and the load status are check 26's, in
/// `tests/embedder.rs`.)
fn all_that_show(
    tab: WebViewId,
    page: PipelineId,
    is_frame: bool,
) -> Vec<(&'static str, Of, bool, Said)> {
    use Of::{AnyPage, TheTop};
    use Said::{Constellation, Embedder, Network, Paint};
    // The page at the top, which a dialog names: of a frame, the frame is in `page(1)`.
    let top = if is_frame { self::page(1) } else { page };
    let zero = LayoutVector2D::zero();
    let (info, data) = (channel().expect("a channel"), channel().expect("a channel"));
    let of_page = |message| Constellation((tab, page, message));
    vec![
        (
            "Status",
            AnyPage,
            false,
            Embedder(EmbedderMsg::Status(tab, None)),
        ),
        (
            "MoveTo",
            AnyPage,
            false,
            Embedder(EmbedderMsg::MoveTo(tab, Default::default())),
        ),
        (
            "ResizeTo",
            AnyPage,
            false,
            Embedder(EmbedderMsg::ResizeTo(tab, Default::default())),
        ),
        (
            "SetCursor",
            AnyPage,
            false,
            Embedder(EmbedderMsg::SetCursor(tab, Cursor::default())),
        ),
        (
            "UnusedMiddlePress",
            AnyPage,
            false,
            Embedder(EmbedderMsg::UnusedMiddlePress(tab, press())),
        ),
        (
            "MiddleClickedLink",
            AnyPage,
            false,
            Embedder(EmbedderMsg::MiddleClickedLink(
                tab,
                page,
                url(OWN).into_url(),
                url(OWN).into_url(),
                Default::default(),
            )),
        ),
        (
            "NotifyFullscreenStateChanged, into it",
            AnyPage,
            false,
            Embedder(EmbedderMsg::NotifyFullscreenStateChanged(tab, true)),
        ),
        (
            "NotifyFullscreenStateChanged, out of it",
            AnyPage,
            true,
            Embedder(EmbedderMsg::NotifyFullscreenStateChanged(tab, false)),
        ),
        (
            "AllowProtocolHandlerRequest",
            AnyPage,
            false,
            Embedder(EmbedderMsg::AllowProtocolHandlerRequest(
                tab,
                ProtocolHandlerUpdateRegistration {
                    scheme: "web+own".to_owned(),
                    url: url("http://www.own.example/%s"),
                    register_or_unregister: RegisterOrUnregister::Register,
                },
                sender(),
            )),
        ),
        (
            "AllowUnload",
            AnyPage,
            false,
            Embedder(EmbedderMsg::AllowUnload(tab, sender())),
        ),
        (
            "ShowSimpleDialog",
            AnyPage,
            false,
            Embedder(EmbedderMsg::ShowSimpleDialog(
                tab,
                SimpleDialogRequest::Alert {
                    page: top,
                    origin: "http://www.own.example".to_owned(),
                    id: control(tab, page),
                    message: "hello".to_owned(),
                    response_sender: sender(),
                },
            )),
        ),
        (
            "ShowEmbedderControl",
            AnyPage,
            false,
            Embedder(EmbedderMsg::ShowEmbedderControl(
                control(tab, page),
                PipelineRect {
                    rect: Default::default(),
                    pipeline_id: page,
                },
                EmbedderControlRequest::Tooltip(TooltipRequest {
                    text: "tip".to_owned(),
                }),
            )),
        ),
        (
            "RequestPermission",
            AnyPage,
            false,
            Embedder(permission(tab, page, is_frame, callback())),
        ),
        (
            "GetClipboardText, for the page",
            AnyPage,
            false,
            Embedder(EmbedderMsg::GetClipboardText(
                tab,
                ClipboardReader::Page(source(page, is_frame)),
                callback(),
            )),
        ),
        ("SelectFiles", AnyPage, false, Network(picker(tab, page).0)),
        #[cfg(feature = "gamepad")]
        (
            "PlayGamepadHapticEffect",
            AnyPage,
            false,
            Embedder(EmbedderMsg::PlayGamepadHapticEffect(
                tab,
                0,
                embedder_traits::GamepadHapticEffectType::DualRumble(
                    embedder_traits::DualRumbleEffectParams {
                        duration: 1.0,
                        start_delay: 0.0,
                        strong_magnitude: 1.0,
                        weak_magnitude: 1.0,
                    },
                ),
                callback(),
            )),
        ),
        (
            "ScrollNodeToOffset",
            AnyPage,
            false,
            Paint(PaintMessage::ScrollNodeToOffset(
                tab,
                page.into(),
                zero,
                ExternalScrollId(0, page.into()),
            )),
        ),
        (
            "ScrollNodeByKey",
            AnyPage,
            false,
            Paint(PaintMessage::ScrollNodeByKey(
                tab,
                page,
                ExternalScrollId(0, page.into()),
                zero,
                false,
                1,
            )),
        ),
        (
            "SmoothScrollNode",
            AnyPage,
            false,
            Paint(PaintMessage::SmoothScrollNode(
                tab,
                page,
                ExternalScrollId(0, page.into()),
                zero,
                1,
            )),
        ),
        (
            "StopScrollGlide",
            AnyPage,
            false,
            Paint(PaintMessage::StopScrollGlide(
                tab,
                page,
                ExternalScrollId(0, page.into()),
                zero,
            )),
        ),
        (
            "ScrollViewportByKey",
            TheTop,
            false,
            Paint(PaintMessage::ScrollViewportByKey(tab, zero, false, 1)),
        ),
        (
            "UpdateEpoch",
            AnyPage,
            false,
            Paint(PaintMessage::UpdateEpoch {
                webview_id: tab,
                pipeline_id: page,
                epoch: Epoch(1),
            }),
        ),
        (
            "UpdateProperties",
            AnyPage,
            false,
            Paint(PaintMessage::UpdateProperties {
                webview_id: tab,
                pipeline_id: page,
                list_number: 1,
                update: Default::default(),
            }),
        ),
        (
            "DelayNewFrameForCanvas",
            AnyPage,
            false,
            Paint(PaintMessage::DelayNewFrameForCanvas(
                tab,
                page,
                Epoch(1),
                Vec::new(),
            )),
        ),
        (
            "SendDisplayList",
            AnyPage,
            false,
            Paint(PaintMessage::SendDisplayList {
                webview_id: tab,
                display_list_descriptor: Default::default(),
                display_list_info_receiver: info.1,
                display_list_data_receiver: data.1.into(),
            }),
        ),
        (
            "GenerateFrame",
            AnyPage,
            false,
            Paint(PaintMessage::GenerateFrame(vec![tab.into()])),
        ),
        (
            "Viewport",
            TheTop,
            false,
            Paint(PaintMessage::Viewport(tab, Default::default())),
        ),
        ("LoadUrl", TheTop, false, of_page(load(page))),
        (
            "CreateAuxiliaryWebView",
            AnyPage,
            false,
            of_page(open_a_window(tab, page, sender())),
        ),
        ("TraverseHistory", AnyPage, true, of_page(go_back(tab))),
        (
            "MediaSessionEvent",
            AnyPage,
            true,
            of_page(ScriptToConstellationMessage::MediaSessionEvent(
                page,
                MediaSessionEvent::SetMetadata(MediaMetadata::new("a song".to_owned())),
            )),
        ),
        (
            "AcquireWakeLock",
            AnyPage,
            false,
            of_page(ScriptToConstellationMessage::AcquireWakeLock(
                WakeLockType::Screen,
            )),
        ),
        // These two name the page that is scrolled or gets the focus, which is another one; the
        // sender is `page`.
        (
            "ForwardKeyboardScroll",
            AnyPage,
            false,
            of_page(ScriptToConstellationMessage::ForwardKeyboardScroll(
                self::page(8),
                KeyboardScroll::Down,
                false,
            )),
        ),
        (
            "FocusRemoteBrowsingContext",
            AnyPage,
            false,
            of_page(ScriptToConstellationMessage::FocusRemoteBrowsingContext(
                BrowsingContextId::from(tab),
                RemoteFocusOperation::Viewport,
            )),
        ),
    ]
}

/// The messages of the table that name another page. A page that was closed may not do that at
/// all, not even in the time that an honest page needs to hear of it (check 17).
const NAME_ANOTHER_PAGE: [&str; 2] = ["ForwardKeyboardScroll", "FocusRemoteBrowsingContext"];

/// A page's read of the clipboard needs an act of the person each time.
fn click(record: &ProcessRecord, page: PipelineId) {
    record.note_input(
        page,
        UserInput {
            activation: true,
            ..UserInput::default()
        },
    );
}

/// Each message of the page at the top has the fate that `wanted` says, from its name and whether
/// it is one that a page which was just left still has.
fn each_has(record: &Arc<ProcessRecord>, tab: WebViewId, when: &str, wanted: fn(bool) -> Fate) {
    for (name, _, after_leaving, said) in all_that_show(tab, page(1), false) {
        click(record, page(1));
        assert_eq!(
            fate(record, said),
            wanted(after_leaving),
            "{name}, {when}: {:?}",
            record.refusals().last()
        );
    }
}

#[test]
fn check_44_a_page_in_the_session_history_shows_nothing_until_the_person_goes_back() {
    let [tab] = tabs();
    let record = process_with_a_page_in(tab);
    record.activate_top_level(page(1), Epoch(1));
    each_has(&record, tab, "shown", |_| Fate::Passed);

    // It was left a moment ago, and need not have heard: nothing is counted.
    record.leave_tab(page(1));
    let just_left = |after_leaving| match after_leaving {
        true => Fate::Passed,
        false => Fate::Dropped,
    };
    each_has(&record, tab, "just left", just_left);

    // It has been in the session history for longer.
    let record = process_with_a_page_in(tab);
    record.activate_top_level(page(1), Epoch(1));
    record.leave_tab_at(page(1), long_ago());
    each_has(&record, tab, "in the history", |_| Fate::Refused);

    // The person goes back.
    record.enter_tab(page(1));
    each_has(&record, tab, "after Back", |_| Fate::Passed);
}

/// A process that has another page in the tab, or a page in another tab, does not get by with it
/// where a message names its page or its tab.
#[test]
fn check_44_another_page_does_not_speak_for_one_that_was_left() {
    let [tab, other] = tabs();
    let record = process_with_a_page_in(tab);
    record.leave_tab_at(page(1), long_ago());
    record.hold_pipeline(page(2), other, &url(OWN));
    each_has(&record, tab, "with a page in another tab", |_| {
        Fate::Refused
    });

    // The page that took its place is of the same process. What names a page is still refused;
    // what names only the tab is the tab's page's.
    record.hold_pipeline(page(3), tab, &url(OWN));
    let names_only_the_tab = [
        "Status",
        "MoveTo",
        "ResizeTo",
        "SetCursor",
        "UnusedMiddlePress",
        "MiddleClickedLink",
        "NotifyFullscreenStateChanged, into it",
        "NotifyFullscreenStateChanged, out of it",
        "AllowProtocolHandlerRequest",
        "AllowUnload",
        "PlayGamepadHapticEffect",
        "ScrollViewportByKey",
        "SendDisplayList",
        "GenerateFrame",
        "Viewport",
        "TraverseHistory",
    ];
    for (name, _, _, said) in all_that_show(tab, page(1), false) {
        click(&record, page(1));
        let wanted = match names_only_the_tab.contains(&name) {
            true => Fate::Passed,
            false => Fate::Refused,
        };
        assert_eq!(fate(&record, said), wanted, "{name}");
    }
}

#[test]
fn check_44_a_page_that_was_closed_shows_nothing() {
    let [tab] = tabs();
    // Closed while it was shown: it may not have heard.
    let record = process_with_a_page_in(tab);
    record.release_pipeline(page(1));
    for (name, _, after_leaving, said) in all_that_show(tab, page(1), false) {
        let wanted = match after_leaving {
            _ if NAME_ANOTHER_PAGE.contains(&name) => Fate::Refused,
            true => Fate::Passed,
            false => Fate::Dropped,
        };
        // (A read of the clipboard is not asked for its act: nothing is read.)
        assert_eq!(fate(&record, said), wanted, "{name}");
    }
    // Closed after it had been in the history for long.
    let record = process_with_a_page_in(tab);
    record.leave_tab_at(page(1), long_ago());
    record.release_pipeline(page(1));
    for (name, _, _, said) in all_that_show(tab, page(1), false) {
        assert_eq!(fate(&record, said), Fate::Refused, "{name}");
    }
}

/// A frame shows what it likes while the pages above it are shown, but the things that are the top
/// page's.
#[test]
fn check_44_a_frame_shows_things_while_its_page_is_shown() {
    let [tab] = tabs();
    let frame = page(2);
    let held = |is_in_its_tab| {
        let record = process();
        record.hold_pipeline_as(frame, tab, &url(OWN), true, is_in_its_tab);
        record
    };
    let each = |record: &Arc<ProcessRecord>, wanted: &dyn Fn(&str, Of, bool) -> Fate| {
        for (name, of, after_leaving, said) in all_that_show(tab, frame, true) {
            click(record, frame);
            let wanted = wanted(name, of, after_leaving);
            assert_eq!(fate(record, said), wanted, "{name}");
        }
    };
    let record = held(true);
    // A frame's load goes into the frame, wherever that is. A dialog of a frame passes only
    // from a process that holds the page at the top, which this one does not (check 26).
    each(&record, &|name, of, _| match (name, of) {
        ("ShowSimpleDialog", _) => Fate::Refused,
        ("LoadUrl", _) | (_, Of::AnyPage) => Fate::Passed,
        (_, Of::TheTop) => Fate::Refused,
    });
    record.leave_tab_at(frame, long_ago());
    each(&record, &|name, _, _| match name {
        "LoadUrl" => Fate::Passed,
        _ => Fate::Refused,
    });

    // One that was made in a page that had been left: its process need not know that, however long
    // it takes to load. Nothing of it is shown, and nothing is counted; it has none of the time
    // that a page has which was in the tab.
    let record = held(false);
    each(&record, &|name, of, _| match (name, of) {
        ("LoadUrl", _) => Fate::Passed,
        (_, Of::AnyPage) => Fate::Dropped,
        (_, Of::TheTop) => Fate::Refused,
    });
    record.enter_tab(frame);
    each(&record, &|name, of, _| match (name, of) {
        ("ShowSimpleDialog", _) => Fate::Refused,
        ("LoadUrl", _) | (_, Of::AnyPage) => Fate::Passed,
        (_, Of::TheTop) => Fate::Refused,
    });
}

/// A frame that the process has just made, of which the constellation does not know yet, is shown
/// as much as the pages of the process in that tab.
#[test]
fn check_44_a_number_that_nobody_knows_is_shown_with_the_page_that_it_is_in() {
    let [tab, other] = tabs();
    let record = process_with_a_page_in(tab);
    record.hold_pipeline(page(2), other, &url(OWN));
    let made = PipelineId::new();
    let number = u64::from(made);
    let shown = || {
        let by_number = record.shown_numbered_page((number >> 32) as u32, number as u32, tab);
        assert_eq!(record.shown_page(made, tab), by_number);
        by_number
    };
    assert_eq!(shown(), Shown::Now);
    record.leave_tab(page(1));
    assert_eq!(shown(), Shown::Lately);
    record.enter_tab(page(1));
    record.leave_tab_at(page(1), long_ago());
    assert_eq!(shown(), Shown::No);
    record.enter_tab(page(1));
    record.give_away_pipeline(made);
    assert_eq!(shown(), Shown::No, "it is another process's page now");
}

/// One message asks for a frame for every window in which the process drew something. A window
/// whose page was just left gets none, and the others get theirs.
#[test]
fn check_44_a_window_whose_page_was_left_does_not_cost_another_its_frame() {
    let [tab, other] = tabs();
    let both = [PainterId::from(tab), PainterId::from(other)];
    let record = process_with_a_page_in(tab);
    record.hold_pipeline(page(2), other, &url(OWN));
    let drawn = || match paint::rule(&record, PaintMessage::GenerateFrame(both.to_vec())) {
        Some(PaintMessage::GenerateFrame(painters)) => painters,
        Some(_) => panic!("another message"),
        None => Vec::new(),
    };
    assert_eq!(drawn(), both);
    record.leave_tab(page(2));
    assert_eq!(drawn(), both[..1]);
    record.leave_tab(page(1));
    assert_eq!(drawn(), []);
    record.enter_tab(page(2));
    assert_eq!(drawn(), both[1..]);
    assert_eq!(record.refused(), 0);

    // One that was left for longer makes the message one that no honest process sends.
    record.enter_tab(page(1));
    record.leave_tab_at(page(1), long_ago());
    assert_eq!(drawn(), []);
    assert_eq!(record.refused(), 1);
}

/// What a message that comes too late is answered, where its sender waits: as when the person says
/// no.
#[test]
fn check_44_what_comes_too_late_is_answered() {
    fn got<T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static>(
        receiver: &GenericReceiver<T>,
    ) -> T {
        match receiver.try_recv_timeout(PATIENCE) {
            Ok(answer) => answer,
            Err(_) => panic!("no answer in {PATIENCE:?}"),
        }
    }
    let [tab] = tabs();
    let record = process_with_a_page_in(tab);
    record.leave_tab(page(1));
    let id = control(tab, page(1));
    let message = String::new;
    let dropped = |said| assert_eq!(fate(&record, said), Fate::Dropped);

    let (response_sender, answer) = channel::<AlertResponse>().expect("a channel");
    let dialog = SimpleDialogRequest::Alert {
        page: id.pipeline_id,
        origin: "http://www.own.example".to_owned(),
        id,
        message: message(),
        response_sender,
    };
    dropped(Said::Embedder(EmbedderMsg::ShowSimpleDialog(tab, dialog)));
    assert!(matches!(got(&answer), AlertResponse::Ok));

    let (response_sender, answer) = channel::<ConfirmResponse>().expect("a channel");
    let dialog = SimpleDialogRequest::Confirm {
        page: id.pipeline_id,
        origin: "http://www.own.example".to_owned(),
        id,
        message: message(),
        response_sender,
    };
    dropped(Said::Embedder(EmbedderMsg::ShowSimpleDialog(tab, dialog)));
    assert!(matches!(got(&answer), ConfirmResponse::Cancel));

    let (response_sender, answer) = channel::<PromptResponse>().expect("a channel");
    let dialog = SimpleDialogRequest::Prompt {
        page: id.pipeline_id,
        origin: "http://www.own.example".to_owned(),
        id,
        message: message(),
        default: message(),
        response_sender,
    };
    dropped(Said::Embedder(EmbedderMsg::ShowSimpleDialog(tab, dialog)));
    assert!(matches!(got(&answer), PromptResponse::Cancel));

    let (response_sender, answer) = channel::<AllowOrDeny>().expect("a channel");
    dropped(Said::Embedder(EmbedderMsg::AllowUnload(
        tab,
        response_sender,
    )));
    assert_eq!(got(&answer), AllowOrDeny::Allow);

    let (callback, answer) = GenericCallback::new_blocking().expect("a callback");
    dropped(Said::Embedder(permission(tab, page(1), false, callback)));
    assert_eq!(got(&answer), PermissionAnswer::NotNow);

    let (message, answer) = picker(tab, page(1));
    dropped(Said::Network(message));
    assert!(matches!(
        answer.recv_timeout(PATIENCE),
        Ok(EmbedderControlResponse::FilePicker(None))
    ));

    let (response_sender, answer) = channel().expect("a channel");
    let message = open_a_window(tab, page(1), response_sender);
    dropped(Said::Constellation((tab, page(1), message)));
    assert!(got(&answer).is_none());
}

/// A question that comes too late is not asked, so it takes none of the places for open questions,
/// and a read that comes too late does not use up the act of the person.
#[test]
fn check_44_what_comes_too_late_uses_up_nothing() {
    let [tab] = tabs();
    let record = process_with_a_page_in(tab);
    let ask = || Said::Embedder(permission(tab, page(1), false, callback()));
    let read = || {
        let reader = ClipboardReader::Page(source(page(1), false));
        Said::Embedder(EmbedderMsg::GetClipboardText(tab, reader, callback()))
    };
    click(&record, page(1));
    record.leave_tab(page(1));
    for _ in 0..preck_broker::MOST_OPEN_QUESTIONS + 1 {
        assert_eq!(fate(&record, ask()), Fate::Dropped);
    }
    assert_eq!(fate(&record, read()), Fate::Dropped);
    record.enter_tab(page(1));
    assert_eq!(fate(&record, read()), Fate::Passed);
    assert_eq!(fate(&record, read()), Fate::Refused);
    for _ in 0..preck_broker::MOST_OPEN_QUESTIONS {
        assert_eq!(fate(&record, ask()), Fate::Passed);
    }
    assert_eq!(fate(&record, ask()), Fate::Refused);
}

/// The page is left and shown again on another thread (the constellation's) while its questions and
/// reads are looked at. The rule asks the record once, so what it decides about a message holds for
/// all that it does with it: a question that is dropped is not left open, and none is passed on
/// that was not counted; a read is never passed on without an act; a title is in time or late, and
/// never a fault.
#[test]
fn check_44_a_page_that_is_left_while_it_asks_leaves_no_question_open() {
    const TIMES: usize = 100_000;
    let [tab] = tabs();
    let record = process_with_a_page_in(tab);
    // One question stays open all the while. If one is passed on and was not counted, its answer
    // closes this one instead, and a place too many is free in the end.
    assert!(record.open_question());
    let ask = || permission(tab, page(1), false, callback());
    let read = || {
        let reader = ClipboardReader::Page(source(page(1), false));
        EmbedderMsg::GetClipboardText(tab, reader, callback())
    };
    let ask_and_read = || {
        let (mut asked, mut reads_passed, mut titles_refused) = (0, 0, 0);
        for _ in 0..TIMES {
            if embedder::rule(&record, ask()).is_some() {
                asked += 1;
                // As when the window answers.
                record.close_question();
            }
            if embedder_passes(&record, read()) {
                reads_passed += 1;
            }
            let title = EmbedderMsg::ChangePageTitle(tab, None);
            if embedder::check(&record, &title).is_err() {
                titles_refused += 1;
            }
        }
        (asked, reads_passed, titles_refused)
    };
    let (asked, reads_passed, titles_refused) = std::thread::scope(|scope| {
        let process = scope.spawn(ask_and_read);
        while !process.is_finished() {
            record.leave_tab(page(1));
            std::thread::yield_now();
            record.enter_tab(page(1));
            std::thread::yield_now();
        }
        process.join().expect("the process's messages are ruled")
    });
    assert!(asked > 0 && asked < TIMES, "{asked} of {TIMES} were asked");
    assert_eq!(reads_passed, 0, "reads without an act of the person");
    assert_eq!(titles_refused, 0, "a late title is no fault");

    // The page is shown, and every place for an open question but the first is free.
    let ask = || fate(&record, Said::Embedder(ask()));
    for number in 2..=preck_broker::MOST_OPEN_QUESTIONS {
        assert_eq!(ask(), Fate::Passed, "question {number}");
    }
    assert_eq!(ask(), Fate::Refused, "one more than may be open");
}

/// What shows nothing and asks nobody goes on for a page in the session history: it keeps its
/// pictures and fonts, takes away its own menu, and gives back the events that it did not get to.
#[test]
fn check_44_what_shows_nothing_goes_on_for_a_page_in_the_history() {
    let [tab] = tabs();
    let record = process_with_a_page_in(tab);
    record.leave_tab_at(page(1), long_ago());
    let painter = PainterId::from(tab);
    let console =
        EmbedderMsg::ShowConsoleApiMessage(Some(tab), ConsoleLogLevel::Log, "hello".to_owned());
    for (name, said) in [
        (
            "HideEmbedderControl",
            Said::Embedder(EmbedderMsg::HideEmbedderControl(control(tab, page(1)))),
        ),
        (
            "InputEventsHandled",
            Said::Embedder(EmbedderMsg::InputEventsHandled(tab, Vec::new())),
        ),
        (
            "ClearCursors",
            Said::Embedder(EmbedderMsg::ClearCursors(tab, Vec::new())),
        ),
        (
            "GetWindowRect",
            Said::Embedder(EmbedderMsg::GetWindowRect(tab, sender())),
        ),
        (
            "GetScreenMetrics",
            Said::Embedder(EmbedderMsg::GetScreenMetrics(tab, sender())),
        ),
        ("ShowConsoleApiMessage", Said::Embedder(console)),
        (
            "SendInitialTransaction",
            Said::Paint(PaintMessage::SendInitialTransaction(tab, page(1).into())),
        ),
        (
            "GenerateImageKeysForPipeline",
            Said::Paint(PaintMessage::GenerateImageKeysForPipeline(tab, page(1), 1)),
        ),
        (
            "UpdateImages",
            Said::Paint(PaintMessage::UpdateImages(painter, Default::default())),
        ),
        (
            "RemoveFonts",
            Said::Paint(PaintMessage::RemoveFonts(painter, Vec::new(), Vec::new())),
        ),
    ] {
        assert_eq!(fate(&record, said), Fate::Passed, "{name}");
    }
}

/// Check 26 with Back: the page says its title as soon as it is woken, and the constellation makes
/// it the active one only after that. The title was dropped until #802 if the page was fast.
#[test]
fn check_26_a_page_that_is_shown_again_sets_the_title_before_it_is_made_active() {
    let [tab] = tabs();
    let record = process_with_a_page_in(tab);
    let title = || Said::Embedder(EmbedderMsg::ChangePageTitle(tab, None));
    record.activate_top_level(page(1), Epoch(1));
    assert_eq!(fate(&record, title()), Fate::Passed);
    record.leave_tab(page(1));
    assert_eq!(fate(&record, title()), Fate::Dropped, "left");
    record.leave_top_level(page(1));
    record.enter_tab(page(1));
    assert_eq!(fate(&record, title()), Fate::Passed, "shown again");
    // Its accessibility tree waits for the constellation's epoch, as that of a new page.
    let tree = accesskit::TreeId::from(page(1));
    assert!(!record.may_update_accessibility_tree(tab, tree, Epoch(1)));
    record.activate_top_level(page(1), Epoch(3));
    assert!(record.may_update_accessibility_tree(tab, tree, Epoch(3)));
}
