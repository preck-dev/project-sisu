// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #1450: the channels of the first process that a content process writes into are in that
//! process's group of the router, so what one process leaves unfinished holds up no other.
//!
//! The test plays two content processes. One leaves more messages unfinished than a group may
//! have; the other's channels, made by the same functions, are still read.
//!
//! This is a program of its own: it asks for channels between processes, for the whole program,
//! and stops threads in the middle of a send. Linux only, as the fork's handling of an unfinished
//! message is what `docs/design/process-broker/645-unfinished-messages.md` describes there.

#![cfg(target_os = "linux")]

use std::os::unix::thread::JoinHandleExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use ipc_channel::ipc::{self, IpcSender};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    BodyChunkRequest, BodySource, RedirectMode, Referrer, RequestBody, RequestBuilder, RequestMode,
};
use net_traits::{CoreResourceMsg, FetchChannels};
use preck_broker::storage::cache_storage_rule;
use preck_broker::{ProcessRecord, admit_callback, admit_relay, resource};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericCallback, GenericReceiver, GenericSharedMemory};
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_config::opts::{self, Opts};
use servo_constellation_traits::{FormPost, LoadData};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage::CacheStorageThreadFactory;
use storage_traits::cache_storage::{
    CacheOperation, CacheOperationResponse, CacheStorageThreadHandle, CacheStorageThreadMessage,
    CacheStorageThreadResponse,
};
use storage_traits::client_storage::{
    ClientStorageThreadHandle, ClientStorageThreadMessage, StorageProxyMap,
};

const WAIT: Duration = Duration::from_secs(20);

/// How long a held router waits to be let go. It is longer than all the waits for answers while
/// it is held, so that a late answer fails at its own wait and not at the release.
const HELD: Duration = Duration::from_secs(60);

/// The most unfinished messages of one group (`ipc-channel`, `MOST_OF_A_GROUP`).
const MOST_OF_A_PROCESS: usize = 8;

fn several_processes() {
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Default::default()
        });
    });
}

/// The end of a channel as a process that was taken over holds it: it writes what it likes.
/// `sender` is a `GenericSender` or a `GenericCallback` of several processes, which travels as the
/// first variant of an enum that holds the IPC sender.
fn raw<T>(sender: T) -> IpcSender<Vec<u8>>
where
    T: Serialize + for<'de> Deserialize<'de>,
{
    #[derive(Deserialize, Serialize)]
    enum Raw {
        Ipc(IpcSender<Vec<u8>>),
    }
    let (send, receive) = ipc::channel::<T>().expect("a channel");
    send.send(sender).expect("sent");
    let Raw::Ipc(raw) = receive.to_opaque().to::<Raw>().recv().expect("a sender");
    raw
}

/// A route of the first process that the test waits on.
fn route() -> (GenericCallback<u32>, Receiver<u32>) {
    let (sender, received) = unbounded();
    let callback = GenericCallback::new(move |message| {
        let _ = sender.send(message.expect("a number"));
    })
    .expect("a callback");
    (callback, received)
}

extern "C" fn stay(_: libc::c_int) {
    loop {
        // SAFETY: `pause` may be called in a signal handler and takes nothing.
        unsafe { libc::pause() };
    }
}

/// Hold the router in a callback of its own until something is sent into what this returns.
fn hold_the_router() -> Sender<()> {
    let (held, is_held) = unbounded();
    let (release, released) = unbounded::<()>();
    let holder = GenericCallback::new(move |_: Result<u32, _>| {
        let _ = held.send(());
        let _ = released.recv_timeout(HELD);
    })
    .expect("a callback");
    holder.send(0).expect("sent");
    is_held.recv_timeout(WAIT).expect("the router is held");
    release
}

/// Wait until the router has passed on what was sent before.
fn after_the_router() {
    // Twice: what was ready when the first was sent is read before the second.
    let (other, received) = route();
    for number in [1, 2] {
        other.send(number).expect("sent");
        assert_eq!(received.recv_timeout(WAIT), Ok(number));
    }
}

