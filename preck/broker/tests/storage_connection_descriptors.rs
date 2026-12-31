// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a connection to client storage keeps of the first process is held in the process's share
//! of descriptors (check 69, issue #2268). The descriptors of the whole test process are counted,
//! so this is the only test of its program.

#![cfg(target_os = "linux")]

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use preck_broker::{ProcessRecord, constellation};
use servo_base::generic_channel::{GenericCallback, use_ipc};
use servo_base::id::{
    PainterId, PipelineNamespace, PipelineNamespaceId, TEST_PIPELINE_ID, WebViewId,
};
use servo_config::opts::{self, Opts};
use servo_constellation_traits::ScriptToConstellationMessage as M;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage::ClientStorageThreadFactory;
use storage_traits::client_storage::connection::{
    ClientStorageConnection, Request, StorageManagerRequest, ToBackend, ToClient,
};
use storage_traits::client_storage::{
    ClientStorageThreadHandle, ClientStorageThreadMessage, StorageKey,
};
use webrender_api::IdNamespace;

const PATIENCE: Duration = Duration::from_secs(30);
/// Those of the test's own ends of a connection, which in the engine are the content process's:
/// the route that reads the answers, the sender that the first process is handed for them, and
/// the gate's sender.
const OF_THE_PROCESS: usize = 3;
const CONNECTIONS: usize = 16;

fn open_descriptors() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .expect("the descriptors")
        .count()
}

/// The count once it has not changed for half a second.
fn settled() -> usize {
    let start = Instant::now();
    let (mut count, mut since) = (open_descriptors(), Instant::now());
    while since.elapsed() < Duration::from_millis(500) {
        assert!(start.elapsed() < PATIENCE, "the descriptors do not settle");
        std::thread::sleep(Duration::from_millis(10));
        let now = open_descriptors();
        if now != count {
            (count, since) = (now, Instant::now());
        }
    }
    count
}

#[test]
fn check_69_the_descriptors_of_a_connection_are_held_in_the_budget() {
    // `storage::gate_connection`.
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    assert!(use_ipc(), "the channels are between processes");
    let mut preferences = servo_config::prefs::get().clone();
    preferences.dom_storage_manager_api_enabled = true;
    servo_config::prefs::set(preferences);
    PipelineNamespace::install(PipelineNamespaceId(9));
    let record = ProcessRecord::quiet("test");
    let webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let url = ServoUrl::parse("https://www.own.example/").expect("an address");
    record.hold_url(&url);
    record.hold_pipeline(TEST_PIPELINE_ID, webview, &url);
    let thread: ClientStorageThreadHandle = ClientStorageThreadFactory::in_memory(
        servo_base::generic_channel::channel().expect("a channel"),
    );

    // The engine's own client end writes the requests; they are taken from it and sent to the
    // gates. It is made before anything is counted.
    let (requests, written) = channel();
    let backend = GenericCallback::new(move |message| {
        if let Ok(message) = message {
            let _ = requests.send(message);
        }
    })
    .expect("a callback");
    let (writer, process) = ClientStorageConnection::new().expect("a connection");
    process
        .send(ToClient::Connected {
            to_backend: backend,
        })
        .expect("sent");

    // A connection that has been answered once, as an honest page's.
    let connect = || -> (GenericCallback<ToBackend>, Receiver<()>) {
        let (given, connected) = channel();
        let (answer, answered) = channel();
        let process = GenericCallback::new(move |message| match message {
            Ok(ToClient::Connected { to_backend }) => {
                let _ = given.send(to_backend);
            },
            Ok(ToClient::Response { .. }) => {
                let _ = answer.send(());
            },
            Err(_) => {},
        })
        .expect("a callback");
        let message = M::NewClientStorageConnection(url.origin(), process);
        let Some((_, _, M::NewClientStorageConnection(_, client))) =
            constellation::rule(&record, (webview, TEST_PIPELINE_ID, message))
        else {
            panic!("no connection: {:?}", record.refusals());
        };
        thread
            .send(ClientStorageThreadMessage::NewConnection {
                storage_key: StorageKey::new(url.origin()).expect("a key"),
                client,
            })
            .expect("sent");
        let to_backend = connected.recv_timeout(PATIENCE).expect("the gate's sender");
        writer.send_request(
            Request::StorageManager(StorageManagerRequest::Persisted),
            |_| {},
        );
        let request = written.recv_timeout(PATIENCE).expect("a request");
        to_backend.send(request).expect("sent");
        answered.recv_timeout(PATIENCE).expect("an answer");
        (to_backend, answered)
    };

    // The first one starts the threads that all connections share.
    let first = connect();
    let open_before = settled();
    let held_before = record.answers().descriptors();

    let connections: Vec<_> = (0..CONNECTIONS).map(|_| connect()).collect();
    let open = settled() - open_before;
    let held = record.answers().descriptors() - held_before;
    let of_the_first_process = open - CONNECTIONS * OF_THE_PROCESS;
    assert!(
        of_the_first_process <= held,
        "{of_the_first_process} descriptors are open in the first process and {held} are held"
    );

    // They come back.
    for (to_backend, _) in &connections {
        to_backend.send(ToBackend::Close).expect("sent");
    }
    drop(connections);
    let start = Instant::now();
    while record.answers().descriptors() != held_before || open_descriptors() > open_before {
        assert!(
            start.elapsed() < PATIENCE,
            "{} held, {} open",
            record.answers().descriptors(),
            open_descriptors()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(first);
}
