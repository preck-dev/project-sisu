// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Messages that are read after the constellation has collected the process (issue #780): a
//! process that ends honestly may have messages on their way. A message with a reply sender can no
//! longer be answered into; one that the process had the right to send is dropped and not counted,
//! and any other is refused and counted as before. Neither is passed on, except an honest
//! `keepalive` request (issue #1061).
//!
//! Each test sends through the real gate: first what is honest, then what is not, and waits for
//! the refusal of the last (a gate reads in order).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Once};
use std::thread;
use std::time::{Duration, Instant};

use embedder_traits::EventLoopWaker;
use euclid::default::Size2D;
use fonts_traits::{SystemFontServiceMessage, SystemFontServiceProxySender};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    BodyChunkRequest, BodySource, RedirectMode, Referrer, RequestBody, RequestBuilder, RequestId,
    RequestMode,
};
use net_traits::response::ResponseInit;
use net_traits::{CoreResourceMsg, FetchChannels, FetchResponseMsg, ResourceThreads};
use pixels::SharedSnapshot;
use preck_broker::constellation::Message;
use preck_broker::{
    AnswerBounds, MOST_REFUSALS_IN_WINDOW, MOST_REPORTERS, ProcessRecord, admit_font_service,
    admit_memory_profiler, admit_namespace_requests, admit_resource_threads,
    admit_script_to_constellation, admit_storage_threads, admit_webgl,
    admit_worker_script_to_constellation, constellation, profilers, webxr,
};
use profile_traits::mem::{self, Reporter};
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSend, GenericSender, ReceiveError, TryReceiveError,
    channel,
};
use servo_base::id::{
    PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, PipelineNamespaceRequest,
    WebViewId,
};
use servo_canvas_traits::canvas::{CanvasCommand, CanvasId, CanvasMsg};
use servo_canvas_traits::webgl::{
    GLContextAttributes, WebGLChan, WebGLMsg, WebGLPipeline, WebGLVersion,
};
use servo_config::opts::{self, Opts};
use servo_constellation_traits::ScriptToConstellationMessage as M;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage_traits::StorageThreads;
use storage_traits::cache_storage::CacheStorageThreadMessage;
use storage_traits::client_storage::{
    ClientStorageThreadMessage, StorageIdentifier, StorageKey, StorageType,
};
use storage_traits::webstorage_thread::{WebStorageThreadMsg, WebStorageType};
use webrender_api::IdNamespace;
use webxr_api::{Registry, RegistryMsg, SessionInit, SessionMode};

fn own() -> ServoUrl {
    ServoUrl::parse("http://www.own.example/page.html").expect("an address")
}

fn other() -> ServoUrl {
    ServoUrl::parse("http://www.other.example/page.html").expect("an address")
}

fn page(index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: servo_base::id::Index::new(index).expect("an index"),
    }
}

/// The record of a process that holds one page, and the page's web view.
fn process() -> (Arc<ProcessRecord>, WebViewId) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // The limit on descriptors that the engine runs under: tests of this program make many
        // channels at once, and they run in parallel (issue #1611).
        descriptor_limit::raise();
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Default::default()
        });
    });
    // A thread may install a namespace only once, and a test makes several processes.
    thread_local! {
        static NAMESPACE: () = PipelineNamespace::install(PipelineNamespaceId(9));
    }
    NAMESPACE.with(|_| {});
    let record = ProcessRecord::quiet("late");
    let webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    record.hold_pipeline(page(1), webview, &own());
    record.hold_url(&own());
    (record, webview)
}

/// The sender of the message was dropped with it, so nobody will answer.
fn dropped<T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static>(
    answer: &GenericReceiver<T>,
) -> bool {
    matches!(
        answer.try_recv_timeout(Duration::from_secs(10)),
        Err(TryReceiveError::ReceiveError(ReceiveError::Disconnected))
    )
}

/// Close `record`, and take from `port` what the close itself tells the network: that the page of
/// the unknown numbers is gone (issue #1325).
fn close(record: &ProcessRecord, port: &GenericReceiver<CoreResourceMsg>) {
    record.close();
    assert!(matches!(
        port.try_recv_timeout(Duration::from_secs(10)),
        Ok(CoreResourceMsg::ForgetPreloadsOfPage(_))
    ));
}

/// Wait for the one refusal, of the dishonest message, and see that nothing reached `port`.
fn only_the_last_was_counted<T>(record: &ProcessRecord, port: &GenericReceiver<T>)
where
    T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static,
{
    wait_for_refusals(record, 1);
    // A late message that was counted is counted before the dishonest one after it, and the gate
    // may still be at the second: give it the time to get there before the count is looked at.
    assert!(
        port.try_recv_timeout(Duration::from_millis(300)).is_err(),
        "nothing is passed on"
    );
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());
}

