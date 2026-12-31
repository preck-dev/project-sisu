// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A process that broke the rules (check 50) is not listened to any more (issue #1334): from that
//! moment every gate drops what it sends or has sent, and counts nothing more for it. One test
//! for each gate: the one loop behind `gate` and all the gates made from it, the channel to the
//! network through the real gate, painting (as a message arrives, and while it waits), the
//! namespace gate (likewise), the embedder, the routes without rules, and the constellation's
//! second look. The last check
//! of the thread of painting is in `tests/display_list.rs`.

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Once};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use embedder_traits::{ConsoleLogLevel, EmbedderMsg, EventLoopWaker, JavaScriptEvaluationId};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, RequestBuilder};
use net_traits::{
    BlobTokenRevocationRequest, CoreResourceMsg, FetchChannels, FetchResponseMsg, ResourceThreads,
};
use paint_api::{ImageUpdate, PaintMessage, SerializableImageData};
use preck_broker::constellation::{self, Pages};
use preck_broker::profilers::namespace_gate_at;
use preck_broker::{
    MOST_REFUSALS_IN_WINDOW, NamespaceRate, ProcessRecord, admit, admit_callback,
    admit_namespace_requests, admit_paint, admit_paint_relay, admit_relay, admit_resource_threads,
    gate,
};
use preck_media::MediaProcessRequest;
use profile_traits::generic_callback::GenericCallback as ProfileCallback;
use profile_traits::mem;
use serde::{Deserialize, Serialize};
use servo_base::Epoch;
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSender, GenericSharedMemory, channel,
};
use servo_base::id::{
    BrowsingContextId, CookieStoreId, HistoryStateId, PainterId, PipelineId, PipelineNamespace,
    PipelineNamespaceId, PipelineNamespaceRequest, WebViewId,
};
use servo_canvas_traits::canvas::{CanvasCommand, CanvasId};
use servo_canvas_traits::webgl::{WebGLContextId, WebGLMsg};
use servo_config::opts::{self, Opts};
use servo_constellation_traits::ScriptToConstellationMessage as M;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage_traits::StorageThreads;
use uuid::Uuid;
use webrender_api::{
    FontKey, IdNamespace, ImageDescriptor, ImageDescriptorFlags, ImageFormat, ImageKey,
};
use webxr_api::{RegistryMsg, SessionMode};

const LONG: Duration = Duration::from_secs(10);
const SHORT: Duration = Duration::from_millis(500);

fn own() -> ServoUrl {
    ServoUrl::parse("http://www.own.example/page.html").expect("an address")
}

/// The record of a process that holds one page, the page and its web view.
fn process() -> (Arc<ProcessRecord>, PipelineId, WebViewId) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Default::default()
        });
    });
    thread_local! {
        static NAMESPACE: () = PipelineNamespace::install(PipelineNamespaceId(9));
    }
    NAMESPACE.with(|_| {});
    let record = ProcessRecord::quiet("rule breaker");
    let webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: servo_base::id::Index::new(1).expect("an index"),
    };
    record.hold_pipeline(page, webview, &own());
    record.hold_url(&own());
    (record, page, webview)
}

/// Refuse the process until check 50 has decided to end it.
fn break_the_rules(record: &ProcessRecord) {
    for _ in 0..MOST_REFUSALS_IN_WINDOW {
        record.refuse("test", "test", "on purpose".to_owned());
    }
}

