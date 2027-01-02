// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the first process lets a worker's manager say to the constellation (issue #400, check 37,
//! F11 (b) and F21 of `docs/design/process-broker.md`).
//!
//! The manager of the shared workers of an origin is a process of its own. Its workers were given
//! the constellation's own sender, so a manager that had been taken over said any page message
//! for any page. Now its channel ends in a gate (`admit_worker_script_to_constellation`): the
//! messages that only a page sends are refused, and the rest pass the rules of a page's process
//! against the pages that connected to the manager.

use std::sync::{Arc, Once, mpsc};
use std::time::{Duration, Instant};

use euclid::default::Size2D;
use paint_api::PaintMessage;
use preck_broker::constellation::{self, Message};
use preck_broker::{
    MOST_REFUSALS_IN_WINDOW, ProcessRecord, RELEASED_GRACE, admit_worker_script_to_constellation,
    paint,
};
use servo_base::generic_channel::{GenericCallback, GenericSender, channel};
use servo_base::id::{
    BroadcastChannelRouterId, MessagePortId, MessagePortRouterId, PainterId, PipelineId,
    PipelineNamespace, PipelineNamespaceId, ScriptEventLoopId, TEST_PIPELINE_ID, TEST_WEBVIEW_ID,
    WebViewId, WorkerId,
};
use servo_canvas_traits::canvas::{CanvasId, CanvasMsg};
use servo_config::opts::{self, Opts};
use servo_constellation_traits::{
    BroadcastChannelMsg, ConstellationInterest, LoadData, NavigationHistoryBehavior,
    PortMessageTask, ScriptToConstellationMessage as M,
};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::{MutableOrigin, ServoUrl};
use webrender_api::IdNamespace;
use webrender_api::units::LayoutVector2D;

fn in_several_processes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
        // A worker asks for a connection to client storage only while this is on (check 69).
        let mut preferences = servo_config::prefs::get().clone();
        preferences.dom_storage_manager_api_enabled = true;
        servo_config::prefs::set(preferences);
    });
}

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

fn page(index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: servo_base::id::Index::new(index).expect("an index"),
    }
}

/// The record of a shared worker manager for the origin of `www.own.example`, which one page
/// connected to; and the web view of that page.
fn manager() -> (Arc<ProcessRecord>, WebViewId, PipelineId) {
    // Before anything reads the options: a read starts them with the defaults, and a later
    // `initialize_options` then panics (which test runs first is not fixed).
    in_several_processes();
    // The namespace of ids is one for each thread, and each test runs on a thread of its own.
    PipelineNamespace::install(PipelineNamespaceId(9));
    let at = url("http://www.own.example/page.html");
    let record = ProcessRecord::for_origin("SharedWorkerManager(test)", &at.origin());
    let webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let connected = page(1);
    record.hold_pipeline(connected, webview, &at);
    // The namespace of the manager's thread, which the constellation gave it (check 64).
    record.note_namespace(PipelineNamespaceId(9));
    (record, webview, connected)
}