#[test]
fn a_late_fetch_is_dropped_and_not_counted() {
    let (record, webview) = process();
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    let threads = admit_resource_threads(&record, &ResourceThreads::new(to_network));
    close(&record, &port);

    let fetch = |address: ServoUrl| {
        let (callback, answers) =
            GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
        let builder = RequestBuilder::new(
            Some(webview),
            UrlWithBlobClaim::for_url(address.clone()).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(address.origin());
        threads
            .core_thread
            .send(CoreResourceMsg::Fetch(
                builder,
                FetchChannels::ResponseMsg(callback),
            ))
            .expect("the gate takes it");
        answers
    };
    let honest = fetch(own());
    assert!(dropped(&honest));
    // An origin whose site the process does not hold.
    let _refused = fetch(other());
    only_the_last_was_counted(&record, &port);
}

#[test]
fn a_late_font_request_is_dropped_and_not_counted() {
    let (record, webview) = process();
    let (service, port) = channel::<SystemFontServiceMessage>().expect("a channel");
    let gated = admit_font_service(&record, &SystemFontServiceProxySender(service));
    record.close();

    let ask = |painter: PainterId| {
        let (reply, answer) = channel().expect("a channel");
        gated
            .0
            .send(SystemFontServiceMessage::GetFontKey(painter, reply))
            .expect("the gate takes it");
        answer
    };
    let honest = ask(PainterId::from(webview));
    assert!(dropped(&honest));
    let _refused = ask(PainterId::from(IdNamespace(8)));
    only_the_last_was_counted(&record, &port);
}

#[test]
fn a_late_question_to_the_constellation_is_dropped_and_not_counted() {
    let (record, webview) = process();
    let (constellation, port) = channel::<Message>().expect("a channel");
    let gate = admit_script_to_constellation(&record, constellation);
    record.close();

    let ask = |named: PipelineId| {
        let (reply, answer) = channel().expect("a channel");
        gate.send((webview, page(1), M::GetDocumentOrigin(named, reply)))
            .expect("the gate takes it");
        answer
    };
    let honest = ask(page(1));
    assert!(dropped(&honest));
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
    // A message that speaks for a page that is not the process's.
    let (reply, _answer) = channel().expect("a channel");
    gate.send((webview, page(2), M::GetDocumentOrigin(page(1), reply)))
        .expect("the gate takes it");
    only_the_last_was_counted(&record, &port);
}

/// A worker's manager is judged by the worker's rule: a page's message is not its to send, late
/// or not.
#[test]
fn a_late_message_of_a_worker_manager_is_judged_by_the_rule_of_a_worker() {
    let (record, webview) = process();
    let (constellation, port) = channel::<Message>().expect("a channel");
    let gate = admit_worker_script_to_constellation(&record, constellation);
    record.close();

    let (reply, honest) = channel().expect("a channel");
    gate.send((
        webview,
        page(1),
        M::CreateCanvasPaintThread(Size2D::new(300, 150), reply),
    ))
    .expect("the gate takes it");
    assert!(dropped(&honest));
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
    let (reply, _answer) = channel().expect("a channel");
    gate.send((webview, page(1), M::GetDocumentOrigin(page(1), reply)))
        .expect("the gate takes it");
    only_the_last_was_counted(&record, &port);
    // A message that a worker may send, for a page that is not the process's.
    let (reply, _answer) = channel().expect("a channel");
    gate.send((
        webview,
        page(2),
        M::CreateCanvasPaintThread(Size2D::new(300, 150), reply),
    ))
    .expect("the gate takes it");
    wait_for_refusals(&record, 2);
    assert!(port.try_recv_timeout(Duration::from_millis(300)).is_err());
}

/// A frame asks for its parent, which is in another process: whether the parent is above it is the
/// constellation's to say (check 17), and the late message does not get there.
#[test]
fn a_late_question_for_a_parent_in_another_process_is_not_counted() {
    let (record, webview) = process();
    let (constellation, port) = channel::<Message>().expect("a channel");
    let gate = admit_script_to_constellation(&record, constellation);
    record.close();

    let ask = |webview: WebViewId| {
        let (reply, answer) = channel().expect("a channel");
        gate.send((webview, page(1), M::GetBrowsingContextInfo(page(7), reply)))
            .expect("the gate takes it");
        answer
    };
    let honest = ask(webview);
    assert!(dropped(&honest));
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
    // A web view of which the process holds no page.
    let _refused = ask(WebViewId::new(PainterId::from(IdNamespace(8))));
    only_the_last_was_counted(&record, &port);
}

#[test]
fn a_late_storage_message_is_dropped_and_not_counted() {
    let (record, webview) = process();
    let (web, web_port) = channel::<WebStorageThreadMsg>().expect("a channel");
    let (cache, cache_port) = channel::<CacheStorageThreadMessage>().expect("a channel");
    let threads = admit_storage_threads(
        &record,
        &StorageThreads::new(
            channel().expect("a channel").0,
            channel().expect("a channel").0,
            web,
            cache,
        ),
    );
    let client_gate: GenericSender<ClientStorageThreadMessage> = GenericSend::sender(&threads);
    let web_gate: GenericSender<WebStorageThreadMsg> = GenericSend::sender(&threads);
    let cache_gate: GenericSender<CacheStorageThreadMessage> = GenericSend::sender(&threads);
    record.close();

    let (sender, bottle) = channel().expect("a channel");
    client_gate
        .send(ClientStorageThreadMessage::ObtainBottleMap {
            storage_type: StorageType::Local,
            webview: None,
            storage_key: StorageKey::new(own().origin()).expect("a storage key"),
            storage_identifier: StorageIdentifier::LocalStorage,
            sender,
        })
        .expect("the gate takes it");
    assert!(dropped(&bottle));
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());

    let length = |address: ServoUrl| {
        let (reply, answer) = channel().expect("a channel");
        web_gate
            .send(WebStorageThreadMsg::Length(
                reply,
                WebStorageType::Local,
                webview,
                address.origin(),
            ))
            .expect("the gate takes it");
        answer
    };
    assert!(dropped(&length(own())));
    let _refused = length(other());
    only_the_last_was_counted(&record, &web_port);

    let names = |address: ServoUrl| {
        let (callback, answer) = GenericCallback::new_blocking().expect("a callback");
        cache_gate
            .send(CacheStorageThreadMessage::CacheNames {
                storage_key: StorageKey::new(address.origin()).expect("a storage key"),
                callback,
            })
            .expect("the gate takes it");
        answer
    };
    assert!(dropped(&names(own())));
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());
    let _refused = names(other());
    let began = Instant::now();
    while record.refused() == 1 {
        assert!(began.elapsed() < Duration::from_secs(10), "the gate reads");
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        cache_port
            .try_recv_timeout(Duration::from_millis(300))
            .is_err()
    );
}