/// Begin a large message in each of `senders`, and never finish one.
fn stall(senders: Vec<IpcSender<Vec<u8>>>) {
    // The router is held meanwhile, so that no send can finish.
    let release = hold_the_router();

    let threads: Vec<_> = senders
        .into_iter()
        .map(|sender| {
            let whole = Arc::new(AtomicBool::new(false));
            let sent = whole.clone();
            let thread = thread::spawn(move || {
                let _ = sender.send(vec![0; 4 * 1024 * 1024]);
                sent.store(true, Ordering::SeqCst);
            });
            (thread, whole)
        })
        .collect();
    // Each is now in its send, and the socket holds no more.
    thread::sleep(Duration::from_secs(1));
    for (thread, whole) in threads {
        assert!(!whole.load(Ordering::SeqCst), "a message was sent whole");
        // SAFETY: the handler only calls `pause`, and the thread is alive: it is not joined.
        unsafe {
            libc::signal(libc::SIGUSR1, stay as *const () as libc::sighandler_t);
            assert_eq!(libc::pthread_kill(thread.as_pthread_t(), libc::SIGUSR1), 0);
        }
    }
    release.send(()).expect("the router");
    after_the_router();
}

/// The cache thread of the first process, and what plays the thread of client storage for it.
struct Caches {
    thread: CacheStorageThreadHandle,
    client_storage: ClientStorageThreadHandle,
    databases: GenericReceiver<ClientStorageThreadMessage>,
}

impl Caches {
    fn new() -> Caches {
        let (sender, databases) =
            generic_channel::channel::<ClientStorageThreadMessage>().expect("a channel");
        let caches = Caches {
            thread: <CacheStorageThreadHandle as CacheStorageThreadFactory>::new(
                generic_channel::channel().expect("a channel"),
            ),
            client_storage: ClientStorageThreadHandle::new(sender),
            databases,
        };
        caches.wait_until_it_reads();
        caches
    }

    /// The cache thread puts its channel on the router itself, after it has started. A router
    /// that is held before that does not read what the thread is asked (issue #2273).
    fn wait_until_it_reads(&self) {
        let (callback, answers) = GenericCallback::new_blocking().expect("a callback");
        let origin = ServoUrl::parse("http://www.own.example/")
            .expect("an address")
            .origin();
        self.thread
            .send(CacheStorageThreadMessage::CacheNames { origin, callback })
            .expect("sent");
        assert!(
            matches!(
                answers.try_recv_timeout(WAIT),
                Ok(CacheStorageThreadResponse::CacheNames(_))
            ),
            "the cache thread does not read its channel"
        );
    }

    /// The cache thread waits for this when it makes a cache.
    fn make_the_database(&self) {
        let question = self.databases.try_recv_timeout(WAIT);
        let Ok(question) = question else {
            panic!("the question for a database is late or cannot be read");
        };
        match question {
            ClientStorageThreadMessage::CreateDatabase { sender, .. } => {
                sender.send(Ok((Default::default(), true))).expect("sent");
            },
            other => panic!("{other:?}"),
        }
    }

    /// Ask for the cache `c` for the process of `record`; with `then_has`, ask right after
    /// whether it is there, for the same callback, through the gate's rule. `OpenCache` goes
    /// straight to the cache thread: the gate gives no process a handle (F43).
    fn open(
        &self,
        record: &Arc<ProcessRecord>,
        then_has: bool,
    ) -> GenericReceiver<CacheStorageThreadResponse> {
        let page = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
        record.hold_url(&page);
        record.grant_bottle(41);
        let (callback, answers) = GenericCallback::new_blocking().expect("a callback");
        let proxy = StorageProxyMap {
            bottle_id: 41,
            handle: self.client_storage.clone(),
        };
        self.thread
            .send(CacheStorageThreadMessage::OpenCache {
                cache_name: "c".to_owned(),
                callback: callback.clone(),
                proxy: proxy.clone(),
                origin: page.origin(),
                writer: record.unreadable_report(),
            })
            .expect("sent");
        if then_has {
            let has = CacheStorageThreadMessage::HasCache {
                cache_name: "c".to_owned(),
                callback,
                proxy,
                origin: page.origin(),
            };
            let passed = cache_storage_rule(record, has)
                .unwrap_or_else(|| panic!("the rule passes it: {:?}", record.refusals()));
            self.thread.send(passed).expect("sent");
        }
        answers
    }
}

/// The handle in the answer to an `OpenCache`.
fn handle_in(
    answers: &GenericReceiver<CacheStorageThreadResponse>,
) -> GenericCallback<CacheOperation> {
    match answers.try_recv_timeout(WAIT) {
        Ok(CacheStorageThreadResponse::OpenCacheResult(Ok(handle))) => handle,
        _ => panic!("no handle: the answer to `open` is late or an error"),
    }
}

