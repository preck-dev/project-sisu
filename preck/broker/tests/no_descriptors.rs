// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! #532: a message whose descriptors the first process cannot take is refused whole, and the
//! gate goes on; and what the first process makes for a message is refused, not a panic, when it
//! cannot be made. A test program of its own, with one test: it lowers the program's limit on
//! descriptors.

#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use app_units::Au;
use embedder_traits::{
    EmbedderMsg, EventLoopWaker, PermissionAnswer, PermissionFeature, PermissionSource,
};
use fonts_traits::{
    FontIdentifier, LocalFontIdentifier, SystemFontServiceMessage, SystemFontServiceProxySender,
};
use net_traits::blob_url_store::{BlobResolver, UrlWithBlobClaim};
use net_traits::filemanager_thread::{FileManagerThreadMsg, GetTokenForFileReply};
use net_traits::{CoreResourceMsg, ResourceThreads};
use paint_api::PaintMessage;
use preck_broker::{
    ProcessRecord, ProcessSender, admit_font_service, admit_hang_monitor, admit_namespace_requests,
    admit_paint, admit_with, embedder, files, gate, paint, resource, storage,
};
use serde::{Deserialize, Serialize, Serializer};
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSender, GenericSharedMemory, SendError, channel,
    note_lone_message,
};
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespaceId, TEST_WEBVIEW_ID, WebViewId,
};
use servo_config::opts::{self, Opts};
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage_traits::StorageThreads;
use storage_traits::client_storage::{
    ClientStorageThreadMessage, StorageIdentifier, StorageKey, StorageProxyMap, StorageType,
};
use stylo_atoms::Atom;
use uuid::Uuid;
use webrender_api::{
    FontInstanceKey, FontInstanceOptions, FontInstancePlatformOptions, FontKey, ImageKey,
};

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;

fn limit() -> libc::rlimit {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes a `rlimit` into the pointer, which is valid for the call.
    #[allow(unsafe_code)]
    let result = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) };
    assert_eq!(result, 0);
    limit
}

fn set_soft_limit(soft: libc::rlim_t) {
    let new = libc::rlimit {
        rlim_cur: soft,
        ..limit()
    };
    // SAFETY: `setrlimit` reads a `rlimit` from the pointer, which is valid for the call.
    #[allow(unsafe_code)]
    let result = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &new) };
    assert_eq!(result, 0);
}

/// The numbers of the descriptors that are open (the one that reads the list among them).
fn open_descriptors() -> Vec<u64> {
    let mut open: Vec<u64> = std::fs::read_dir("/proc/self/fd")
        .expect("the descriptors of this program")
        .map(|entry| {
            let name = entry.expect("an entry").file_name();
            name.to_str()
                .and_then(|name| name.parse().ok())
                .expect("a number")
        })
        .collect();
    open.sort_unstable();
    open
}

/// The open descriptors, once they have stayed the same for a quarter of a second. The router
/// and the threads that wait for an answer close theirs some time after what ended them; a
/// number that is freed after the limit was set would be room that the test did not give.
fn settled_descriptors() -> Vec<u64> {
    let mut open = open_descriptors();
    let mut since = Instant::now();
    wait_until("the descriptors to stay the same", || {
        let now = open_descriptors();
        if now != open {
            open = now;
            since = Instant::now();
        }
        since.elapsed() >= Duration::from_millis(250)
    });
    open
}