/// The client storage gate refuses what the process may not send, late too.
#[test]
fn a_late_client_storage_message_for_another_origin_is_counted() {
    let (record, _) = process();
    let (client, port) = channel::<ClientStorageThreadMessage>().expect("a channel");
    let threads = admit_storage_threads(
        &record,
        &StorageThreads::new(
            client,
            channel().expect("a channel").0,
            channel().expect("a channel").0,
            channel().expect("a channel").0,
        ),
    );
    let gate: GenericSender<ClientStorageThreadMessage> = GenericSend::sender(&threads);
    record.close();

    let (sender, _bottle) = channel().expect("a channel");
    gate.send(ClientStorageThreadMessage::ObtainBottleMap {
        storage_type: StorageType::Local,
        webview: None,
        storage_key: StorageKey::new(other().origin()).expect("a storage key"),
        storage_identifier: StorageIdentifier::LocalStorage,
        sender,
    })
    .expect("the gate takes it");
    only_the_last_was_counted(&record, &port);
}

#[test]
fn a_late_webgl_question_is_dropped_and_not_counted() {
    let (record, webview) = process();
    let (gl, port) = channel::<WebGLMsg>().expect("a channel");
    let gate = admit_webgl(&record, &WebGLPipeline(WebGLChan(gl))).0.0;
    record.close();

    let ask = |webview: WebViewId| {
        let (reply, answer) = channel().expect("a channel");
        gate.send(WebGLMsg::CreateContext(
            webview,
            WebGLVersion::WebGL1,
            Size2D::new(1, 1),
            GLContextAttributes {
                alpha: true,
                depth: true,
                stencil: false,
                antialias: false,
                premultiplied_alpha: true,
                preserve_drawing_buffer: false,
            },
            reply,
        ))
        .expect("the gate takes it");
        answer
    };
    let honest = ask(webview);
    assert!(dropped(&honest));
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
    // A context for a window of which the process holds no page.
    let _refused = ask(WebViewId::new(PainterId::from(IdNamespace(8))));
    only_the_last_was_counted(&record, &port);
}

