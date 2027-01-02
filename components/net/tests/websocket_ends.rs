// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How a WebSocket ends at a `Cancel`, before and after the server has answered. And how a
//! request ends whose server has sent its headers and holds the body back.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use embedder_traits::WebResourceResponseMsg;
use ipc_channel::ipc;
use ipc_channel::router::ROUTER;
use net::connector::CACertificates;
use net::embedder::NetToEmbedderMsg;
use net::protocols::ProtocolRegistry;
use net::resource_thread::new_core_resource_thread;
use net::test_util::create_embedder_proxy;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, RequestBuilder, RequestId, RequestMode};
use net_traits::third_party::{self, Above};
use net_traits::{
    CookieSource, CoreResourceMsg, FetchChannels, FetchResponseMsg, ResourceThreads,
    WebSocketDomAction, WebSocketNetworkEvent,
};
use profile_traits::generic_callback::GenericCallback;
use profile_traits::mem::ProfilerChan as MemProfilerChan;
use profile_traits::time::ProfilerChan;
use servo_base::generic_channel::{self, CallbackSetter, GenericSender, lazy_callback};
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_url::ServoUrl;
use tempfile::TempDir;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};

use crate::create_generic_embedder_proxy_and_receiver;

const WAIT: Duration = Duration::from_secs(10);

/// A network thread with an embedder that lets every request go.
pub(crate) fn network(directory: &TempDir) -> GenericSender<CoreResourceMsg> {
    // The network thread needs the async runtime of the test helpers, which this starts once.
    let _ = create_embedder_proxy();
    let (proxy, embedder) = create_generic_embedder_proxy_and_receiver();
    std::thread::spawn(move || {
        while let Ok(message) = embedder.recv() {
            if let NetToEmbedderMsg::WebResourceRequested(_, _, response) = message {
                let _ = response.send(WebResourceResponseMsg::DoNotIntercept);
            }
        }
    });
    let (profiler, _) = generic_channel::channel().unwrap();
    let (memory, _) = generic_channel::channel().unwrap();
    new_core_resource_thread(
        None,
        ProfilerChan(Some(profiler)),
        MemProfilerChan(memory),
        proxy,
        directory.path().to_owned(),
        directory.path().to_owned(),
        CACertificates::Default,
        false,
        Arc::new(ProtocolRegistry::with_internal_protocols()),
    )
    .0
}