/// Fill every free number up to a high one, then allow `room` more. High, so that the limit that
/// is set stays above what the neighbours have on their way (`support/descriptor_limit.rs`).
fn leave_room_for(room: usize) -> Vec<std::fs::File> {
    let open = *settled_descriptors().last().expect("some are open");
    // Below the test's own limit by more than any `room`.
    let highest = open.max(limit().rlim_cur - 64);
    let mut held = Vec::new();
    loop {
        let file = std::fs::File::open("/dev/null").expect("/dev/null");
        if std::os::fd::AsRawFd::as_raw_fd(&file) as u64 > highest {
            break;
        }
        held.push(file);
    }
    set_soft_limit(highest + 1 + room as u64);
    held
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "waited for {what} for 30 seconds"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn check_532_a_message_whose_descriptors_cannot_be_taken_is_refused_whole() {
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    // The first process's shared router runs long before there is a content process. Here it
    // would be started by whatever uses it first, which may be a moment without descriptors.
    std::sync::LazyLock::force(&ipc_channel::router::ROUTER);
    // Before anything sends a descriptor.
    descriptor_limit::raise_to(descriptor_limit::ABOVE_THE_NEIGHBOURS);
    let record = ProcessRecord::quiet("no-descriptors");
    let (target, port) = channel::<Vec<GenericCallback<u32>>>().expect("a channel");
    let gate: GenericSender<Vec<GenericCallback<u32>>> =
        gate(&record, "test", target, |_, message| Some(message));
    let (callback, _answers) = GenericCallback::<u32>::new_blocking().expect("a callback");
    let message = || vec![callback.clone(); 4];
    let receive = || {
        port.try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("the message was not passed on"))
    };

    // Once, so that the gate has made what it makes only once (the router of its answers).
    gate.send(message()).expect("the gate takes it");
    drop(receive());
    let before = limit().rlim_cur;

    // No descriptor of the message can be taken; then some; then all of them and not the
    // channels that answer into them.
    for (refusals, room) in [0, 2, 6].into_iter().enumerate() {
        let held = leave_room_for(room);
        gate.send(message()).expect("the gate takes it");
        wait_until("the gate to refuse the message", || {
            record.refused() == refusals + 1
        });
        set_soft_limit(before);
        drop(held);
        // The gate's thread is alive.
        gate.send(message()).expect("the gate takes it");
        assert_eq!(receive().len(), 4);
    }

    answers_that_need_a_channel_are_refused_and_not_a_panic();
    file_token_gates_that_cannot_be_made_are_refused();
    a_font_key_without_a_channel_is_refused_and_the_gate_goes_on();
    a_claim_whose_gates_cannot_be_made_stays_with_the_page();
    a_process_whose_gates_cannot_be_made_is_not_to_be_started();
    a_region_that_cannot_be_made_is_an_error_and_not_a_panic();
}

/// A message that may be dropped alone, as a `postMessage` is, with shared memory in it.
#[derive(Deserialize)]
struct Lone(GenericSharedMemory);

impl Serialize for Lone {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        note_lone_message();
        serializer.serialize_newtype_struct("Lone", &self.0)
    }
}

/// #532: without a descriptor, shared memory can be neither made nor copied. The bytes stay
/// where they are, and a message that would take them elsewhere is not sent. A lone one is
/// dropped alone and the stream goes on; any other ends the stream to the process.
fn a_region_that_cannot_be_made_is_an_error_and_not_a_panic() {
    let record = ProcessRecord::quiet("no-region");
    let (sender, receiver) = channel::<GenericSharedMemory>().expect("a channel");
    let (port, read) = channel::<GenericSharedMemory>().expect("a channel");
    let process = ProcessSender::new(&record, "test", port);
    let (lone_port, lone_read) = channel::<Lone>().expect("a channel");
    let lone = ProcessSender::new(&record, "lone", lone_port);
    let receive = |from: &GenericReceiver<GenericSharedMemory>| {
        from.try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("nothing arrived"))
    };
    let receive_lone = || {
        lone_read
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("nothing arrived"))
            .0
    };
    let made = GenericSharedMemory::from_bytes(b"made before");
    // Once, so that the writer of each port has what it makes only once.
    process.send(made.clone()).expect("queued");
    drop(receive(&read));
    lone.send(Lone(made.clone())).expect("queued");
    drop(receive_lone());
    let before = limit().rlim_cur;

    let held = leave_room_for(0);
    let kept = GenericSharedMemory::from_bytes(b"made without");
    let filled = GenericSharedMemory::from_byte(7, 3);
    let copy = made.clone();
    let lengths = (&*kept, &*filled, &*copy);
    assert_eq!(
        lengths,
        (&b"made without"[..], &[7, 7, 7][..], &b"made before"[..])
    );
    assert!(sender.send(made.clone()).is_err());
    assert!(sender.send(kept.clone()).is_err());
    lone.send(Lone(made.clone())).expect("queued");
    wait_until("the writer to drop the lone message", || {
        lone.dropped() == 1
    });
    process.send(made.clone()).expect("queued");
    wait_until("the stream to end", || {
        process.send(GenericSharedMemory::from_bytes(b"")).is_err()
    });
    set_soft_limit(before);
    drop(held);

    // The stream of lone messages goes on; the other has ended and nothing arrived on it.
    lone.send(Lone(made.clone())).expect("the stream goes on");
    assert_eq!(&*receive_lone(), b"made before");
    assert!(matches!(process.send(made), Err(SendError::Disconnected)));
    assert!(read.try_recv().is_err());

    // With room again, the same values are sent, on the channel that refused them.
    for value in [kept, filled, copy] {
        let bytes = value.to_vec();
        sender.send(value).expect("a region can be made");
        assert_eq!(receive(&receiver).to_vec(), bytes);
    }

    // A value whose bytes stayed here makes one region, which every later send copies.
    let held = leave_room_for(0);
    let kept = GenericSharedMemory::from_bytes(b"one region");
    set_soft_limit(before);
    drop(held);
    sender.send(kept.clone()).expect("a region can be made");
    sender.send(kept.clone()).expect("the same region");
    let clone = kept.clone();
    sender.send(clone).expect("the same region");
    let mut first = receive(&receiver);
    let second = receive(&receiver);
    let third = receive(&receiver);
    // SAFETY: nothing else reads or writes the region while it is written here.
    #[allow(unsafe_code)]
    unsafe {
        first.deref_mut()[0] = b'O';
    }
    assert_eq!(&*second, b"One region");
    assert_eq!(&*third, b"One region");
    assert_eq!(&*kept, b"One region");
}

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {}
}