/// A request of the process's own page, for the page's own web view (check 42).
fn fetch_builder(webview: WebViewId, mode: RequestMode) -> RequestBuilder {
    RequestBuilder::new(
        Some(webview),
        UrlWithBlobClaim::for_url(own()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(own().origin())
    .mode(mode)
    .pipeline_id(Some(page(1)))
}

fn send_fetch(gate: &GenericSender<CoreResourceMsg>, builder: RequestBuilder) -> RequestId {
    let id = builder.id;
    let (callback, _answers) =
        GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
    gate.send(CoreResourceMsg::Fetch(
        builder,
        FetchChannels::ResponseMsg(callback),
    ))
    .expect("the gate takes it");
    id
}

/// A `keepalive` request outlives its page and its process (issue #1061): read late, an honest
/// one goes to the network, up to a bound.
#[test]
fn a_late_keepalive_fetch_is_passed_on() {
    let (record, webview) = process();
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = admit_resource_threads(&record, &ResourceThreads::new(to_network)).core_thread;
    close(&record, &port);

    let keepalive = |address: ServoUrl| {
        let mut builder = fetch_builder(webview, RequestMode::NoCors).origin(address.origin());
        builder.keep_alive = true;
        send_fetch(&gate, builder)
    };
    // An origin whose site the process does not hold.
    keepalive(other());
    let sent: Vec<_> = (0..65).map(|_| keepalive(own())).collect();
    let mut passed = Vec::new();
    while let Ok(message) = port.try_recv_timeout(Duration::from_secs(2)) {
        match message {
            CoreResourceMsg::Fetch(builder, _) => passed.push(builder.id),
            _ => panic!("only fetches are passed on"),
        }
    }
    assert_eq!(passed, sent[..64]);
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());
}

/// A late `keepalive` request is held to the bound (issue #1061): with a kept body, with one
/// whose stream is gone, and with none. A prefetch is never passed on after the close, and takes
/// none of the places.
#[test]
fn a_late_request_with_a_body_is_held_to_the_bound() {
    for (body, stream) in [(true, true), (true, false), (false, false)] {
        let (record, webview) = process();
        let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
        let gate = admit_resource_threads(&record, &ResourceThreads::new(to_network)).core_thread;
        close(&record, &port);

        let send = |keep_alive: bool, kept: bool, prefetch: bool| {
            let mut builder = fetch_builder(webview, RequestMode::NoCors);
            builder.keep_alive = keep_alive;
            if body {
                let (sender, _unread) =
                    ipc_channel::ipc::channel::<BodyChunkRequest>().expect("a channel");
                let body = RequestBody::new(sender, BodySource::Object, Some(1));
                if kept {
                    body.keep(b"x");
                }
                if !stream {
                    body.clone_stream().lock().take();
                }
                builder.body = Some(body);
            }
            if !prefetch {
                return send_fetch(&gate, builder);
            }
            let id = builder.id;
            gate.send(CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch))
                .expect("the gate takes it");
            id
        };
        send(true, true, true);
        send(false, true, false);
        if body {
            // Nobody is left to read this body from.
            send(true, false, false);
        }
        let sent: Vec<_> = (0..65).map(|_| send(true, true, false)).collect();
        let mut passed = Vec::new();
        while let Ok(message) = port.try_recv_timeout(Duration::from_secs(2)) {
            match message {
                CoreResourceMsg::Fetch(builder, _) => passed.push(builder.id),
                _ => panic!("only fetches are passed on"),
            }
        }
        assert_eq!(passed, sent[..64], "a body {body}, a stream {stream}");
        assert_eq!(record.refused(), 0, "{:?}", record.refusals());
    }
}