/// The gate that all the others are made from: nothing is passed on, no rule is asked, a message
/// that does not read is not counted. Another process's gate, and the process's own before the
/// decision, pass what they are given.
#[test]
fn a_gate_drops_what_a_rule_breaker_sends() {
    let (record, ..) = process();
    let (other, ..) = process();
    let (target, port) = channel::<u32>().expect("a channel");
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    let own_gate = gate(&record, "test", target.clone(), move |_, message| {
        counted.fetch_add(1, Ordering::SeqCst);
        Some(message)
    });
    let other_gate = gate(&other, "test", target, |_, message| Some(message));
    own_gate.send(1).expect("sending");
    assert_eq!(port.try_recv_timeout(LONG).ok(), Some(1));

    break_the_rules(&record);
    own_gate.send(2).expect("sending");
    // The same channel, written with what it does not carry.
    let (sender, receiver) = ipc_channel::ipc::channel::<GenericSender<u32>>().expect("a channel");
    sender.send(own_gate).expect("sending the sender");
    let unreadable = receiver.to_opaque().to::<GenericSender<String>>();
    let unreadable = unreadable.recv().expect("the sender");
    unreadable.send("not a number".to_owned()).expect("sending");

    assert!(port.try_recv_timeout(SHORT).is_err());
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(record.refused(), MOST_REFUSALS_IN_WINDOW);
    record.refuse("test", "test", "one more".to_owned());
    assert_eq!(record.refused(), MOST_REFUSALS_IN_WINDOW);

    other_gate.send(3).expect("sending");
    assert_eq!(port.try_recv_timeout(LONG).ok(), Some(3));
}

/// Whether `message` reaches its target when the decision falls while its rule runs.
fn passes_though_decided_during_the_rule<T>(message: T) -> bool
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
{
    let (record, ..) = process();
    let (target, port) = channel::<T>().expect("a channel");
    let (ruled, has_ruled) = bounded(1);
    let gate = gate(&record, "test", target, move |record, message| {
        break_the_rules(record);
        let _ = ruled.send(());
        Some(message)
    });
    gate.send(message).expect("sending");
    has_ruled.recv_timeout(LONG).expect("the rule");
    port.try_recv_timeout(SHORT).is_ok()
}

/// What a rule has taken off the record reaches its target all the same, or the first process
/// would keep it after the process has ended. Other messages of the same channels do not.
#[test]
fn a_gate_passes_what_gives_something_back() {
    // Also for the numbers of the cookie listener and the history state.
    let (_, page, _) = process();
    let canvas = |command| (CanvasId(1), vec![command]);
    let batch = |last| (CanvasId(1), vec![CanvasCommand::PopClips(0), last]);
    assert!(passes_though_decided_during_the_rule(canvas(
        CanvasCommand::Destroy
    )));
    assert!(passes_though_decided_during_the_rule(batch(
        CanvasCommand::Destroy
    )));
    assert!(!passes_though_decided_during_the_rule(canvas(
        CanvasCommand::PopClips(0)
    )));
    assert!(!passes_though_decided_during_the_rule(batch(
        CanvasCommand::PopClips(0)
    )));

    assert!(passes_though_decided_during_the_rule(
        WebGLMsg::RemoveContext(WebGLContextId(1))
    ));
    assert!(!passes_though_decided_during_the_rule(WebGLMsg::Exit));

    assert!(passes_though_decided_during_the_rule(
        mem::ProfilerMsg::UnregisterReporter("a reporter".to_owned())
    ));
    assert!(!passes_though_decided_during_the_rule(
        mem::ProfilerMsg::Exit
    ));

    assert!(passes_though_decided_during_the_rule(
        CoreResourceMsg::RevokeTokenForFile(BlobTokenRevocationRequest {
            blob_id: Uuid::new_v4(),
            token: Uuid::new_v4(),
        })
    ));
    assert!(passes_though_decided_during_the_rule(
        CoreResourceMsg::RemoveCookieListener(CookieStoreId::new())
    ));
    assert!(passes_though_decided_during_the_rule(
        CoreResourceMsg::RemoveHistoryStates(vec![HistoryStateId::new()])
    ));
    assert!(!passes_though_decided_during_the_rule(
        CoreResourceMsg::SetHistoryState(HistoryStateId::new(), Vec::new())
    ));

    assert!(passes_though_decided_during_the_rule(
        MediaProcessRequest::Lost {
            event_loop: None,
            page: (1, NonZeroU32::MIN),
            number: 1,
        }
    ));

    assert!(passes_though_decided_during_the_rule(
        RegistryMsg::RemoveDeviceChangeCallbacks(page)
    ));
    assert!(!passes_though_decided_during_the_rule(
        RegistryMsg::SetDeviceChangeCallback(
            page,
            GenericCallback::new(|_| {}).expect("a callback")
        )
    ));
    assert!(!passes_though_decided_during_the_rule(
        RegistryMsg::SupportsSession(
            SessionMode::Inline,
            ProfileCallback::new(|_| {}).expect("a callback")
        )
    ));
}