/// A navigation with a body that another process wrote names that process for what cannot be read,
/// also when it asks for its answer to be kept for the Cache API: the gate takes that mark off
/// every request, with the preference on too.
fn the_mark_for_the_cache_api_is_taken_off_a_navigation() {
    let page = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    for marked in [false, true] {
        let asking = ProcessRecord::quiet("asks");
        let writer = ProcessRecord::quiet("wrote the body");
        asking.hold_url(&page);
        asking.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &page);

        let (stream, _) = ipc::channel().expect("a channel");
        let mut body = RequestBody::new(stream, BodySource::Object, None);
        body.set_unreadable_report(writer.unreadable_report());
        let mut load = LoadData::new_for_new_unrelated_webview(page.clone());
        load.data = Some(body);
        asking.name_navigation(TEST_PIPELINE_ID, &load);

        let mut builder = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(page.clone()).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(page.origin())
        .mode(RequestMode::Navigate)
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .redirect_mode(RedirectMode::Manual);
        builder.retain_response_for_cache = marked;
        let message = CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch);
        let Some(CoreResourceMsg::Fetch(passed, _)) = resource::rule(&asking, message) else {
            panic!("the navigation passes: {:?}", asking.refusals());
        };
        assert!(!passed.retain_response_for_cache, "marked: {marked}");

        passed.unreadable_report.tell("not a message");
        assert_eq!(
            (asking.refused(), writer.refused()),
            (0, 1),
            "marked: {marked}"
        );
    }
}

/// The network asks for the chunks of a navigation's carried body on the stream that the first
/// process kept when it put the page into the process, not on one that the request came with.
/// The chunks are read in the writer's group of the router, so the stream has to be the writer's.
fn a_carried_body_is_asked_of_its_writer() {
    let page = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let asking = ProcessRecord::quiet("asks");
    let writer = ProcessRecord::quiet("wrote the body");
    asking.hold_url(&page);
    asking.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &page);

    let (stream, writers_end) = ipc::channel().expect("a channel");
    let mut body = RequestBody::new(stream, BodySource::Object, None);
    body.set_unreadable_report(writer.unreadable_report());
    let mut load = LoadData::new_for_new_unrelated_webview(page.clone());
    load.data = Some(body);
    asking.name_navigation(TEST_PIPELINE_ID, &load);

    let (own_stream, askers_end) = ipc::channel().expect("a channel");
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(page.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(page.origin())
    .mode(RequestMode::Navigate)
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .redirect_mode(RedirectMode::Manual)
    .body(Some(RequestBody::new(own_stream, BodySource::Object, None)));
    let message = CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch);
    let Some(CoreResourceMsg::Fetch(passed, _)) = resource::rule(&asking, message) else {
        panic!("the navigation passes: {:?}", asking.refusals());
    };

    // As the network does when it is done with the request: that leaves the kept body open.
    let passed = passed.body.expect("a body");
    let (chunks, _chunks_port) = ipc::channel().expect("a channel");
    passed
        .clone_stream()
        .lock()
        .as_ref()
        .expect("a stream")
        .send(BodyChunkRequest::Connect(chunks))
        .expect("sent");
    passed.close_stream();

    assert!(
        matches!(
            writers_end.try_recv_timeout(WAIT),
            Ok(BodyChunkRequest::Connect(_))
        ),
        "the writer's stream is not asked"
    );
    assert!(
        askers_end.try_recv().is_err(),
        "the asker's stream is asked"
    );
    assert!(
        asking
            .navigation_body(TEST_PIPELINE_ID)
            .flatten()
            .expect("the body is kept")
            .clone_stream()
            .lock()
            .is_some(),
        "the kept body was closed"
    );

    // A request that is read after its page was released finds no kept body, and the stream
    // that it came with is not asked in its place.
    asking.name_navigation(TEST_PIPELINE_ID, &load);
    asking.release_pipeline(TEST_PIPELINE_ID);
    let (stream, _writers_end) = ipc::channel().expect("a channel");
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(page.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(page.origin())
    .mode(RequestMode::Navigate)
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .redirect_mode(RedirectMode::Manual)
    .body(Some(RequestBody::new(stream, BodySource::Object, None)));
    let message = CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch);
    let Some(CoreResourceMsg::Fetch(passed, _)) = resource::rule(&asking, message) else {
        panic!("the late navigation passes: {:?}", asking.refusals());
    };
    assert!(
        passed.body.expect("a body").clone_stream().lock().is_none(),
        "a late navigation keeps the stream that it came with"
    );

    // A form that is sent again has no body in its load: the asking process makes it, so its
    // stream stays open and is its own to answer for, until the page is released.
    let mut again = LoadData::new_for_new_unrelated_webview(page.clone());
    again.method = "POST".parse().expect("a method");
    again.form_post = Some(FormPost {
        url: page.clone(),
        body: GenericSharedMemory::from_bytes(b"amount=1"),
    });
    for released in [false, true] {
        asking.name_navigation(TEST_PIPELINE_ID, &again);
        if released {
            asking.release_pipeline(TEST_PIPELINE_ID);
        }
        let (stream, _askers_end) = ipc::channel().expect("a channel");
        let builder = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(page.clone()).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(page.origin())
        .mode(RequestMode::Navigate)
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .redirect_mode(RedirectMode::Manual)
        .body(Some(RequestBody::new(stream, BodySource::Object, None)));
        let message = CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch);
        let Some(CoreResourceMsg::Fetch(passed, _)) = resource::rule(&asking, message) else {
            panic!("the form passes: {:?}", asking.refusals());
        };
        assert_eq!(
            passed.body.expect("a body").clone_stream().lock().is_some(),
            !released,
            "released: {released}"
        );
        if !released {
            let before = (asking.refused(), writer.refused());
            passed.unreadable_report.tell("not a message");
            assert_eq!(
                (asking.refused(), writer.refused()),
                (before.0 + 1, before.1),
                "the asking process writes the body"
            );
        }
    }
}