/// The messages that a worker sends, for the page that it was made for.
fn worker_messages() -> Vec<(&'static str, M)> {
    let origin = url("http://www.own.example/").origin();
    let routers = BroadcastChannelRouterId::new();
    // One worker: its provider is registered, set going and taken away, in that order.
    let worker = WorkerId(uuid::Uuid::new_v4());
    vec![
        (
            "NewMessagePort",
            M::NewMessagePort(MessagePortRouterId::new(), MessagePortId::new()),
        ),
        (
            "EntanglePorts",
            M::EntanglePorts(MessagePortId::new(), MessagePortId::new()),
        ),
        (
            "DisentanglePorts",
            M::DisentanglePorts(MessagePortId::new(), None),
        ),
        (
            "MessagePortShipped",
            M::MessagePortShipped(MessagePortId::new()),
        ),
        (
            "RemoveMessagePortRouter",
            M::RemoveMessagePortRouter(MessagePortRouterId::new()),
        ),
        (
            "NewBroadcastChannelNameInRouter",
            M::NewBroadcastChannelNameInRouter(routers, "x".into(), origin.clone()),
        ),
        (
            "RemoveBroadcastChannelNameInRouter",
            M::RemoveBroadcastChannelNameInRouter(routers, "x".into(), origin.clone()),
        ),
        (
            "RemoveBroadcastChannelRouter",
            M::RemoveBroadcastChannelRouter(routers, origin.clone()),
        ),
        (
            "NewMessagePortRouter",
            M::NewMessagePortRouter(
                MessagePortRouterId::new(),
                GenericCallback::new(|_| {}).expect("a callback"),
            ),
        ),
        (
            "RerouteMessagePort",
            M::RerouteMessagePort(
                MessagePortId::new(),
                PortMessageTask {
                    origin: origin.clone(),
                    data: Default::default(),
                },
            ),
        ),
        (
            "CompleteMessagePortTransfer",
            M::CompleteMessagePortTransfer(MessagePortRouterId::new(), Vec::new()),
        ),
        (
            "MessagePortTransferResult",
            M::MessagePortTransferResult(
                MessagePortRouterId::new(),
                Vec::new(),
                Default::default(),
            ),
        ),
        (
            "NewBroadcastChannelRouter",
            M::NewBroadcastChannelRouter(
                routers,
                GenericCallback::new(|_| {}).expect("a callback"),
                origin.clone(),
            ),
        ),
        (
            "NewClientStorageConnection",
            M::NewClientStorageConnection(
                origin.clone(),
                GenericCallback::new(|_| {}).expect("a callback"),
            ),
        ),
        (
            "ScheduleBroadcast",
            M::ScheduleBroadcast(
                routers,
                BroadcastChannelMsg {
                    origin,
                    channel_name: "x".into(),
                    data: Default::default(),
                },
            ),
        ),
        (
            "RegisterWorkerAnimationFrameProvider",
            M::RegisterWorkerAnimationFrameProvider(worker, channel().expect("a channel").0),
        ),
        (
            "ChangeWorkerAnimationFrameProviderState",
            M::ChangeWorkerAnimationFrameProviderState(worker, true),
        ),
        (
            "UnregisterWorkerAnimationFrameProvider",
            M::UnregisterWorkerAnimationFrameProvider(worker),
        ),
    ]
}

/// The messages that only a page sends, which a worker's manager is refused.
fn page_messages(own_page: PipelineId, webview: WebViewId) -> Vec<(&'static str, M)> {
    let mut load = LoadData::new_for_no_page(url("http://www.own.example/else"));
    load.creator_pipeline_id = Some(own_page);
    vec![
        (
            "LoadUrl",
            M::LoadUrl(load, NavigationHistoryBehavior::Push, Default::default()),
        ),
        ("TitleChanged", M::TitleChanged(own_page, "a".into())),
        (
            "SetFinalUrl",
            M::SetFinalUrl(url("http://www.own.example/x")),
        ),
        ("ActivateDocument", M::ActivateDocument),
        (
            "SetDocumentOriginDetails",
            M::SetDocumentOriginDetails(
                MutableOrigin::new(url("http://www.own.example/").origin()).snapshot(),
                Vec::new(),
            ),
        ),
        ("TopLevelHeadParsed", M::TopLevelHeadParsed),
        ("DiscardDocument", M::DiscardDocument { left: true }),
        ("DiscardLeftPage", M::DiscardLeftPage),
        ("FireBeforeUnloadInFrames", M::FireBeforeUnloadInFrames),
        ("PostRedirectedToGet", M::PostRedirectedToGet),
        ("ResendForm", M::ResendForm),
        ("PipelineExited", M::PipelineExited),
        ("TriggerGarbageCollection", M::TriggerGarbageCollection),
        (
            "RegisterInterest",
            M::RegisterInterest(ConstellationInterest::StorageEvent),
        ),
        (
            "DiscardTopLevelBrowsingContext",
            M::DiscardTopLevelBrowsingContext,
        ),
        (
            "PostMessage",
            M::PostMessage {
                target: webview.into(),
                source: own_page,
                target_origin: None,
                source_origin: url("http://www.own.example/").origin(),
                data: Default::default(),
            },
        ),
    ]
}