/// #744: what the first process makes for a process that starts is made on the constellation's
/// thread. Without a descriptor it is no panic there, and the record says not to start it.
fn a_process_whose_gates_cannot_be_made_is_not_to_be_started() {
    fn not_to_be_started(make: impl FnOnce(&Arc<ProcessRecord>)) {
        let record = ProcessRecord::quiet("no-descriptors-to-start");
        assert_eq!(record.start_failure(), None);
        with_no_room(|| make(&record));
        assert!(record.start_failure().is_some());
    }
    let (painting, _port) = crossbeam_channel::unbounded();
    let (alerts, _alerted) = channel().expect("a channel");
    let (namespaces, _asked) = crossbeam_channel::unbounded();
    let (resources, _requests) = channel().expect("a channel");
    let (client_storage, _client) = channel().expect("a channel");
    let (indexed_db, _indexed) = channel().expect("a channel");
    let (web_storage, _web) = channel().expect("a channel");
    let (cache_storage, _cache) = channel().expect("a channel");
    let resource_threads = ResourceThreads::new(resources);
    let storage_threads =
        StorageThreads::new(client_storage, indexed_db, web_storage, cache_storage);
    let (embedder_chan, _embedder) = crossbeam_channel::unbounded();

    not_to_be_started(|record| {
        drop(admit_paint(record, painting.clone(), Box::new(NoWaker)));
    });
    not_to_be_started(|record| drop(admit_hang_monitor(record, alerts)));
    not_to_be_started(|record| drop(admit_namespace_requests(record, namespaces)));
    not_to_be_started(|record| {
        drop(admit_with(
            record.clone(),
            &resource_threads,
            &storage_threads,
            embedder_chan,
            Box::new(NoWaker),
        ));
    });
}