#[test]
fn what_one_process_leaves_unfinished_holds_up_no_other_process() {
    several_processes();
    // The Cache API is off by default, and then no process is given a handle at all.
    let mut preferences = servo_config::prefs::get().clone();
    preferences.dom_serviceworker_enabled = true;
    servo_config::prefs::set(preferences);
    the_mark_for_the_cache_api_is_taken_off_a_navigation();
    a_carried_body_is_asked_of_its_writer();
    let honest = ProcessRecord::quiet("honest");
    let hostile = ProcessRecord::quiet("leaves messages unfinished");

    let caches = Caches::new();

    // The answers to `open` and to the `has` after it come in that order: the script takes them
    // for its promises in the order in which it asked. The router is held while they are given,
    // so an answer that took a way over it would come last.
    let answers = caches.open(&honest, true);
    after_the_router();
    let release = hold_the_router();
    caches.make_the_database();
    handle_in(&answers);
    assert!(
        matches!(
            answers.try_recv_timeout(WAIT),
            Ok(CacheStorageThreadResponse::HasCacheResult(Ok(true)))
        ),
        "no answer to `has` after the one to `open`"
    );
    release.send(()).expect("the router");

    // The honest process's channels: a callback, a relayed sender and the handle of a cache.
    let (heard, callback_received) = unbounded();
    let callback = admit_callback(&honest, move |message: Result<u32, _>| {
        let _ = heard.send(message.expect("a number"));
    })
    .expect("a callback");
    let (target, port) = generic_channel::channel::<u32>().expect("a channel");
    let relay = admit_relay(&honest, target);
    let honest_cache = handle_in(&caches.open(&honest, false));

    // The other process: more handles of the same cache, callbacks and relayed senders than a
    // group may have unfinished messages.
    let mut unfinished = Vec::new();
    for _ in 0..=MOST_OF_A_PROCESS {
        unfinished.push(raw(handle_in(&caches.open(&hostile, false))));
        let callback = admit_callback(&hostile, |_: Result<u32, _>| {}).expect("a callback");
        unfinished.push(raw(callback));
        let (target, _port) = generic_channel::channel::<u32>().expect("a channel");
        unfinished.push(raw(admit_relay(&hostile, target)));
    }
    stall(unfinished);

    callback.send(3).expect("sent");
    assert_eq!(
        callback_received.recv_timeout(WAIT),
        Ok(3),
        "the callback of the other process is not read"
    );
    relay.send(4).expect("sent");
    assert_eq!(
        port.try_recv_timeout(WAIT).ok(),
        Some(4),
        "the relayed sender of the other process is not read"
    );
    let (answer, answered) = GenericCallback::new_blocking().expect("a callback");
    honest_cache
        .send(CacheOperation::Keys {
            request: None,
            options: Default::default(),
            callback: answer,
        })
        .expect("sent");
    assert!(
        matches!(
            answered.try_recv_timeout(WAIT),
            Ok(CacheOperationResponse::KeysResult(Ok(_)))
        ),
        "the cache handle of the other process is not read"
    );
}