#[test]
fn check_37_a_worker_manager_sends_what_a_worker_sends_and_no_page_message() {
    // `constellation::worker_may_send` and `worker_rule`.
    let (record, webview, connected) = manager();
    // For the page that connected, with its web view or with the worker's placeholder.
    for view in [webview, TEST_WEBVIEW_ID] {
        for (name, message) in worker_messages() {
            let passed = constellation::worker_rule(&record, (view, connected, message));
            assert!(
                passed.is_some(),
                "{name} for the page that connected ({view:?})"
            );
        }
    }
    assert_eq!(record.refused(), 0);

    for (name, message) in page_messages(connected, webview) {
        assert!(!constellation::worker_may_send(&message), "{name}");
        let passed = constellation::worker_rule(&record, (webview, connected, message));
        assert!(passed.is_none(), "{name} is a page's message");
    }
    assert_eq!(record.refused(), page_messages(connected, webview).len());

    // What waits for an answer gets one, so that the worker does not wait for ever.
    let (sender, receiver) = channel().expect("a channel");
    let passed = constellation::worker_rule(
        &record,
        (
            webview,
            connected,
            M::GetBrowsingContextInfo(connected, sender),
        ),
    );
    assert!(
        passed.is_none(),
        "GetBrowsingContextInfo is a page's message"
    );
    assert_eq!(receiver.recv().expect("an answer"), None);
}

#[test]
fn check_37_a_worker_manager_speaks_only_for_the_pages_that_connected_to_it() {
    // The pipeline rule of `constellation::check`, reached by `worker_rule`.
    let (record, webview, connected) = manager();
    let other_page = page(500);
    let other_webview = WebViewId::new(PainterId::from(IdNamespace(4)));
    let say = |view: WebViewId, pipeline: PipelineId| {
        constellation::worker_rule(
            &record,
            (
                view,
                pipeline,
                M::EntanglePorts(MessagePortId::new(), MessagePortId::new()),
            ),
        )
        .is_some()
    };
    assert!(say(webview, connected), "the page that connected");
    assert!(
        say(TEST_WEBVIEW_ID, connected),
        "the same, as a worker names it"
    );
    assert!(!say(webview, other_page), "a page that did not connect");
    assert!(
        !say(TEST_WEBVIEW_ID, other_page),
        "the same, as a worker names it"
    );
    assert!(
        !say(other_webview, connected),
        "a web view that is not the page's"
    );
    // A second page connects: now it is spoken for as well.
    record.hold_pipeline(
        other_page,
        other_webview,
        &url("http://www.own.example/second"),
    );
    assert!(
        say(other_webview, other_page),
        "a second page that connected"
    );
    assert!(say(webview, connected), "and the first still");
    // The log is for no page.
    let logged = constellation::worker_rule(
        &record,
        (
            TEST_WEBVIEW_ID,
            TEST_PIPELINE_ID,
            M::LogEntry(
                None,
                None,
                servo_constellation_traits::LogEntry::Panic("a".into(), "b".into()),
            ),
        ),
    );
    assert!(logged.is_some());
    // A manager's process has no logger that names an event loop, and its record has none.
    let named = constellation::worker_rule(
        &record,
        (
            TEST_WEBVIEW_ID,
            TEST_PIPELINE_ID,
            M::LogEntry(
                Some(ScriptEventLoopId::new()),
                None,
                servo_constellation_traits::LogEntry::Panic("a".into(), "b".into()),
            ),
        ),
    );
    assert!(named.is_none(), "a log line that names an event loop");
}

#[test]
fn check_37_the_channel_of_a_worker_manager_is_a_gate_that_applies_the_rule() {
    // `admit_worker_script_to_constellation`: what the manager's process sends goes through
    // `worker_rule` on the gate's thread, in order, and only what passes reaches the constellation.
    let (record, webview, connected) = manager();
    let (constellation_sender, constellation_port) = channel::<Message>().expect("a channel");
    let (heard, heard_port) = mpsc::channel::<&'static str>();
    std::thread::spawn(move || {
        while let Ok((_, _, message)) = constellation_port.recv() {
            let _ = heard.send(constellation::variant_name(&message));
        }
    });
    let gate = admit_worker_script_to_constellation(&record, constellation_sender);
    let say = |message: M| gate.send((webview, connected, message)).expect("the gate");
    say(M::NewMessagePort(
        MessagePortRouterId::new(),
        MessagePortId::new(),
    ));
    say(M::TriggerGarbageCollection);
    say(M::EntanglePorts(MessagePortId::new(), MessagePortId::new()));
    let wait = Duration::from_secs(10);
    assert_eq!(heard_port.recv_timeout(wait), Ok("NewMessagePort"));
    assert_eq!(heard_port.recv_timeout(wait), Ok("EntanglePorts"));
    assert_eq!(record.refused(), 1, "the page's message");
    assert_eq!(record.refusals()[0].message, "TriggerGarbageCollection");

    // A page that did not connect.
    gate.send((
        webview,
        page(500),
        M::EntanglePorts(MessagePortId::new(), MessagePortId::new()),
    ))
    .expect("the gate");
    say(M::DisentanglePorts(MessagePortId::new(), None));
    assert_eq!(heard_port.recv_timeout(wait), Ok("DisentanglePorts"));
    assert_eq!(record.refused(), 2);
    // What passed is said, once for the channel: how the smoke test knows that the channel of a
    // manager is the gate (it passes the first message of its worker).
    assert!(record.has_passed(constellation::CHANNEL));
    assert!(!record.has_passed(paint::CHANNEL));
    let scrolled = paint::rule(
        &record,
        PaintMessage::ScrollViewportByKey(webview, LayoutVector2D::zero(), false, 1),
    );
    assert!(scrolled.is_some());
    assert!(record.has_passed(paint::CHANNEL));
}