/// A claim on a blob address that a page sends to a shared worker is renewed by the worker's
/// manager through gates of the manager's own (check 24). If they cannot be made, the manager
/// gets no claim and the page keeps it.
fn a_claim_whose_gates_cannot_be_made_stays_with_the_page() {
    let ((page_record, own, ..), (manager, ..)) = (page(), page());
    let blob = Uuid::new_v4();
    let address = ServoUrl::parse(&format!(
        "blob:{}/{blob}",
        own.origin().ascii_serialization()
    ))
    .expect("an address");

    // The page is given its gates and a token, as it is in the engine.
    let (network_revoke, _revoked) = channel::<CoreResourceMsg>().expect("a channel");
    let (network_refresh, refreshed) = channel::<CoreResourceMsg>().expect("a channel");
    let first = Uuid::new_v4();
    let (reply, answer) = channel::<GetTokenForFileReply>().expect("a channel");
    let message =
        CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(blob, reply));
    let Some(CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(
        _,
        to_the_file_manager,
    ))) = resource::rule(&page_record, message)
    else {
        panic!("the request was not passed on");
    };
    to_the_file_manager
        .send(GetTokenForFileReply {
            token: Some(first),
            revoke_sender: network_revoke,
            refresh_sender: network_refresh,
        })
        .expect("the answer is sent");
    let given = answer
        .try_recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("the process is answered"));

    let (file_manager, requests) = channel::<CoreResourceMsg>().expect("a channel");
    thread::spawn(move || {
        if let Ok(CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(_, reply))) =
            requests.recv()
        {
            let _ = reply.send(given);
        }
    });
    let guard = BlobResolver {
        origin: own.origin(),
        resource_threads: &ResourceThreads::new(file_manager),
    }
    .acquire_blob_token_for(&address)
    .expect("a token for a blob address");
    let claim = UrlWithBlobClaim::new(address, Some(guard));

    // The page sends it on its way: the network gives it a token of its own.
    let sent = Uuid::new_v4();
    let transfer = thread::spawn(move || claim.into_transfer());
    match refreshed.try_recv_timeout(Duration::from_secs(10)) {
        Ok(CoreResourceMsg::RefreshTokenForFile(request)) => request
            .new_token_sender
            .send(sent)
            .expect("the answer is sent"),
        _ => panic!("a refresh was expected"),
    }
    let transfer = transfer.join().expect("the transfer");

    assert!(!with_no_room(|| files::hand_over_claim(
        &page_record,
        &manager,
        &transfer
    )));
    assert!(page_record.holds_token(blob, sent));
    assert!(!manager.holds_token(blob, sent));
    assert_eq!((page_record.refused(), manager.refused()), (0, 1));

    assert!(files::hand_over_claim(&page_record, &manager, &transfer));
    assert!(manager.holds_token(blob, sent));
}

/// A record of a process that holds one page of the site `www.own.example`.
fn page() -> (Arc<ProcessRecord>, ServoUrl, PipelineId, WebViewId) {
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let record = ProcessRecord::quiet("no-descriptors-page");
    let webview = TEST_WEBVIEW_ID;
    let pipeline = PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: Index::new(1).expect("an index"),
    };
    record.hold_url(&own);
    record.hold_pipeline(pipeline, webview, &own);
    (record, own, pipeline, webview)
}

/// Run `ask` with no descriptor to be had.
fn with_no_room<T>(ask: impl FnOnce() -> T) -> T {
    let before = limit().rlim_cur;
    let held = leave_room_for(0);
    let result = ask();
    set_soft_limit(before);
    drop(held);
    result
}