/// A message whose own rule counts the last refusal and lets it go on is dropped too.
#[test]
fn a_gate_drops_the_message_that_its_rule_found_the_last_fault_in() {
    let (record, ..) = process();
    let (target, port) = channel::<u32>().expect("a channel");
    let gate = gate(&record, "test", target, |record, message| {
        break_the_rules(record);
        Some(message)
    });
    gate.send(1).expect("sending");
    assert!(port.try_recv_timeout(SHORT).is_err());
}

/// The channel to the network, of a process whose record is still open: `keepalive` or not, with
/// a reply sender or without. A process that only ends gets the same requests through.
#[test]
fn the_network_gate_drops_what_a_rule_breaker_sends() {
    for broke in [false, true] {
        let (record, page, webview) = process();
        let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
        let gate = admit_resource_threads(&record, &ResourceThreads::new(to_network)).core_thread;
        if broke {
            break_the_rules(&record);
        }
        let builder = || {
            RequestBuilder::new(
                Some(webview),
                UrlWithBlobClaim::for_url(own()).expect("not a blob address"),
                Referrer::NoReferrer,
            )
            .origin(own().origin())
            .pipeline_id(Some(page))
        };
        let mut keepalive = builder();
        keepalive.keep_alive = true;
        gate.send(CoreResourceMsg::Fetch(keepalive, FetchChannels::Prefetch))
            .expect("sending");
        let (callback, _answers) =
            GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
        gate.send(CoreResourceMsg::Fetch(
            builder(),
            FetchChannels::ResponseMsg(callback),
        ))
        .expect("sending");

        let mut passed = 0;
        while let Ok(message) =
            port.try_recv_timeout(if passed < 2 && !broke { LONG } else { SHORT })
        {
            assert!(matches!(message, CoreResourceMsg::Fetch(..)));
            passed += 1;
        }
        assert_eq!(passed, if broke { 0 } else { 2 });
    }
}

/// Wakes nothing, but holds the thread of painting's gate at its first message until `release`.
#[derive(Clone)]
struct HoldsTheGate {
    held: Sender<()>,
    release: Receiver<()>,
}

impl EventLoopWaker for HoldsTheGate {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        if thread::current().name() == Some("Gate:paint") {
            let _ = self.held.send(());
            let _ = self.release.recv_timeout(LONG);
        }
    }
}

#[test]
fn painting_drops_what_a_rule_breaker_sent_and_still_sends() {
    let (record, page, webview) = process();
    let (painting, port) = unbounded();
    let (held, is_held) = bounded(16);
    let (release, released) = bounded(16);
    let waker = HoldsTheGate {
        held,
        release: released,
    };
    let api = admit_paint(&record, painting, Box::new(waker));
    let epoch = |number| api.update_epoch(webview, page, Epoch(number));
    let next = |wait| match port.recv_timeout(wait) {
        Ok(Ok(PaintMessage::UpdateEpoch { epoch, .. })) => Some(epoch.0),
        _ => None,
    };

    epoch(1);
    assert_eq!(next(LONG), Some(1));
    is_held.recv_timeout(LONG).expect("the gate's thread");
    // Passes the rule and waits for the gate's thread.
    epoch(2);
    thread::sleep(SHORT);
    break_the_rules(&record);
    // Sent after the decision: dropped as it arrives, with what it holds. It does not wait for
    // the gate's thread.
    let (answered, answer) = bounded(1);
    let asking = api.clone();
    thread::spawn(move || answered.send(asking.generate_image_key_blocking(webview)));
    assert_eq!(answer.recv_timeout(SHORT * 4), Ok(None));
    release.send(()).expect("releasing");
    assert_eq!(next(SHORT), None);
}