#[test]
fn check_37_a_worker_asks_for_the_canvas_of_an_offscreen_canvas() {
    // `OffscreenCanvas` is exposed to workers, and `CanvasState::new` sends
    // `CreateCanvasPaintThread` from any global: the manager of a shared worker is a page's
    // process in this (found in the review of round 1: the 2D context of an `OffscreenCanvas` in a
    // shared worker was `null` when several processes ran). The message passes `worker_rule`, the
    // answer goes through the first process once more (the canvas is the manager's, and its sender
    // is the manager's gate), and a request beyond what a process may have is refused and answered.
    let (record, webview, connected) = manager();
    let (reply, answers) =
        channel::<Option<(GenericSender<CanvasMsg>, CanvasId)>>().expect("a channel");
    let passed = constellation::worker_rule(
        &record,
        (
            webview,
            connected,
            M::CreateCanvasPaintThread(Size2D::new(300, 150), reply),
        ),
    );
    let Some((_, _, M::CreateCanvasPaintThread(_, interposed))) = passed else {
        panic!("a worker's request for a canvas must pass, with its reply interposed");
    };
    // The constellation makes the canvas thread and answers.
    let (thread, _commands) = channel::<CanvasMsg>().expect("a channel");
    interposed
        .send(Some((thread, CanvasId(7))))
        .expect("the first process's reply");
    let (_gate, id) = answers
        .recv()
        .expect("an answer")
        .expect("a canvas for the manager");
    assert_eq!(id, CanvasId(7));
    assert_eq!(record.canvases_held(), 1, "the canvas is the manager's");
    assert_eq!(record.refused(), 0);

    // A canvas beyond what a process may have: refused, and the worker is answered.
    let (reply, answers) =
        channel::<Option<(GenericSender<CanvasMsg>, CanvasId)>>().expect("a channel");
    let passed = constellation::worker_rule(
        &record,
        (
            webview,
            connected,
            M::CreateCanvasPaintThread(Size2D::new(u64::MAX, u64::MAX), reply),
        ),
    );
    assert!(passed.is_none(), "a canvas that no process may have");
    assert_eq!(record.refused(), 1);
    assert_eq!(record.refusals()[0].message, "CreateCanvasPaintThread");
    assert!(
        answers.recv().expect("an answer").is_none(),
        "the worker waits for an answer for ever"
    );
    // And for a page that did not connect.
    let (reply, _answers) =
        channel::<Option<(GenericSender<CanvasMsg>, CanvasId)>>().expect("a channel");
    assert!(
        constellation::worker_rule(
            &record,
            (
                webview,
                page(500),
                M::CreateCanvasPaintThread(Size2D::new(1, 1), reply),
            ),
        )
        .is_none()
    );
}

/// A record that a page left `RELEASED_GRACE` and a second ago, as the first process's own
/// record of a page process is when its page was closed more than the grace ago.
fn leave(record: &ProcessRecord, pipeline: PipelineId) {
    record.release_pipeline_at(
        pipeline,
        Instant::now() - RELEASED_GRACE - Duration::from_secs(1),
    );
}