/// Each message whose answer passes through the first process once more needs a channel of the
/// first process. Without one it is refused, whoever waits sees its channel close, and the next
/// one passes. (`paint::rule` runs on the router thread that serves every process.)
fn answers_that_need_a_channel_are_refused_and_not_a_panic() {
    let (record, own, pipeline, webview) = page();

    let image_key = |reply| PaintMessage::GenerateImageKey(webview, reply);
    let (reply, answer) = channel::<ImageKey>().expect("a channel");
    assert!(with_no_room(|| paint::rule(&record, image_key(reply))).is_none());
    assert!(answer.recv().is_err(), "the reply is dropped");
    let (reply, _answer) = channel::<ImageKey>().expect("a channel");
    assert!(paint::rule(&record, image_key(reply)).is_some());
    assert_eq!(record.refused(), 1);

    let token = |reply| {
        CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(Uuid::new_v4(), reply))
    };
    let (reply, answer) = channel::<GetTokenForFileReply>().expect("a channel");
    assert!(with_no_room(|| resource::rule(&record, token(reply))).is_none());
    assert!(answer.recv().is_err(), "the reply is dropped");
    let (reply, _answer) = channel::<GetTokenForFileReply>().expect("a channel");
    assert!(resource::rule(&record, token(reply)).is_some());
    assert_eq!(record.refused(), 2);

    let bottle = |sender| ClientStorageThreadMessage::ObtainBottleMap {
        storage_type: StorageType::Local,
        webview: None,
        storage_key: StorageKey::new(own.origin()).expect("a storage key"),
        storage_identifier: StorageIdentifier::LocalStorage,
        sender,
    };
    let (reply, answer) = channel::<Result<StorageProxyMap, String>>().expect("a channel");
    assert!(with_no_room(|| storage::client_storage_rule(&record, bottle(reply))).is_none());
    assert!(answer.recv().is_err(), "the reply is dropped");
    let (reply, _answer) = channel::<Result<StorageProxyMap, String>>().expect("a channel");
    assert!(storage::client_storage_rule(&record, bottle(reply)).is_some());
    assert_eq!(record.refused(), 3);

    let question = |callback| {
        EmbedderMsg::RequestPermission(
            webview,
            PermissionFeature::Notifications,
            PermissionSource {
                origin: "http://www.own.example".to_owned(),
                is_frame: false,
                pipeline_id: pipeline,
            },
            callback,
        )
    };
    let (callback, answer) =
        GenericCallback::<PermissionAnswer>::new_blocking().expect("a callback");
    assert!(with_no_room(|| embedder::rule(&record, question(callback))).is_none());
    assert_eq!(
        answer
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("the process is answered")),
        PermissionAnswer::NotNow
    );
    let (callback, _answer) =
        GenericCallback::<PermissionAnswer>::new_blocking().expect("a callback");
    assert!(embedder::rule(&record, question(callback)).is_some());
    assert_eq!(record.refused(), 4);
}

/// The gates of a process's file tokens are made when the file manager answers, on a thread of
/// the first process: with room for the answer and for nothing else, the process gets nothing
/// (and never the file manager's own senders).
fn file_token_gates_that_cannot_be_made_are_refused() {
    let (record, ..) = page();
    let ask = || {
        let (reply, answer) = channel::<GetTokenForFileReply>().expect("a channel");
        let message = CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(
            Uuid::new_v4(),
            reply,
        ));
        let Some(CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(
            _,
            to_the_file_manager,
        ))) = resource::rule(&record, message)
        else {
            panic!("the request was not passed on");
        };
        (to_the_file_manager, answer)
    };
    let tokens = || GetTokenForFileReply {
        token: Some(Uuid::new_v4()),
        revoke_sender: channel::<CoreResourceMsg>().expect("a channel").0,
        refresh_sender: channel::<CoreResourceMsg>().expect("a channel").0,
    };

    let (to_the_file_manager, answer) = ask();
    let (revoke_sender, revoked) = channel::<CoreResourceMsg>().expect("a channel");
    let reply = GetTokenForFileReply {
        revoke_sender,
        ..tokens()
    };
    let token = reply.token;
    // Sending the reply would otherwise close the test's two ends and so make room for two more
    // descriptors, before or after they are received, as the threads happen to run.
    let _kept = (reply.revoke_sender.clone(), reply.refresh_sender.clone());
    let before = limit().rlim_cur;
    // Room for the two senders of the answer.
    let held = leave_room_for(2);
    to_the_file_manager.send(reply).expect("the answer is sent");
    wait_until("the gates to be refused", || record.refused() == 1);
    set_soft_limit(before);
    drop(held);
    assert!(answer.recv().is_err(), "the process is given nothing");
    assert!(
        matches!(
            revoked.try_recv_timeout(Duration::from_secs(10)),
            Ok(CoreResourceMsg::RevokeTokenForFile(request)) if Some(request.token) == token
        ),
        "the token is revoked"
    );

    let (to_the_file_manager, answer) = ask();
    to_the_file_manager
        .send(tokens())
        .expect("the answer is sent");
    answer
        .try_recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("the process is answered"));
}