/// What is passed on after the close is on no list of the close, so it is cancelled 30 s later,
/// and is paid for until then (#532). So is a `keepalive` request whose record closes between the
/// rules and the send. It takes 30 s, so it has a longer time in `.config/nextest.toml`.
#[test]
fn late_keepalive_fetches_are_cancelled_after_30_seconds() {
    let (record, webview) = process();
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = admit_resource_threads(&record, &ResourceThreads::new(to_network)).core_thread;
    close(&record, &port);
    let keepalive = |webview| {
        let mut builder = fetch_builder(webview, RequestMode::NoCors);
        builder.keep_alive = true;
        builder
    };
    let sent: Vec<_> = (0..64)
        .map(|_| send_fetch(&gate, keepalive(webview)))
        .collect();
    let next = |port: &GenericReceiver<CoreResourceMsg>, seconds| {
        port.try_recv_timeout(Duration::from_secs(seconds))
            .unwrap_or_else(|_| panic!("nothing more arrived"))
    };
    let began = Instant::now();
    // Kept, as the network keeps them: with each goes what was taken from the budget for it.
    let held: Vec<_> = (0..64).map(|_| next(&port, 10)).collect();
    assert!(
        record.answers().descriptors() >= 64 * 6,
        "{}",
        record.answers().descriptors()
    );

    let (closing, webview) = process();
    let (to_network, closing_port) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = preck_broker::resource::gate(&closing, to_network, |record, message| {
        let passed = preck_broker::resource::rule(record, message);
        record.close();
        passed
    });
    let id = send_fetch(&gate, keepalive(webview));
    assert!(matches!(
        next(&closing_port, 10),
        CoreResourceMsg::Fetch(..)
    ));

    assert!(
        port.try_recv_timeout(Duration::from_secs(20)).is_err(),
        "it has its time"
    );
    assert!(closing_port.try_recv().is_err(), "it has its time too");
    let CoreResourceMsg::Cancel(cancelled) = next(&port, 30) else {
        panic!("only a cancellation follows");
    };
    assert!(began.elapsed() >= Duration::from_secs(25));
    assert_eq!(cancelled, sent);
    assert!(matches!(next(&closing_port, 30), CoreResourceMsg::Cancel(ids) if ids == [id]));
    assert!(port.try_recv_timeout(Duration::from_millis(500)).is_err());
    drop(held);
}

/// What was ended for breaking the rules (check 50) gets nothing more passed on.
#[test]
fn a_late_keepalive_fetch_of_a_process_that_broke_the_rules_is_dropped() {
    let (record, webview) = process();
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = admit_resource_threads(&record, &ResourceThreads::new(to_network)).core_thread;
    for _ in 0..MOST_REFUSALS_IN_WINDOW {
        record.refuse("CoreResourceMsg", "Fetch", "on purpose".to_owned());
    }
    close(&record, &port);

    let mut builder = fetch_builder(webview, RequestMode::NoCors).origin(own().origin());
    builder.keep_alive = true;
    send_fetch(&gate, builder);
    assert!(port.try_recv_timeout(Duration::from_secs(2)).is_err());
}

fn send_redirect(gate: &GenericSender<CoreResourceMsg>, webview: WebViewId) -> RequestId {
    let builder = fetch_builder(webview, RequestMode::Navigate)
        .pipeline_id(Some(page(1)))
        .redirect_mode(RedirectMode::Manual);
    let id = builder.id;
    let (callback, _answers) =
        GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
    gate.send(CoreResourceMsg::FetchRedirect(
        builder,
        ResponseInit {
            url: own(),
            headers: http::HeaderMap::from_iter([(
                http::header::LOCATION,
                http::HeaderValue::from_str(other().as_str()).expect("a header"),
            )]),
            status_code: 302,
            referrer: None,
            location_url: Some(Ok(other())),
        },
        callback,
    ))
    .expect("the gate takes it");
    id
}

/// The cancellations that reached the network.
fn cancelled(port: &GenericReceiver<CoreResourceMsg>) -> Vec<RequestId> {
    let mut all = Vec::new();
    while let Ok(message) = port.try_recv_timeout(Duration::from_millis(500)) {
        match message {
            CoreResourceMsg::Cancel(ids) => all.extend(ids),
            // The close's own word about the page of the unknown numbers.
            CoreResourceMsg::ForgetPreloadsOfPage(_) => {},
            _ => panic!("only cancellations are passed on"),
        }
    }
    all
}

/// A document that ends cancels its loads: the fetch and its cancellation are both read late.
#[test]
fn the_cancel_of_a_late_fetch_is_not_counted() {
    let (record, webview) = process();
    record.hold_answer(page(1), &own(), Some(&other()));
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = admit_resource_threads(&record, &ResourceThreads::new(to_network)).core_thread;
    record.close();

    let fetched = send_fetch(&gate, fetch_builder(webview, RequestMode::NoCors));
    let redirected = send_redirect(&gate, webview);
    for id in [fetched, redirected] {
        gate.send(CoreResourceMsg::Cancel(vec![id]))
            .expect("the gate takes it");
    }
    assert_eq!(cancelled(&port), [fetched, redirected]);
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
}