#[test]
fn check_37_a_page_that_has_gone_is_not_spoken_for_by_the_manager_any_more() {
    // What `Constellation::handle_pipeline_exited` does for each manager: the page is released
    // from its record, as `Drop for Pipeline` does from its event loop's. Before, the manager
    // held every page that ever connected, for paint as well: after the tab had gone to a page
    // of another site (another process), the manager still passed `ScrollViewportByKey`,
    // `RemoveFonts` and the port messages for it (the second review of round 1, finding 1).
    let (record, webview, connected) = manager();
    let painter = PainterId::from(webview);
    let scroll = || PaintMessage::ScrollViewportByKey(webview, LayoutVector2D::zero(), false, 1);
    let remove_fonts = || PaintMessage::RemoveFonts(painter, Vec::new(), Vec::new());
    let entangle = |record: &Arc<ProcessRecord>| {
        constellation::worker_rule(
            record,
            (
                webview,
                connected,
                M::EntanglePorts(MessagePortId::new(), MessagePortId::new()),
            ),
        )
        .is_some()
    };
    // While the page is there, all three pass (the control).
    assert!(paint::check(&record, &scroll()).is_ok());
    assert!(paint::check(&record, &remove_fonts()).is_ok());
    assert!(entangle(&record));

    // Closed, and the grace is over.
    leave(&record, connected);
    assert!(
        paint::check(&record, &scroll()).is_err(),
        "the paint gate passes a tab that the manager's page has left"
    );
    assert!(
        paint::check(&record, &remove_fonts()).is_err(),
        "the paint gate passes the painter of a page that has left"
    );
    assert!(
        !entangle(&record),
        "the constellation gate passes a page that has left"
    );

    // Another page of the same tab (a second connect) is held on its own and still passes.
    let second = page(2);
    record.hold_pipeline(second, webview, &url("http://www.own.example/second"));
    assert!(paint::check(&record, &scroll()).is_ok());
    assert!(paint::check(&record, &remove_fonts()).is_ok());
    leave(&record, second);
    assert!(paint::check(&record, &scroll()).is_err());
}

#[test]
fn check_37_a_manager_keeps_the_page_for_the_grace_after_it_left() {
    // The page's process is told that it is closed a little after the constellation knows, and
    // names it until then, so the manager's record does the same (`RELEASED_GRACE`).
    let say = |record: &Arc<ProcessRecord>, webview: WebViewId, connected: PipelineId| {
        constellation::worker_rule(
            record,
            (
                webview,
                connected,
                M::EntanglePorts(MessagePortId::new(), MessagePortId::new()),
            ),
        )
        .is_some()
    };
    let (record, webview, connected) = manager();
    record.release_pipeline(connected);
    assert!(say(&record, webview, connected), "within the grace");
    // A second record, for the same page (the namespace of ids is set once for each thread).
    let record = ProcessRecord::for_origin(
        "SharedWorkerManager(second)",
        &url("http://www.own.example/page.html").origin(),
    );
    record.hold_pipeline(connected, webview, &url("http://www.own.example/page.html"));
    leave(&record, connected);
    assert!(!say(&record, webview, connected), "after the grace");
}

/// Issue #844: a shared worker speaks for the page that made it for as long as it runs, also when
/// that page has gone and others use the worker. It is refused, and an honest one gets there as
/// often as it sends, so this does not end the manager. A page that the record never held does.
#[test]
fn check_50_a_manager_is_not_ended_for_speaking_for_a_page_that_has_gone() {
    let (record, webview, connected) = manager();
    leave(&record, connected);
    let origin = url("http://www.own.example/").origin();
    let say_in = |webview, pipeline| {
        for _ in 0..MOST_REFUSALS_IN_WINDOW {
            let task = PortMessageTask {
                origin: origin.clone(),
                data: Default::default(),
            };
            let message = M::RerouteMessagePort(MessagePortId::new(), task);
            let passed = constellation::worker_rule(&record, (webview, pipeline, message));
            assert!(passed.is_none());
        }
    };
    let why = || record.why_to_end(Duration::from_secs(60));

    say_in(webview, connected);
    assert_eq!(record.refused(), MOST_REFUSALS_IN_WINDOW);
    assert_eq!(why(), None);

    say_in(webview, page(500));
    assert!(why().is_some());
}

/// Issue #1489: a manager that names the page that has gone with a window that no page of its
/// record was in is not an honest one.
#[test]
fn check_50_a_manager_that_names_a_window_that_it_never_held_is_ended() {
    let (record, _, connected) = manager();
    leave(&record, connected);
    let never_held = WebViewId::new(PainterId::from(IdNamespace(77)));
    for _ in 0..MOST_REFUSALS_IN_WINDOW {
        let ports = M::EntanglePorts(MessagePortId::new(), MessagePortId::new());
        let passed = constellation::worker_rule(&record, (never_held, connected, ports));
        assert!(passed.is_none());
    }
    assert!(record.why_to_end(Duration::from_secs(60)).is_some());
}
