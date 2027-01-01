// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A change of the proxy preferences while the resource thread runs (`docs/design/proxy.md`,
//! XP10 and XT5).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use embedder_traits::{EventLoopWaker, GenericEmbedderProxy};
use net::async_runtime::spawn_task;
use net::protocols::ProtocolRegistry;
use net::resource_thread::new_resource_threads;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, RequestBuilder, RequestMode};
use net_traits::{
    CookieSource, CoreResourceMsg, CoreResourceThread, FetchChannels, FetchResponseMsg,
    MessageData, NetworkError, WebSocketDomAction, WebSocketNetworkEvent,
};
use profile_traits::generic_callback::GenericCallback as ProfileGenericCallback;
use profile_traits::mem::ProfilerChan as MemProfilerChan;
use profile_traits::time::ProfilerChan;
use servo_base::generic_channel::{self, GenericCallback, LazyCallback, lazy_callback};
use servo_config::prefs;
use servo_url::ServoUrl;
use tempfile::TempDir;

/// Long enough for anything that is going to happen on a loaded machine.
const WAIT: Duration = Duration::from_secs(20);

/// What a server saw: each request head, and the end of each connection with what came after the
/// last head.
#[derive(Debug)]
enum Seen {
    Request(String),
    Closed(String, Vec<u8>),
}

/// A proxy, or a server that is reached directly. It answers by what it is asked for.
fn server() -> (String, Receiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let sender = sender.clone();
            let stream = stream.unwrap();
            std::thread::spawn(move || serve(stream, sender));
        }
    });
    (address, receiver)
}

fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    String::from_utf8(head).ok()
}

fn serve(mut stream: TcpStream, seen: Sender<Seen>) {
    let mut last = String::new();
    let mut rest = Vec::new();
    while let Some(head) = read_head(&mut stream) {
        last = head.clone();
        let _ = seen.send(Seen::Request(head.clone()));
        if head.starts_with("CONNECT silent.invalid:") {
            // A proxy that never answers.
            break;
        } else if head.starts_with("CONNECT ") {
            let _ = stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
            continue;
        }

        let key = head.split("\r\n").find_map(|line| {
            let (name, value) = line.split_once(": ")?;
            name.eq_ignore_ascii_case("sec-websocket-key")
                .then_some(value)
        });
        if let Some(key) = key {
            let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
            let _ = write!(
                stream,
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\
                 Connection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            // Frames follow, which are not heads.
            break;
        } else if head.contains("/slow ") {
            // A download that never ends, and may be kept in the cache.
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nCache-Control: max-age=1000\r\n\
                  Content-Length: 1000000\r\n\r\nthe first part",
            );
        } else if head.contains("/held ") {
            // A server that has not answered yet.
            break;
        } else if head.contains("/unsized ") {
            // Without a length, the end of the connection is the end of the answer.
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\nthe first part");
        } else {
            // The connection stays open, for the next request.
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        }
    }
    let mut buffer = [0; 512];
    while let Ok(length @ 1..) = stream.read(&mut buffer) {
        rest.extend_from_slice(&buffer[..length]);
    }
    let _ = seen.send(Seen::Closed(last, rest));
}

fn request_of(seen: &Receiver<Seen>) -> String {
    match seen.recv_timeout(WAIT) {
        Ok(Seen::Request(head)) => head,
        other => panic!("no request: {other:?}"),
    }
}

/// The next `count` connections to end. Nothing else may be asked of the server in the meantime,
/// and nothing may come over a connection before its end.
fn closed(seen: &Receiver<Seen>, count: usize) -> Vec<String> {
    let mut heads: Vec<String> = (0..count)
        .map(|_| match seen.recv_timeout(WAIT) {
            Ok(Seen::Closed(head, rest)) => {
                assert!(rest.is_empty(), "{head}: {rest:?}");
                head.split(" HTTP/").next().unwrap().to_owned()
            },
            other => panic!("a connection was not closed: {other:?}"),
        })
        .collect();
    heads.sort();
    heads
}