/// Ask `network` for a WebSocket to `server`, and accept its connection.
fn connect(
    network: &GenericSender<CoreResourceMsg>,
    server: &TcpListener,
    action_receiver: CallbackSetter<WebSocketDomAction>,
    events: Sender<WebSocketNetworkEvent>,
) -> (RequestId, TcpStream) {
    let url = ServoUrl::parse(&format!("ws://{}/", server.local_addr().unwrap())).unwrap();
    let event_sender = GenericCallback::new(move |event: Result<WebSocketNetworkEvent, _>| {
        let _ = events.send(event.unwrap());
    })
    .unwrap();
    // A page asks, and a page has an `http:` address.
    let page = ServoUrl::parse(&format!("http://{}/", server.local_addr().unwrap())).unwrap();
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(url.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(page.origin())
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .policy_container(Default::default())
    .mode(RequestMode::WebSocket {
        protocols: Vec::new(),
        original_url: url,
    });
    let id = request.id;
    network
        .send(CoreResourceMsg::Fetch(
            request,
            FetchChannels::WebSocket {
                event_sender,
                action_receiver,
            },
        ))
        .unwrap();
    let (connection, _) = server.accept().unwrap();
    connection.set_read_timeout(Some(WAIT)).unwrap();
    (id, connection)
}

/// Read until the other end closes. A read that times out fails the test.
fn wait_for_the_close(connection: &mut TcpStream) {
    let mut bytes = [0; 4096];
    loop {
        match connection.read(&mut bytes) {
            Ok(0) => return,
            Ok(_) => {},
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => return,
            Err(error) => panic!("the WebSocket was not closed: {error}"),
        }
    }
}

#[test]
fn test_cancel_closes_a_websocket_that_the_server_has_not_answered() {
    let directory = TempDir::new().unwrap();
    let network = network(&directory);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let (_actions, action_receiver) = lazy_callback::<WebSocketDomAction>();
    let (events, _received) = unbounded();
    let (id, mut connection) = connect(&network, &server, action_receiver, events);

    network.send(CoreResourceMsg::Cancel(vec![id])).unwrap();
    wait_for_the_close(&mut connection);
}

#[test]
fn test_cancel_closes_an_open_websocket() {
    let directory = TempDir::new().unwrap();
    let network = network(&directory);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let (_actions, action_receiver) = lazy_callback::<WebSocketDomAction>();
    let (events, received) = unbounded();
    let (id, connection) = connect(&network, &server, action_receiver, events);
    let mut socket = tungstenite::accept(connection).expect("a handshake");
    assert!(matches!(
        received.recv_timeout(WAIT),
        Ok(WebSocketNetworkEvent::ConnectionEstablished { .. })
    ));

    network.send(CoreResourceMsg::Cancel(vec![id])).unwrap();
    wait_for_the_close(socket.get_mut());
}

/// The page's process writes the channel of a WebSocket's actions, and the network reads it on
/// the router that every route of the first process shares.
#[test]
fn test_an_unreadable_websocket_action_ends_the_websocket_and_not_the_router() {
    #[derive(serde::Serialize, serde::Deserialize)]
    enum Raw {
        Ipc(ipc::IpcReceiver<u32>),
    }
    let directory = TempDir::new().unwrap();
    let network = network(&directory);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    // A `CallbackSetter` whose channel the test can write anything into.
    let (page, from_page) = ipc::channel::<u32>().unwrap();
    let (setter_sender, setter_receiver) =
        ipc::channel::<CallbackSetter<WebSocketDomAction>>().unwrap();
    setter_sender
        .to_opaque()
        .to::<Raw>()
        .send(Raw::Ipc(from_page))
        .unwrap();
    let action_receiver = setter_receiver.recv().unwrap();
    let (events, _received) = unbounded();
    // The connection has been made, so the listener for the page's actions is set.
    let (_, mut connection) = connect(&network, &server, action_receiver, events);

    page.send(u32::MAX).unwrap();
    wait_for_the_close(&mut connection);

    let (sender, receiver) = ipc::channel::<u32>().unwrap();
    let (passed_on, arrived) = unbounded();
    ROUTER.add_typed_route(
        receiver,
        Box::new(move |message| {
            let _ = passed_on.send(message.unwrap());
        }),
    );
    sender.send(7).unwrap();
    assert_eq!(arrived.recv_timeout(WAIT), Ok(7));
}

/// The page's end of a channel of actions, as it is with several processes.
fn actions_over_ipc() -> (
    ipc::IpcSender<WebSocketDomAction>,
    CallbackSetter<WebSocketDomAction>,
) {
    #[derive(serde::Serialize, serde::Deserialize)]
    enum Raw {
        Ipc(ipc::IpcReceiver<WebSocketDomAction>),
    }
    let (page, from_page) = ipc::channel::<WebSocketDomAction>().unwrap();
    let (sender, receiver) = ipc::channel::<CallbackSetter<WebSocketDomAction>>().unwrap();
    sender
        .to_opaque()
        .to::<Raw>()
        .send(Raw::Ipc(from_page))
        .unwrap();
    (page, receiver.recv().unwrap())
}

/// The first process counts a WebSocket until the network has dropped every sender of its events.
fn still_held(events: &Receiver<WebSocketNetworkEvent>) {
    assert_eq!(
        events.recv_timeout(Duration::from_millis(300)).err(),
        Some(RecvTimeoutError::Timeout)
    );
}

fn given_back(events: &Receiver<WebSocketNetworkEvent>) {
    assert_eq!(
        events.recv_timeout(WAIT).err(),
        Some(RecvTimeoutError::Disconnected)
    );
}

#[test]
fn test_websockets_are_held_until_both_sides_have_let_go() {
    let directory = TempDir::new().unwrap();
    let network = network(&directory);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut open = Vec::new();
    // Each side ends first twice. Every look at a held one takes its whole wait.
    for round in 0..4 {
        let (page, action_receiver) = actions_over_ipc();
        let (events, received) = unbounded();
        let (_, connection) = connect(&network, &server, action_receiver, events);
        let mut socket = tungstenite::accept(connection).expect("a handshake");
        assert!(matches!(
            received.recv_timeout(WAIT),
            Ok(WebSocketNetworkEvent::ConnectionEstablished { .. })
        ));
        if round % 2 == 0 {
            // The server ends first.
            socket.close(None).unwrap();
            socket.flush().unwrap();
            assert!(matches!(
                received.recv_timeout(WAIT),
                Ok(WebSocketNetworkEvent::Close(..))
            ));
        } else {
            // The page ends first, and is told when the network is done.
            page.send(WebSocketDomAction::Abort).unwrap();
            assert!(matches!(
                received.recv_timeout(WAIT),
                Ok(WebSocketNetworkEvent::Fail)
            ));
            wait_for_the_close(socket.get_mut());
        }
        still_held(&received);
        open.push((page, received));
    }
    for (page, received) in open {
        still_held(&received);
        drop(page);
        given_back(&received);
    }
}

/// A server that sends its headers and a part of the body holds the request no longer than
/// whoever cancels it wants.
#[test]
fn test_cancel_closes_a_request_whose_body_stalls() {
    let directory = TempDir::new().unwrap();
    let network = network(&directory);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = ServoUrl::parse(&format!("http://{}/", server.local_addr().unwrap())).unwrap();
    let (answers, received) = unbounded();
    let callback =
        generic_channel::GenericCallback::new(move |message: Result<FetchResponseMsg, _>| {
            let _ = answers.send(message.unwrap());
        })
        .unwrap();
    let request = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(url.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .policy_container(Default::default());
    let id = request.id;
    network
        .send(CoreResourceMsg::Fetch(
            request,
            FetchChannels::ResponseMsg(callback),
        ))
        .unwrap();
    let (mut connection, _) = server.accept().unwrap();
    connection.set_read_timeout(Some(WAIT)).unwrap();
    let mut bytes = [0; 4096];
    assert!(connection.read(&mut bytes).unwrap() > 0, "the request");
    connection
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n0123456789")
        .unwrap();
    loop {
        if let FetchResponseMsg::ProcessResponseChunk(..) = received.recv_timeout(WAIT).unwrap() {
            break;
        }
    }

    network.send(CoreResourceMsg::Cancel(vec![id])).unwrap();
    wait_for_the_close(&mut connection);
    // The request ends without the body: the server has neither sent it nor closed.
    while !matches!(
        received.recv_timeout(WAIT).expect("the request ends"),
        FetchResponseMsg::ProcessResponseEOF(..)
    ) {}
}

/// The cookie that comes with the answer to a handshake is not stored if its site, or every cookie,
/// was cleared since the handshake began.
#[test]
fn test_a_cookie_of_a_websocket_under_way_during_a_clearing_is_not_stored() {
    third_party::note_page(TEST_PIPELINE_ID, Above::Nothing, false);
    let clearings: [(&str, fn(&ResourceThreads), usize); 3] = [
        (
            "another site",
            |threads| {
                threads.clear_cookies_for_sites(&["other.test"]);
            },
            1,
        ),
        (
            "the site",
            |threads| {
                threads.clear_cookies_for_sites(&["127.0.0.1"]);
            },
            0,
        ),
        (
            "every cookie",
            |threads| {
                threads.clear_cookies();
            },
            0,
        ),
    ];
    for (name, clear, kept) in clearings {
        let directory = TempDir::new().unwrap();
        let network = network(&directory);
        let threads = ResourceThreads::new(network.clone());
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = ServoUrl::parse(&format!("http://{}/", server.local_addr().unwrap())).unwrap();
        let (_actions, action_receiver) = lazy_callback::<WebSocketDomAction>();
        let (events, received) = unbounded();
        let (_, connection) = connect(&network, &server, action_receiver, events);

        clear(&threads);
        let _socket = tungstenite::accept_hdr(
            connection,
            |_: &Request, mut response: Response| -> Result<Response, ErrorResponse> {
                response.headers_mut().insert(
                    http::header::SET_COOKIE,
                    http::HeaderValue::from_static("kept=1; Max-Age=3600"),
                );
                Ok(response)
            },
        )
        .expect("a handshake");
        assert!(matches!(
            received.recv_timeout(WAIT),
            Ok(WebSocketNetworkEvent::ConnectionEstablished { .. })
        ));
        let cookies = threads.cookies_for_url(url, CookieSource::HTTP);
        assert_eq!(cookies.len(), kept, "{name}");
    }
}
