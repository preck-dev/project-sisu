// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The gate on a connection to client storage (check 69, issue #2268;
//! `docs/design/process-broker/2268-connections-to-storage.md`).

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use embedder_traits::{EmbedderMsg, PermissionAnswer, PermissionFeature, PermissionSource};
use ipc_channel::ipc;
use preck_broker::storage::{
    MOST_CONNECTION_MESSAGE_BYTES, MOST_UNANSWERED_STORAGE_REQUESTS, check_connection_message,
    client_storage_rule,
};
use preck_broker::{
    MOST_STORAGE_CONNECTIONS, ProcessRecord, RELEASED_GRACE, constellation, embedder,
};
use servo_base::generic_channel::{GenericCallback, use_ipc};
use servo_base::id::{
    PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, TEST_PIPELINE_ID, WebViewId,
};
use servo_config::opts::{self, Opts};
use servo_constellation_traits::ScriptToConstellationMessage as M;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::{ImmutableOrigin, ServoUrl};
use storage::ClientStorageThreadFactory;
use storage_traits::client_storage::connection::{
    ClientStorageConnection, Request, Response, StorageManagerRequest, StorageManagerResponse,
    ToBackend, ToClient,
};
use storage_traits::client_storage::{
    ClientStorageThreadHandle, ClientStorageThreadMessage, StorageKey,
};
use webrender_api::IdNamespace;

const PATIENCE: Duration = Duration::from_secs(30);
/// How long a message that should not come is waited for.
const QUIET: Duration = Duration::from_millis(500);

fn own() -> ImmutableOrigin {
    ServoUrl::parse("https://www.own.example/")
        .expect("an address")
        .origin()
}

fn other() -> ImmutableOrigin {
    ServoUrl::parse("https://shop.other.example/")
        .expect("an address")
        .origin()
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < PATIENCE, "waited for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// One content process that holds one page.
struct World {
    record: Arc<ProcessRecord>,
    webview: WebViewId,
    page: PipelineId,
}

fn world() -> World {
    static SEVERAL: std::sync::Once = std::sync::Once::new();
    SEVERAL.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
        let mut preferences = servo_config::prefs::get().clone();
        preferences.dom_storage_manager_api_enabled = true;
        servo_config::prefs::set(preferences);
    });
    assert!(use_ipc(), "the channels are between processes");
    PipelineNamespace::install(PipelineNamespaceId(9));
    let record = ProcessRecord::quiet("test");
    let webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let page = TEST_PIPELINE_ID;
    let url = ServoUrl::parse("https://www.own.example/").expect("an address");
    record.hold_url(&url);
    record.hold_pipeline(page, webview, &url);
    World {
        record,
        webview,
        page,
    }
}

/// The process asks for a connection for `origin`; what the constellation is handed for the
/// storage thread, if the gate lets the question by.
fn ask(
    world: &World,
    origin: ImmutableOrigin,
    client: GenericCallback<ToClient>,
) -> Option<GenericCallback<ToClient>> {
    let message = M::NewClientStorageConnection(origin, client);
    let (_, _, passed) = constellation::rule(&world.record, (world.webview, world.page, message))?;
    match passed {
        M::NewClientStorageConnection(_, client) => Some(client),
        _ => panic!("another message"),
    }
}