fn nothing_happens(seen: &Receiver<Seen>) {
    match seen.recv_timeout(Duration::from_millis(500)) {
        Err(RecvTimeoutError::Timeout) => {},
        other => panic!("something happened: {other:?}"),
    }
}

fn request(url: &str) -> RequestBuilder {
    let url = ServoUrl::parse(url).unwrap();
    RequestBuilder::new(
        None,
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
        Referrer::NoReferrer,
    )
    .origin(url.origin())
    .policy_container(Default::default())
}

fn fetch(thread: &CoreResourceThread, url: &str) -> Receiver<FetchResponseMsg> {
    let (sender, receiver) = channel();
    let callback = GenericCallback::new(move |message| {
        let _ = sender.send(message.unwrap());
    })
    .unwrap();
    thread
        .send(CoreResourceMsg::Fetch(
            request(url),
            FetchChannels::ResponseMsg(callback),
        ))
        .unwrap();
    receiver
}

fn first_part(response: &Receiver<FetchResponseMsg>) {
    loop {
        match response.recv_timeout(WAIT).unwrap() {
            FetchResponseMsg::ProcessResponseChunk(..) => return,
            FetchResponseMsg::ProcessResponseEOF(_, result, _) => panic!("ended: {result:?}"),
            _ => {},
        }
    }
}

fn end(response: &Receiver<FetchResponseMsg>) -> Result<(), NetworkError> {
    loop {
        if let FetchResponseMsg::ProcessResponseEOF(_, result, _) =
            response.recv_timeout(WAIT).unwrap()
        {
            return result;
        }
    }
}

/// An open WebSocket, as a page has it.
struct Socket {
    events: Receiver<WebSocketNetworkEvent>,
    // Without it the page would seem to have closed the socket.
    actions: LazyCallback<WebSocketDomAction>,
}

fn open_websocket(thread: &CoreResourceThread, url: &str) -> Socket {
    let url = ServoUrl::parse(url).unwrap();
    let (sender, events) = channel();
    let event_sender = ProfileGenericCallback::new(move |event| {
        let _ = sender.send(event.unwrap());
    })
    .unwrap();
    let (actions, action_receiver) = lazy_callback();
    let request = request(url.as_str()).mode(RequestMode::WebSocket {
        protocols: vec![],
        original_url: url,
    });
    thread
        .send(CoreResourceMsg::Fetch(
            request,
            FetchChannels::WebSocket {
                event_sender,
                action_receiver,
            },
        ))
        .unwrap();
    let established = events.recv_timeout(WAIT).unwrap();
    assert!(
        matches!(
            established,
            WebSocketNetworkEvent::ConnectionEstablished { .. }
        ),
        "{established:?}"
    );
    Socket { events, actions }
}

impl Socket {
    fn failed(&self) {
        let event = self.events.recv_timeout(WAIT).unwrap();
        assert!(matches!(event, WebSocketNetworkEvent::Fail), "{event:?}");
    }
}

/// Set the three preferences at once, as a settings page would.
fn set_proxy(mode: &str, url: &str, bypass: &str) {
    let mut preferences = prefs::get().clone();
    preferences.network_proxy_mode = mode.into();
    preferences.network_proxy_url = url.into();
    preferences.network_proxy_bypass = bypass.into();
    prefs::set(preferences);
}

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn wake(&self) {}
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
}