/// A fetch that the process had no right to is not noted, late or not.
#[test]
fn the_cancel_of_a_late_fetch_that_was_refused_is_counted() {
    let (record, webview) = process();
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = admit_resource_threads(&record, &ResourceThreads::new(to_network)).core_thread;
    record.close();

    let mut builder = fetch_builder(webview, RequestMode::NoCors);
    builder.origin = net_traits::request::Origin::Origin(other().origin());
    let id = send_fetch(&gate, builder);
    gate.send(CoreResourceMsg::Cancel(vec![id]))
        .expect("the gate takes it");
    wait_for_refusals(&record, 2);
    assert!(cancelled(&port).is_empty());
}

#[test]
fn the_cancel_of_a_fetch_that_went_through_is_passed_on_after_the_close() {
    let (record, webview) = process();
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = admit_resource_threads(&record, &ResourceThreads::new(to_network)).core_thread;
    let id = send_fetch(&gate, fetch_builder(webview, RequestMode::NoCors));
    let _held = port
        .try_recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("passed on"));
    // The gate cancels a request once more if the record is closed by the time it has sent it
    // on. A message behind the fetch shows that the gate is past that look (issue #1611).
    gate.send(CoreResourceMsg::Cancel(Vec::new()))
        .expect("the gate takes it");
    assert!(matches!(
        port.try_recv_timeout(Duration::from_secs(10)),
        Ok(CoreResourceMsg::Cancel(ids)) if ids.is_empty()
    ));
    record.close();
    gate.send(CoreResourceMsg::Cancel(vec![id]))
        .expect("the gate takes it");
    // The first is the close's own, the second the process's.
    assert_eq!(cancelled(&port), [id, id]);
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
}

/// A fetch that was read while the record was open, and dropped because the record was closed
/// before the rule looked: the `Cancel` that follows is not counted.
#[test]
fn a_fetch_read_before_the_close_and_its_cancel_are_not_counted() {
    let (record, webview) = process();
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = preck_broker::resource::gate(&record, to_network, |record, message| {
        if matches!(message, CoreResourceMsg::Fetch(..)) {
            record.close();
        }
        preck_broker::resource::rule(record, message)
    });
    let id = send_fetch(&gate, fetch_builder(webview, RequestMode::NoCors));
    gate.send(CoreResourceMsg::Cancel(vec![id]))
        .expect("the gate takes it");
    assert_eq!(cancelled(&port), [id]);
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
}

/// A `keepalive` prefetch that was read while the record was open: the rules do not pass it on
/// for a record that is closed by then either.
#[test]
fn a_prefetch_read_before_the_close_is_not_passed_on() {
    let (record, webview) = process();
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = preck_broker::resource::gate(&record, to_network, |record, message| {
        record.close();
        preck_broker::resource::rule(record, message)
    });
    let mut builder = fetch_builder(webview, RequestMode::NoCors);
    builder.keep_alive = true;
    gate.send(CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch))
        .expect("the gate takes it");
    assert!(port.try_recv_timeout(Duration::from_secs(2)).is_err());
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
}

/// Every process may ask for a namespace, so a request that is read after the collection is
/// dropped.
#[test]
fn a_late_namespace_request_is_not_counted() {
    let (record, _) = process();
    let (constellation, port) = crossbeam_channel::unbounded();
    let gate = admit_namespace_requests(&record, constellation);
    // The gate waits in `recv` by now.
    thread::sleep(Duration::from_millis(300));
    record.close();
    let (reply, answer) = channel().expect("a channel");
    gate.send(PipelineNamespaceRequest(reply))
        .expect("the gate takes it");
    assert!(dropped(&answer));
    // The gate drops the request before it would count it: wait before the count is looked at.
    assert!(port.recv_timeout(Duration::from_millis(300)).is_err());
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
}

/// A message that is turned away while the process is there is counted, as before: the check of
/// the late messages is for a closed record only.
#[test]
fn a_message_over_the_bound_of_a_process_that_is_there_is_counted() {
    let (_, webview) = process();
    let record = ProcessRecord::quiet_with_answer_bounds(
        "there",
        AnswerBounds {
            channels: 1,
            per_channel: 1,
            ..AnswerBounds::default()
        },
    );
    record.hold_pipeline(page(1), webview, &own());
    record.hold_url(&own());
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    let threads = admit_resource_threads(&record, &ResourceThreads::new(to_network));
    let mut answers = Vec::new();
    for _ in 0..2 {
        let (callback, answer) =
            GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
        let builder = RequestBuilder::new(
            Some(webview),
            UrlWithBlobClaim::for_url(own()).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(own().origin());
        threads
            .core_thread
            .send(CoreResourceMsg::Fetch(
                builder,
                FetchChannels::ResponseMsg(callback),
            ))
            .expect("the gate takes it");
        answers.push(answer);
    }
    // The first is passed on and holds the one place; it is kept until the end.
    let _held = port
        .try_recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("the first is passed on"));
    let began = Instant::now();
    while record.refused() == 0 {
        assert!(began.elapsed() < Duration::from_secs(10), "counted");
        thread::sleep(Duration::from_millis(5));
    }
}