/// The font gate asks the service for a key itself, with a channel that it makes for each request
/// (#1028). Room for the reply of the request and not for that channel: the request is answered
/// with a key that is no one's, the service hears nothing, and the gate reads on.
fn a_font_key_without_a_channel_is_refused_and_the_gate_goes_on() {
    let (record, ..) = page();
    let painter = PainterId::from(TEST_WEBVIEW_ID);
    let (service, port) = channel::<SystemFontServiceMessage>().expect("a channel");
    thread::spawn(move || {
        while let Ok(message) = port.recv() {
            if let SystemFontServiceMessage::GetFontKey(painter, reply) = message {
                let _ = reply.send(FontKey::new(painter.into(), 7));
            }
        }
    });
    let gated = admit_font_service(&record, &SystemFontServiceProxySender(service)).0;
    let ask = |reply| {
        gated
            .send(SystemFontServiceMessage::GetFontKey(painter, reply))
            .expect("the gate takes it");
    };
    let answered = |answers: &servo_base::generic_channel::GenericReceiver<FontKey>| {
        answers
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("the process is answered: {:?}", record.refusals()))
    };

    // Ask with room for `room` descriptors, and wait for the gate to refuse.
    let refused_with = |room, reply| {
        let refusals = record.refused();
        let before = limit().rlim_cur;
        let held = leave_room_for(room);
        ask(reply);
        wait_until("the request to be refused", || record.refused() > refusals);
        set_soft_limit(before);
        drop(held);
        record.refusals().last().expect("a refusal").message
    };
    let as_usual = || {
        let (reply, answers) = channel::<FontKey>().expect("a channel");
        ask(reply);
        assert_eq!(answered(&answers), FontKey::new(painter.into(), 7));
    };

    // The message's sender takes one. None is left for the channel that replaces it: the
    // message is turned away whole, and is not held to be unreadable.
    let (reply, answers) = channel::<FontKey>().expect("a channel");
    assert_eq!(refused_with(1, reply), "(turned away)");
    assert!(answers.try_recv_timeout(Duration::from_secs(10)).is_err());

    // Room for that channel and not for the router, which the first sender makes.
    let (reply, _answers) = channel::<FontKey>().expect("a channel");
    assert_eq!(refused_with(3, reply), "(turned away)");

    // What the gate makes once (the router) is made while there are descriptors.
    as_usual();

    // Room for the sender and the channel that replaces it, and not for the service's channel.
    let (reply, answers) = channel::<FontKey>().expect("a channel");
    assert_eq!(refused_with(3, reply), "a font key");
    assert_ne!(answered(&answers), FontKey::new(painter.into(), 7));
    as_usual();

    let (reply, answers) = channel::<FontInstanceKey>().expect("a channel");
    let message = SystemFontServiceMessage::GetFontInstanceKey(painter, reply);
    let refusals = record.refused();
    let before = limit().rlim_cur;
    let held = leave_room_for(3);
    gated.send(message).expect("the gate takes it");
    wait_until("the instance key to be refused", || {
        record.refused() > refusals
    });
    set_soft_limit(before);
    drop(held);
    assert_eq!(
        record.refusals().last().expect("a refusal").message,
        "a font key"
    );
    assert!(answers.try_recv_timeout(Duration::from_secs(10)).is_ok());
    as_usual();

    // The instance of a system font, for which the gate makes a channel of its own too (#1238).
    let (reply, answers) = channel::<FontInstanceKey>().expect("a channel");
    let message = SystemFontServiceMessage::GetFontInstance(
        painter,
        FontIdentifier::Local(LocalFontIdentifier {
            path: Atom::from("/usr/share/fonts/a.ttf"),
            face_index: 0,
            named_instance_index: 0,
        }),
        Au::from_px(16),
        FontInstanceOptions::default(),
        FontInstancePlatformOptions::default(),
        Vec::new(),
        reply,
    );
    let refusals = record.refused();
    let before = limit().rlim_cur;
    let held = leave_room_for(3);
    gated.send(message).expect("the gate takes it");
    wait_until("the font instance to be refused", || {
        record.refused() > refusals
    });
    set_soft_limit(before);
    drop(held);
    assert_eq!(
        record.refusals().last().expect("a refusal").message,
        "a font key"
    );
    assert!(answers.try_recv_timeout(Duration::from_secs(10)).is_ok());
    as_usual();
    assert_eq!(record.refused(), 5);
}