/// One test, since the preferences belong to the whole process.
#[test]
fn test_a_change_of_the_proxy_closes_the_old_connections() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    set_proxy("none", "", "");

    let (profiler, _profiler) = generic_channel::channel().unwrap();
    let (memory, _memory) = generic_channel::channel().unwrap();
    let (embedder, _) = crossbeam_channel::unbounded();
    let directory = TempDir::new().unwrap();
    let (threads, private_threads, mut factory, _runtime) = new_resource_threads(
        None,
        ProfilerChan(Some(profiler)),
        MemProfilerChan(memory),
        GenericEmbedderProxy {
            sender: embedder,
            event_loop_waker: Box::new(NoWaker),
        },
        directory.path().to_owned(),
        directory.path().to_owned(),
        None,  /* certificate_path */
        false, /* ignore_certificate_errors */
        Arc::new(ProtocolRegistry::default()),
    );
    let (thread, private_thread) = (threads.core_thread, private_threads.core_thread);

    // From no proxy: a WebSocket that goes directly is closed too.
    let (direct_address, direct) = server();
    let socket = open_websocket(&thread, &format!("ws://{direct_address}/direct"));
    request_of(&direct);

    let (old_address, old) = server();
    let (new_address, new) = server();
    set_proxy("manual", &format!("http://{old_address}"), "");
    socket.failed();
    assert_eq!(closed(&direct, 1), ["GET /direct"]);

    // Under the old proxy: an idle connection, a WebSocket, two downloads, one consumer that
    // waits for the first of them in the cache, and a tunnel that is still being asked for.
    let idle = fetch(&thread, "http://idle.invalid/idle");
    assert_eq!(end(&idle), Ok(()));
    request_of(&old);
    // Private browsing has connections of its own, which are closed with the others.
    let private_idle = fetch(&private_thread, "http://private.invalid/idle");
    assert_eq!(end(&private_idle), Ok(()));
    request_of(&old);
    let socket = open_websocket(&thread, "ws://socket.invalid/socket");
    assert!(request_of(&old).starts_with("CONNECT socket.invalid:80 "));
    assert!(request_of(&old).starts_with("GET /socket "));
    let slow = fetch(&thread, "http://download.invalid/slow");
    first_part(&slow);
    request_of(&old);
    let unsized_download = fetch(&thread, "http://unsized.invalid/unsized");
    first_part(&unsized_download);
    request_of(&old);
    // A request that has no answer yet.
    let unanswered = fetch(&thread, "http://held.invalid/held");
    request_of(&old);
    let waiting = fetch(&thread, "http://download.invalid/slow");
    let silent = fetch(&thread, "https://silent.invalid/");
    assert!(request_of(&old).starts_with("CONNECT silent.invalid:443 "));
    nothing_happens(&old);

    // The same configuration, written another way, closes nothing.
    set_proxy("manual", &old_address, "");
    nothing_happens(&old);

    set_proxy("manual", &format!("http://{new_address}"), "");
    socket.failed();
    let changed = Err(NetworkError::HttpError(
        "The connection was closed, because the proxy setting changed.".into(),
    ));
    assert_eq!(end(&slow), changed);
    assert_eq!(end(&unsized_download), changed);
    assert_eq!(end(&silent), changed);
    assert_eq!(end(&unanswered), changed);
    // So does the one that was waiting in the cache for the first download.
    assert_eq!(end(&waiting), changed);
    // The old proxy gets the end of each connection, and nothing else. The one of the WebSocket
    // is told apart by its last head, which is the handshake inside the tunnel.
    assert_eq!(
        closed(&old, 7),
        [
            "CONNECT silent.invalid:443",
            "GET /socket",
            "GET http://download.invalid/slow",
            "GET http://held.invalid/held",
            "GET http://idle.invalid/idle",
            "GET http://private.invalid/idle",
            "GET http://unsized.invalid/unsized",
        ]
    );

    // The part of the download that was cut off is not taken from the cache: the same address is
    // asked for anew, under the new proxy.
    let slow = fetch(&thread, "http://download.invalid/slow");
    assert!(request_of(&new).starts_with("GET http://download.invalid/slow "));
    first_part(&slow);
    let again = fetch(&thread, "http://idle.invalid/idle");
    assert_eq!(end(&again), Ok(()));
    assert!(request_of(&new).starts_with("GET http://idle.invalid/idle "));
    let socket = open_websocket(&thread, "ws://socket.invalid/socket");
    assert!(request_of(&new).starts_with("CONNECT socket.invalid:80 "));
    assert!(request_of(&new).starts_with("GET /socket "));
    nothing_happens(&old);

    // The connections are closed when the preferences are set, not when their tasks come to run:
    // every thread of the runtime is held while that is looked at.
    let held = Arc::new(RwLock::new(()));
    let hold = held.write().unwrap();
    for _ in 0..1000 {
        let held = held.clone();
        spawn_task(async move {
            drop(held.read());
        });
    }
    std::thread::sleep(Duration::from_millis(500));
    set_proxy("refuse", "", "");
    assert_eq!(
        closed(&new, 3),
        [
            "GET /socket",
            "GET http://download.invalid/slow",
            "GET http://idle.invalid/idle",
        ]
    );
    drop(hold);

    socket.failed();
    assert_eq!(end(&slow), changed);
    let refused = fetch(&thread, "http://refused.invalid/");
    assert!(end(&refused).is_err());
    nothing_happens(&new);

    // A private session that starts later goes by the configuration of its own start.
    let (later_address, later) = server();
    set_proxy("manual", &format!("http://{later_address}"), "");
    let session = factory.spawn().expect("a network thread").core_thread;
    let idle = fetch(&session, "http://session.invalid/idle");
    assert_eq!(end(&idle), Ok(()));
    assert!(request_of(&later).starts_with("GET http://session.invalid/idle "));
    nothing_happens(&new);

    // And a change closes its connections too.
    set_proxy("refuse", "", "");
    assert_eq!(closed(&later, 1), ["GET http://session.invalid/idle"]);

    // An open WebSocket of a private session that has ended is closed by a change as well, also
    // before its task has seen that it was cancelled.
    let (last_address, last) = server();
    set_proxy("manual", &format!("http://{last_address}"), "");
    let socket = open_websocket(&private_thread, "ws://ended.invalid/socket");
    assert!(request_of(&last).starts_with("CONNECT ended.invalid:80 "));
    assert!(request_of(&last).starts_with("GET /socket "));
    let hold = held.write().unwrap();
    for _ in 0..1000 {
        let held = held.clone();
        spawn_task(async move {
            drop(held.read());
        });
    }
    std::thread::sleep(Duration::from_millis(500));
    private_thread
        .send(CoreResourceMsg::EndPrivateSession)
        .unwrap();
    // Answered after the end of the session, since the thread takes its messages in order.
    let (sender, receiver) = generic_channel::channel().unwrap();
    private_thread
        .send(CoreResourceMsg::GetCookiesForUrl(
            ServoUrl::parse("http://ended.invalid/").unwrap(),
            sender,
            CookieSource::HTTP,
        ))
        .unwrap();
    receiver.recv().unwrap();
    nothing_happens(&last);
    set_proxy("refuse", "", "");
    assert_eq!(closed(&last, 1), ["GET /socket"]);
    socket
        .actions
        .send(WebSocketDomAction::SendMessage(MessageData::Text(
            "too late".into(),
        )))
        .unwrap();
    drop(hold);
    socket.failed();
    nothing_happens(&last);

    // A page that has much to send still hears its server, which reads nothing here.
    set_proxy("none", "", "");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (say, told) = channel::<()>();
    std::thread::spawn(move || {
        let mut socket = tungstenite::accept(listener.accept().unwrap().0).unwrap();
        told.recv().unwrap();
        socket.send(tungstenite::Message::text("hello")).unwrap();
        // Open until the test ends.
        let _ = told.recv();
    });
    let socket = open_websocket(&thread, &format!("ws://{address}/"));
    // Held, so that the greeting has arrived and all the messages wait when the loop runs again.
    let hold = held.write().unwrap();
    for _ in 0..1000 {
        let held = held.clone();
        spawn_task(async move {
            drop(held.read());
        });
    }
    std::thread::sleep(Duration::from_millis(500));
    say.send(()).unwrap();
    // Together more than the buffers of the connection hold, so that sending has to wait.
    for _ in 0..32768 {
        socket
            .actions
            .send(WebSocketDomAction::SendMessage(MessageData::Text(
                "x".repeat(1024),
            )))
            .unwrap();
    }
    std::thread::sleep(Duration::from_millis(500));
    drop(hold);
    let event = socket.events.recv_timeout(WAIT).unwrap();
    assert!(
        matches!(event, WebSocketNetworkEvent::MessageReceived(_)),
        "{event:?}"
    );
}