fn unique(prefix: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    format!("{prefix}{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn register(name: &str) -> mem::ProfilerMsg {
    mem::ProfilerMsg::RegisterReporter(
        name.to_owned(),
        Reporter(GenericCallback::new(|_| {}).expect("a callback")),
    )
}

fn unregister(name: &str) -> mem::ProfilerMsg {
    mem::ProfilerMsg::UnregisterReporter(name.to_owned())
}

/// Check 50: a page that starts too many workers. The reporter that is one too many is refused,
/// and so is its `UnregisterReporter`; neither ends the process.
#[test]
fn check_50_a_page_with_too_many_reporters_does_not_end_its_process() {
    let (record, _) = process();
    let prefix = unique("dedicated-worker-reporter-most");
    for index in 0..MOST_REPORTERS {
        assert!(profilers::memory_rule(&record, register(&format!("{prefix}-{index}"))).is_some());
    }
    let more = format!("{prefix}-more");
    never_ends::never_ends(&record, || {
        assert!(profilers::memory_rule(&record, register(&more)).is_none());
    });
    never_ends::never_ends(&record, || {
        assert!(profilers::memory_rule(&record, unregister(&more)).is_none());
    });
}

#[path = "support/never_ends.rs"]
mod never_ends;

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;

fn wait_for_refusals(record: &ProcessRecord, count: usize) {
    let began = Instant::now();
    while record.refused() < count {
        assert!(began.elapsed() < Duration::from_secs(10), "the gate reads");
        thread::sleep(Duration::from_millis(5));
    }
}

/// The first order of issue #780: the `RegisterReporter` is still unread when the constellation
/// collects the process, and the `UnregisterReporter` follows it. Both are honest: neither is
/// counted and neither reaches the profiler.
#[test]
fn a_registration_read_after_the_collection_is_dropped_and_not_counted() {
    let (record, _) = process();
    record.set_process_id(4_242);
    let name = unique("dedicated-worker-reporter-unread");
    let (profiler, port) = channel::<mem::ProfilerMsg>().expect("a channel");
    let profiler = mem::ProfilerChan(profiler);
    let gated = admit_memory_profiler(&record, &profiler);
    profilers::unregister_reporters(&record, &profiler);

    for name in [name.as_str(), "system-content-4242"] {
        gated.send(register(name));
        gated.send(unregister(name));
    }
    // The process never had the right to these: refused and counted, as before.
    gated.send(register("system-main"));
    gated.send(unregister("system-main"));
    let (callback, _report) = GenericCallback::new_blocking().expect("a callback");
    gated.send(mem::ProfilerMsg::Report(callback));
    wait_for_refusals(&record, 3);
    assert_eq!(record.refused(), 3, "{:?}", record.refusals());
    assert!(
        port.try_recv_timeout(Duration::from_millis(300)).is_err(),
        "nothing reaches the profiler"
    );
}

/// What is remembered of late registrations is bounded, one name is excused once, and a name
/// that another process holds is not excused.
#[test]
fn late_registrations_are_bounded() {
    let (record, _) = process();
    let other_process = ProcessRecord::quiet("other");
    let held = unique("dedicated-worker-reporter-held-elsewhere");
    assert!(profilers::memory_rule(&other_process, register(&held)).is_some());
    let (profiler, _port) = channel::<mem::ProfilerMsg>().expect("a channel");
    let profiler = mem::ProfilerChan(profiler);
    let gated = admit_memory_profiler(&record, &profiler);
    profilers::unregister_reporters(&record, &profiler);

    gated.send(register(&held));
    wait_for_refusals(&record, 1);

    let prefix = unique("dedicated-worker-reporter-many");
    gated.send(register(&format!("{prefix}-0")));
    // The same name again.
    gated.send(register(&format!("{prefix}-0")));
    wait_for_refusals(&record, 2);
    for index in 1..MOST_REPORTERS {
        gated.send(register(&format!("{prefix}-{index}")));
    }
    // One more than a process may have.
    gated.send(register(&format!("{prefix}-more")));
    wait_for_refusals(&record, 3);
    assert_eq!(record.refused(), 3, "{:?}", record.refusals());
}

/// A process that is there is judged by the rule, not excused: the same registration twice.
#[test]
fn a_process_that_is_there_registers_a_name_once() {
    let (record, _) = process();
    let name = unique("dedicated-worker-reporter-there");
    assert!(profilers::memory_rule(&record, register(&name)).is_some());
    assert!(profilers::memory_rule(&record, register(&name)).is_none());
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());
}