/// Drops its sender's channel when the callback that holds it is dropped.
fn callback<T>(mut take: impl FnMut(T) + Send + 'static) -> (GenericCallback<T>, Receiver<()>)
where
    T: for<'de> serde::Deserialize<'de> + serde::Serialize + Send + 'static,
{
    let (held, dropped) = channel::<()>();
    let callback = GenericCallback::new(move |message| {
        let _held = &held;
        if let Ok(message) = message {
            take(message);
        }
    })
    .expect("a callback");
    (callback, dropped)
}

/// A connection as a process that does what it likes has it, and the storage thread's end as a
/// test sees it.
struct Connection {
    /// What the process was given to send its requests on.
    to_backend: GenericCallback<ToBackend>,
    /// The callback that the storage thread was handed.
    client: GenericCallback<ToClient>,
    /// What reached the storage thread.
    reached: Receiver<ToBackend>,
    /// Closed when the storage thread's end is dropped.
    backend_dropped: Receiver<()>,
}

fn connect(world: &World) -> Connection {
    let (given, connected) = channel();
    let (process, _) = callback(move |message| {
        if let ToClient::Connected { to_backend } = message {
            let _ = given.send(to_backend);
        }
    });
    let client = ask(world, own(), process).expect("a connection");
    let (reach, reached) = channel();
    let (backend, backend_dropped) = callback(move |message| {
        let _ = reach.send(message);
    });
    client
        .send(ToClient::Connected {
            to_backend: backend,
        })
        .expect("the gate takes the answer");
    let to_backend = connected.recv_timeout(PATIENCE).expect("the gate's sender");
    Connection {
        to_backend,
        client,
        reached,
        backend_dropped,
    }
}

/// `sender` as a channel that carries something else: what a process that writes its own bytes
/// does.
fn written_as<T>(sender: &GenericCallback<ToBackend>) -> GenericCallback<T>
where
    T: for<'de> serde::Deserialize<'de> + serde::Serialize + Send + 'static,
{
    let (to, from) = ipc::channel::<GenericCallback<ToBackend>>().expect("a channel");
    to.send(sender.clone()).expect("sent");
    from.to_opaque()
        .to::<GenericCallback<T>>()
        .recv()
        .expect("the same sender")
}

#[test]
fn check_69_a_connection_is_given_for_an_origin_of_the_process_only() {
    // `constellation::check`.
    let world = world();
    let (process, dropped) = callback(|_: ToClient| {});
    assert!(ask(&world, other(), process).is_none());
    assert_eq!(world.record.refused(), 1);
    assert_eq!(
        dropped.recv_timeout(PATIENCE),
        Err(RecvTimeoutError::Disconnected),
        "the process's end is closed"
    );
    assert_eq!(world.record.storage_connections(), 0);
}

/// The whole way, with the client-storage thread and the engine's own client end.
#[test]
fn check_69_the_requests_of_an_honest_page_are_answered() {
    // `storage::gate_connection` and `connection_gate`.
    let world = world();
    let thread: ClientStorageThreadHandle = ClientStorageThreadFactory::in_memory(
        servo_base::generic_channel::channel().expect("a channel"),
    );
    let (connection, process) = ClientStorageConnection::new().expect("a connection");
    let client = ask(&world, own(), process).expect("a connection");
    thread
        .send(ClientStorageThreadMessage::NewConnection {
            storage_key: StorageKey::new(own()).expect("a key"),
            client,
        })
        .expect("sent");
    let (answer, answers) = channel();
    // More than may be unanswered at once: each answer makes room for the next.
    let asked = 3 * MOST_UNANSWERED_STORAGE_REQUESTS;
    for number in 0..asked {
        let answer = answer.clone();
        let request = match number % 3 {
            0 => StorageManagerRequest::Persisted,
            1 => StorageManagerRequest::Persist {
                permission_granted: false,
            },
            _ => StorageManagerRequest::Estimate,
        };
        connection.send_request(Request::StorageManager(request), move |response| {
            let _ = answer.send(response);
        });
    }
    for _ in 0..asked {
        let Response::StorageManager(response) = answers
            .recv_timeout(PATIENCE)
            .expect("an answer")
            .expect("not closed");
        match response {
            StorageManagerResponse::Persisted(result) | StorageManagerResponse::Persist(result) => {
                assert!(result.is_ok(), "{result:?}")
            },
            StorageManagerResponse::Estimate(result) => assert!(result.is_ok(), "{result:?}"),
        }
    }
    assert_eq!(world.record.refused(), 0);
    drop(connection);
}

#[test]
fn check_69_each_kind_of_message_is_held_to_the_origin_and_the_size() {
    // `storage::check_connection_message`.
    let world = world();
    let (requests, sent) = channel();
    let (backend, _) = callback(move |message| {
        let _ = requests.send(message);
    });
    let (connection, process) = ClientStorageConnection::new().expect("a connection");
    process
        .send(ToClient::Connected {
            to_backend: backend,
        })
        .expect("sent");
    for request in [
        StorageManagerRequest::Persisted,
        StorageManagerRequest::Persist {
            permission_granted: true,
        },
        StorageManagerRequest::Estimate,
    ] {
        connection.send_request(Request::StorageManager(request), |_| {});
        let message = sent.recv_timeout(PATIENCE).expect("the request");
        let check = |origin: &ImmutableOrigin, size| {
            check_connection_message(&world.record, origin, &message, size)
        };
        assert!(check(&own(), MOST_CONNECTION_MESSAGE_BYTES).is_ok());
        assert!(check(&own(), MOST_CONNECTION_MESSAGE_BYTES + 1).is_err());
        assert!(check(&other(), 8).is_err(), "{message:?}");
    }
    assert!(check_connection_message(&world.record, &own(), &ToBackend::Close, 1).is_ok());
}

/// A page of the process asks for persistent storage, and the window answers.
fn window_answers(world: &World, answer: PermissionAnswer) {
    let (callback, answered) =
        GenericCallback::<PermissionAnswer>::new_blocking().expect("a callback");
    let source = PermissionSource {
        origin: own().ascii_serialization().into_owned(),
        is_frame: false,
        pipeline_id: world.page,
    };
    let message = EmbedderMsg::RequestPermission(
        world.webview,
        PermissionFeature::PersistentStorage,
        source,
        callback,
    );
    let Some(EmbedderMsg::RequestPermission(_, _, _, window)) =
        embedder::rule(&world.record, message)
    else {
        panic!("the question is passed on: {:?}", world.record.refusals());
    };
    window.send(answer).expect("the answer goes back");
    assert_eq!(answered.recv().expect("an answer"), answer);
}

/// What reaches the storage thread as the permission of a `persist()` that says `said`, on a
/// connection and in the message of its own.
fn persist_reaches(world: &World, connection: &Connection, said: bool) -> [bool; 2] {
    // The engine's client end writes the request; it is taken from it and sent to the gate.
    let (requests, written) = channel();
    let (backend, _) = callback(move |message| {
        let _ = requests.send(message);
    });
    let (writer, process) = ClientStorageConnection::new().expect("a connection");
    process
        .send(ToClient::Connected {
            to_backend: backend,
        })
        .expect("sent");
    writer.send_request(
        Request::StorageManager(StorageManagerRequest::Persist {
            permission_granted: said,
        }),
        |_| {},
    );
    let message = written.recv_timeout(PATIENCE).expect("a request");
    connection.to_backend.send(message).expect("sent");
    let Ok(ToBackend::Request {
        request:
            Request::StorageManager(StorageManagerRequest::Persist {
                permission_granted: on_connection,
            }),
        ..
    }) = connection.reached.recv_timeout(PATIENCE)
    else {
        panic!("no persist()");
    };
    let (sender, _receiver) = servo_base::generic_channel::channel().expect("a channel");
    let message = ClientStorageThreadMessage::Persist {
        origin: own(),
        permission_granted: said,
        sender,
    };
    let Some(ClientStorageThreadMessage::Persist {
        permission_granted: in_message,
        ..
    }) = client_storage_rule(&world.record, message)
    else {
        panic!("no persist()");
    };
    [on_connection, in_message]
}

#[test]
fn check_29_persistence_is_what_the_window_allowed_and_not_what_the_process_says() {
    let world = world();
    let connection = connect(&world);
    assert_eq!(persist_reaches(&world, &connection, true), [false, false]);
    window_answers(&world, PermissionAnswer::NotNow);
    assert_eq!(persist_reaches(&world, &connection, true), [false, false]);
    window_answers(&world, PermissionAnswer::Allow);
    assert_eq!(persist_reaches(&world, &connection, false), [true, true]);
    window_answers(&world, PermissionAnswer::Deny);
    assert_eq!(persist_reaches(&world, &connection, true), [false, false]);
    assert_eq!(world.record.refused(), 0);
}

#[test]
fn check_69_a_message_that_is_too_large_or_of_no_kind_is_not_passed_on() {
    // `storage::connection_gate`.
    let world = world();
    let connection = connect(&world);
    // `Close` (variant 1) with bytes behind it, which reading would pass over.
    written_as::<(u8, Vec<u8>)>(&connection.to_backend)
        .send((1, vec![0; 100_000]))
        .expect("sent");
    wait_until("the refusal", || world.record.refused() == 1);
    assert_eq!(world.record.refusals()[0].message, "(too large)");
    // A variant that there is not.
    written_as::<(u8, u8)>(&connection.to_backend)
        .send((7, 0))
        .expect("sent");
    wait_until("the refusal", || world.record.refused() == 2);
    assert_eq!(world.record.refusals()[1].message, "(unreadable)");
    // The first thing that reaches the thread is what comes next.
    connection.to_backend.send(ToBackend::Close).expect("sent");
    assert!(matches!(
        connection.reached.recv_timeout(PATIENCE),
        Ok(ToBackend::Close)
    ));
    assert!(connection.reached.recv_timeout(QUIET).is_err());
}

#[test]
fn check_69_one_close_is_passed_on() {
    // `storage::connection_gate`.
    let world = world();
    let connection = connect(&world);
    for _ in 0..2 {
        connection.to_backend.send(ToBackend::Close).expect("sent");
    }
    assert!(matches!(
        connection.reached.recv_timeout(PATIENCE),
        Ok(ToBackend::Close)
    ));
    // Nothing more, and the storage thread's end is let go of.
    assert_eq!(
        connection.reached.recv_timeout(PATIENCE).err(),
        Some(RecvTimeoutError::Disconnected)
    );
    assert_eq!(world.record.refused(), 0);
}

#[test]
fn check_69_the_storage_thread_has_only_so_many_requests_unanswered() {
    // `storage::connection_gate` and `gate_connection`.
    let world = world();
    let connection = connect(&world);
    // The engine's client end writes the requests; they are taken from it and sent to the gate.
    let (requests, written) = channel();
    let (backend, _) = callback(move |message| {
        let _ = requests.send(message);
    });
    let (writer, process) = ClientStorageConnection::new().expect("a connection");
    process
        .send(ToClient::Connected {
            to_backend: backend,
        })
        .expect("sent");
    let more = 3;
    for _ in 0..MOST_UNANSWERED_STORAGE_REQUESTS + more {
        writer.send_request(
            Request::StorageManager(StorageManagerRequest::Persisted),
            |_| {},
        );
        let message = written.recv_timeout(PATIENCE).expect("a request");
        connection.to_backend.send(message).expect("sent");
    }
    let mut first = None;
    for _ in 0..MOST_UNANSWERED_STORAGE_REQUESTS {
        match connection.reached.recv_timeout(PATIENCE) {
            Ok(ToBackend::Request { id, .. }) => first.get_or_insert(id),
            other => panic!("{other:?}"),
        };
    }
    assert!(
        connection.reached.recv_timeout(QUIET).is_err(),
        "no more while none is answered"
    );
    connection
        .client
        .send(ToClient::Response {
            id: first.expect("a request"),
            response: Response::StorageManager(StorageManagerResponse::Persisted(Ok(false))),
        })
        .expect("sent");
    assert!(connection.reached.recv_timeout(PATIENCE).is_ok());
    assert!(connection.reached.recv_timeout(QUIET).is_err());
}

#[test]
fn check_69_a_process_has_only_so_many_connections() {
    // `storage::gate_connection`.
    let world = world();
    let mut connections: Vec<Connection> = (0..MOST_STORAGE_CONNECTIONS)
        .map(|_| connect(&world))
        .collect();
    let (process, dropped) = callback(|_: ToClient| {});
    assert!(ask(&world, own(), process).is_none());
    assert_eq!(world.record.refused(), 1);
    assert_eq!(
        dropped.recv_timeout(PATIENCE),
        Err(RecvTimeoutError::Disconnected)
    );
    // A connection that the process lets go of is let go of by the storage thread too, and
    // makes room.
    let Connection {
        to_backend,
        backend_dropped,
        ..
    } = connections.pop().expect("a connection");
    drop(to_backend);
    assert_eq!(
        backend_dropped.recv_timeout(PATIENCE),
        Err(RecvTimeoutError::Disconnected)
    );
    wait_until("the place", || {
        world.record.storage_connections() < MOST_STORAGE_CONNECTIONS
    });
    connect(&world);
}

#[test]
fn check_69_no_connection_for_a_page_that_is_gone() {
    // Check 13, in `constellation::check`.
    let world = world();
    // Just closed: the process may not have heard, so the gate passes the question on. The
    // constellation, which has no such page, drops the client, and the place is given back.
    world.record.release_pipeline(world.page);
    let (process, dropped) = callback(|_: ToClient| {});
    let client = ask(&world, own(), process).expect("a page that was just closed");
    drop(client);
    assert_eq!(
        dropped.recv_timeout(PATIENCE),
        Err(RecvTimeoutError::Disconnected)
    );
    wait_until("the place", || world.record.storage_connections() == 0);
    // Long closed.
    let long_ago = Instant::now()
        .checked_sub(RELEASED_GRACE * 2)
        .expect("a time");
    world.record.hold_pipeline(
        world.page,
        world.webview,
        &ServoUrl::parse("https://www.own.example/").expect("an address"),
    );
    world.record.release_pipeline_at(world.page, long_ago);
    let (process, _) = callback(|_: ToClient| {});
    assert!(ask(&world, own(), process).is_none());
    assert_eq!(world.record.storage_connections(), 0);
}

#[test]
fn check_69_nothing_passes_on_a_connection_once_the_process_is_let_go_of() {
    // `storage::connection_gate`.
    let world = world();
    let connection = connect(&world);
    world.record.close();
    connection.to_backend.send(ToBackend::Close).expect("sent");
    assert_eq!(
        connection.backend_dropped.recv_timeout(PATIENCE),
        Err(RecvTimeoutError::Disconnected),
        "the storage thread's end is let go of"
    );
    assert!(connection.reached.try_recv().is_err());
}