/// Painting, too, hears of what gives something back: the deletion of fonts and images that
/// passed the rule before the decision. Of an update of images only the deletions go on.
#[test]
fn painting_passes_what_gives_something_back() {
    let (record, _, webview) = process();
    let painter = PainterId::from(webview);
    let (painting, port) = unbounded();
    let (held, is_held) = bounded(16);
    let (release, released) = bounded(16);
    let waker = HoldsTheGate {
        held,
        release: released,
    };
    let api = admit_paint(&record, painting, Box::new(waker));
    let next = |wait| port.recv_timeout(wait).ok().and_then(Result::ok);
    let image = |number| {
        let key = ImageKey(IdNamespace(3), number);
        let asking = api.clone();
        let (answered, answer) = bounded(1);
        thread::spawn(move || answered.send(asking.generate_image_key_blocking(webview)));
        let Some(PaintMessage::GenerateImageKey(_, reply)) = next(LONG) else {
            panic!("a request for a key");
        };
        reply.send(key).expect("the answer");
        assert_eq!(answer.recv_timeout(LONG), Ok(Some(key)));
        is_held.recv_timeout(LONG).expect("the gate's thread");
        release.send(()).expect("releasing");
        key
    };
    let add = |key| {
        let descriptor =
            ImageDescriptor::new(1, 1, ImageFormat::BGRA8, ImageDescriptorFlags::empty());
        let data = SerializableImageData::Raw(GenericSharedMemory::from_bytes(&[0; 4]));
        ImageUpdate::AddImage(key, descriptor, data, false)
    };
    let (first, second) = (image(1), image(2));

    api.update_images(painter, [add(first)].into());
    assert!(matches!(next(LONG), Some(PaintMessage::UpdateImages(..))));
    is_held.recv_timeout(LONG).expect("the gate's thread");
    // These pass the rule and wait for the gate's thread.
    api.update_images(
        painter,
        [add(second), ImageUpdate::DeleteImage(first)]
            .into_iter()
            .collect(),
    );
    api.remove_unused_font_resources(painter, vec![FontKey(IdNamespace(3), 5)], Vec::new());
    thread::sleep(SHORT);
    break_the_rules(&record);
    release.send(()).expect("releasing");

    let Some(PaintMessage::UpdateImages(_, updates)) = next(LONG) else {
        panic!("the deletion of the image");
    };
    assert!(matches!(
        updates.as_slice(),
        [ImageUpdate::DeleteImage(key)] if *key == first
    ));
    is_held.recv_timeout(LONG).expect("the gate's thread");
    release.send(()).expect("releasing");
    assert!(matches!(next(LONG), Some(PaintMessage::RemoveFonts(..))));
}

fn request_namespace(
    gate: &GenericSender<PipelineNamespaceRequest>,
) -> GenericReceiver<PipelineNamespaceId> {
    let (reply, answer) = channel().expect("a channel");
    gate.send(PipelineNamespaceRequest(reply)).expect("sending");
    answer
}

#[test]
fn the_namespace_gate_drops_what_a_rule_breaker_sends() {
    let (record, ..) = process();
    let (constellation, port) = unbounded();
    let gate = admit_namespace_requests(&record, constellation);
    break_the_rules(&record);
    let _answer = request_namespace(&gate);
    assert!(port.recv_timeout(SHORT).is_err());
}

#[test]
fn the_namespace_gate_drops_what_it_holds_for_the_rate() {
    let (record, ..) = process();
    let (constellation, port) = channel::<PipelineNamespaceRequest>().expect("a channel");
    let rate = NamespaceRate {
        most: 1,
        window: Duration::from_secs(2),
    };
    let gate = namespace_gate_at(rate, 4, &record, constellation);
    let _first = request_namespace(&gate);
    assert!(port.try_recv_timeout(LONG).is_ok());
    let _held = request_namespace(&gate);
    thread::sleep(SHORT);
    break_the_rules(&record);
    assert!(port.try_recv_timeout(Duration::from_secs(4)).is_err());
}

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {}
}