#[test]
fn a_late_read_of_pixels_is_dropped_and_not_counted() {
    let (record, webview) = process();
    let (canvas_thread, port) = channel::<CanvasMsg>().expect("a channel");
    // A canvas, made as the engine makes one.
    let (reply, made) = channel().expect("a channel");
    let (_, _, passed) = constellation::rule(
        &record,
        (
            webview,
            page(1),
            M::CreateCanvasPaintThread(Size2D::new(300, 150), reply),
        ),
    )
    .expect("passed on");
    let M::CreateCanvasPaintThread(_, interposed) = passed else {
        panic!("the message is the same one");
    };
    interposed
        .send(Some((canvas_thread, CanvasId(1))))
        .expect("the constellation answers");
    let (gate, id) = made.recv().expect("an answer").expect("a canvas");
    record.close();

    let read = |named: CanvasId| {
        let (reply, answer) = channel::<SharedSnapshot>().expect("a channel");
        gate.send((named, vec![CanvasCommand::GetImageData(None, reply)]))
            .expect("the gate takes it");
        answer
    };
    let honest = read(id);
    assert!(dropped(&honest));
    let _refused = read(CanvasId(9_999));
    only_the_last_was_counted(&record, &port);
}

#[derive(Clone)]
struct Asleep;

impl EventLoopWaker for Asleep {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(Asleep)
    }

    fn wake(&self) {}
}

#[test]
fn a_late_webxr_request_is_dropped_and_not_counted() {
    let (record, _) = process();
    let (main_thread, port) = channel().expect("a channel");
    let registry = Registry::with_waker(main_thread, Box::new(Asleep)).expect("a registry");
    let mut mine = webxr::admit(&record, &registry);
    record.close();

    let (answered, answer) = std::sync::mpsc::channel();
    mine.supports_session(
        SessionMode::Inline,
        profile_traits::generic_callback::GenericCallback::new(move |_| {
            let _ = answered.send(());
        })
        .expect("a callback"),
    );
    thread::sleep(Duration::from_millis(500));
    assert!(answer.try_recv().is_err(), "nobody answers");
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
    assert!(port.try_recv_timeout(Duration::from_millis(300)).is_err());
}

/// A late request is only looked at: the gate remembers nothing of it, so that no count of the
/// gate fills with what never reached the registry.
#[test]
fn late_webxr_requests_leave_the_gate_as_it_was() {
    let (record, webview) = process();
    let (main_thread, port) = channel().expect("a channel");
    let registry = Registry::with_waker(main_thread, Box::new(Asleep)).expect("a registry");
    let (mine, shared) = webxr::admit_observed(&record, &registry, || webxr::Prefs {
        test_api: false,
        assume_user_intent: false,
    });
    record.close();
    let send = |message: RegistryMsg| mine.sender().send(message).expect("the gate takes it");
    let ignored =
        || profile_traits::generic_callback::GenericCallback::new(|_| {}).expect("a callback");

    for _ in 0..61 {
        send(RegistryMsg::SupportsSession(SessionMode::Inline, ignored()));
    }
    for _ in 0..5 {
        send(RegistryMsg::RequestSession(
            SessionMode::Inline,
            SessionInit {
                required_features: Vec::new(),
                optional_features: Vec::new(),
                first_person_observer_view: false,
                painter_id: PainterId::from(webview),
            },
            profile_traits::generic_callback::GenericCallback::new(|_| {}).expect("a callback"),
        ));
    }
    let changed = |named: PipelineId| {
        RegistryMsg::SetDeviceChangeCallback(
            named,
            GenericCallback::new(|_| {}).expect("a callback"),
        )
    };
    send(changed(page(1)));
    send(changed(page(1)));
    // A page that is not the process's.
    send(changed(page(2)));
    wait_for_refusals(&record, 1);
    assert!(port.try_recv_timeout(Duration::from_millis(300)).is_err());
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());
    assert!(shared.callbacks().is_empty(), "{:?}", shared.callbacks());
    assert_eq!(shared.sessions(), 0);
}