#[test]
fn the_embedder_drops_what_a_rule_breaker_sends() {
    process();
    let (resources, _network) = channel::<CoreResourceMsg>().expect("a channel");
    let (storage, _storage) = channel().expect("a channel");
    let (embedder, port) = unbounded();
    let admitted = admit(
        "rule breaker".to_owned(),
        false,
        &ResourceThreads::new(resources),
        &StorageThreads::new(
            storage,
            channel().expect("a channel").0,
            channel().expect("a channel").0,
            channel().expect("a channel").0,
        ),
        embedder,
        Box::new(NoWaker),
    );
    let log = || EmbedderMsg::ShowConsoleApiMessage(None, ConsoleLogLevel::Log, "said".to_owned());
    admitted
        .script_to_embedder_sender
        .send(log())
        .expect("sending");
    assert!(port.recv_timeout(LONG).is_ok());

    break_the_rules(&admitted.record);
    admitted
        .script_to_embedder_sender
        .send(log())
        .expect("sending");
    assert!(port.recv_timeout(SHORT).is_err());
}

/// The routes that apply no rules: the developer tools', and a service worker manager's to the
/// namespaces and to painting.
#[test]
fn a_route_without_rules_drops_what_a_rule_breaker_sends() {
    let (record, page, webview) = process();
    let (target, port) = channel::<u32>().expect("a channel");
    let relay = admit_relay(&record, target);
    let (said, heard) = unbounded();
    let callback = admit_callback(&record, move |message: Result<u32, _>| {
        let _ = said.send(message.ok());
    })
    .expect("a callback");
    let (painting, painted) = unbounded();
    let api = admit_paint_relay(&record, painting, Box::new(NoWaker)).expect("a channel");

    relay.send(1).expect("sending");
    assert_eq!(port.try_recv_timeout(LONG).ok(), Some(1));
    callback.send(1).expect("sending");
    assert_eq!(heard.recv_timeout(LONG), Ok(Some(1)));
    api.update_epoch(webview, page, Epoch(1));
    assert!(painted.recv_timeout(LONG).is_ok());

    break_the_rules(&record);
    relay.send(2).expect("sending");
    callback.send(2).expect("sending");
    api.update_epoch(webview, page, Epoch(2));
    assert!(port.try_recv_timeout(SHORT).is_err());
    assert!(heard.recv_timeout(SHORT).is_err());
    assert!(painted.recv_timeout(SHORT).is_err());
}

/// A constellation that knows every page and holds nothing against any.
struct Knows;

impl Pages for Knows {
    fn pipeline_in_process_or_above(&self, _: PipelineId, _: PipelineId) -> Option<bool> {
        Some(true)
    }
    fn browsing_context_in_group(&self, _: PipelineId, _: BrowsingContextId) -> Option<bool> {
        Some(true)
    }
    fn iframe_in_process_of(&self, _: PipelineId, _: BrowsingContextId) -> Option<bool> {
        Some(true)
    }
    fn is_top_level_page(&self, _: PipelineId) -> Option<bool> {
        Some(true)
    }
    fn knows_page(&self, _: PipelineId) -> bool {
        true
    }
    fn is_being_closed(&self, _: PipelineId) -> bool {
        false
    }
    fn was_asked_to_evaluate(&self, _: PipelineId, _: JavaScriptEvaluationId) -> Option<bool> {
        None
    }
}

/// A message that passed the gate before the decision and reaches the constellation after it.
#[test]
fn the_constellation_drops_what_a_rule_breaker_had_sent() {
    let (record, page, webview) = process();
    let message = || (webview, page, M::ActivateDocument);
    assert!(constellation::rule_named(&record, &Knows, message()).is_some());
    break_the_rules(&record);
    assert!(constellation::rule_named(&record, &Knows, message()).is_none());
}
