/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The websocket handler has three main responsibilities:
//! 1) initiate the initial HTTP connection and process the response
//! 2) ensure any DOM requests for sending/closing are propagated to the network
//! 3) transmit any incoming messages/closing to the DOM
//!
//! In order to accomplish this, the handler uses a long-running loop that selects
//! over events from the network and events from the DOM, using async/await to avoid
//! the need for a dedicated thread per websocket.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_tungstenite::WebSocketStream;
use async_tungstenite::tokio::{ClientStream, client_async_tls_with_connector_and_config};
use futures::future::Either;
use futures::stream::StreamExt;
use headers::{
    Authorization, Connection, HeaderMapExt, SecWebsocketKey, SecWebsocketVersion, Upgrade,
};
use http::HeaderMap;
use http::header::{self, HeaderName, HeaderValue};
use log::{debug, trace, warn};
use net_traits::pub_domains::is_address_of_sites;
use net_traits::request::{RequestBuilder, RequestMode, UnreadableReport};
use net_traits::third_party::NetworkPartition;
use net_traits::{CookieSource, MessageData, WebSocketDomAction, WebSocketNetworkEvent};
use profile_traits::generic_callback::GenericCallback as ProfileGenericCallback;
use servo_base::generic_channel::CallbackSetter;
use servo_config::pref;
use servo_url::ServoUrl;
use tokio::select;
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_rustls::TlsConnector;
use tungstenite::error::{Error, ProtocolError, UrlError};
use tungstenite::handshake::client::Response;
use tungstenite::protocol::CloseFrame;
use tungstenite::{ClientRequestBuilder, Message};

use crate::async_runtime::spawn_task;
use crate::clearings::{Kept, Moment};
use crate::connections::{ASKER, Asker, Counted};
use crate::connector::{Road, TlsConfig, within_setup_limit};
use crate::cookie::ServoCookie;
use crate::door::{Door, Guarded};
use crate::fetch::methods::CancellationListener;
use crate::http_loader::{HttpState, may_use_cookies};

/// Create a Request object for the initial HTTP request.
/// This request contains `Origin`, `Sec-WebSocket-Protocol`, `Authorization`,
/// and `Cookie` headers as appropriate.
/// Returns an error if any header values are invalid or tungstenite cannot create
/// the desired request.
pub fn create_handshake_request(
    request: RequestBuilder,
    http_state: Arc<HttpState>,
) -> Result<net_traits::request::Request, Error> {
    let origin = request.url.origin();

    let mut headers = HeaderMap::new();
    headers.insert(
        "Origin",
        HeaderValue::from_str(request.url.origin().ascii_serialization().as_ref())?,
    );

    let host = format!(
        "{}",
        origin
            .host()
            .ok_or_else(|| Error::Url(UrlError::NoHostName))?
    );
    headers.insert("Host", HeaderValue::from_str(&host)?);

    // https://websockets.spec.whatwg.org/#concept-websocket-establish
    // 3. Append (`Upgrade`, `websocket`) to request’s header list.
    headers.typed_insert(Upgrade::websocket());

    // 4. Append (`Connection`, `Upgrade`) to request’s header list.
    headers.typed_insert(Connection::upgrade());

    // 5. Let keyValue be a nonce consisting of a randomly selected 16-byte value that has been
    // forgiving-base64-encoded and isomorphic encoded.
    let mut nonce: [u8; 16] = [0; 16];
    rand::fill(&mut nonce);
    let sec_websocket_key_header: SecWebsocketKey = nonce.into();

    // 6. Append (`Sec-WebSocket-Key`, keyValue) to request’s header list.
    headers.typed_insert(sec_websocket_key_header);

    // 7. Append (`Sec-WebSocket-Version`, `13`) to request’s header list.
    headers.typed_insert(SecWebsocketVersion::V13);

    // 8. For each protocol in protocols, combine (`Sec-WebSocket-Protocol`, protocol) in request’s
    // header list.
    let protocols = match request.mode {
        RequestMode::WebSocket {
            ref protocols,
            original_url: _,
        } => protocols,
        _ => unreachable!("How did we get here?"),
    };
    if !protocols.is_empty() {
        let protocols = protocols.join(",");
        headers.insert("Sec-WebSocket-Protocol", HeaderValue::from_str(&protocols)?);
    }

    let mut request = request.headers(headers).build();
    let url = request.url();
    if may_use_cookies(&request, &url, http_state.is_private) {
        if url.password().is_some() || url.username() != "" {
            request.headers.typed_insert(Authorization::basic(
                url.username(),
                url.password().unwrap_or(""),
            ));
        }
        let mut cookie_jar = http_state.cookie_jar.write();
        cookie_jar.remove_expired_cookies_for_url(&url);
        if let Some(cookie_list) = cookie_jar.cookies_for_url(&url, CookieSource::HTTP) {
            request
                .headers
                .insert("Cookie", HeaderValue::from_str(&cookie_list)?);
        }
    }
    Ok(request)
}

/// Process an HTTP response resulting from a WS handshake.
/// This ensures that any `Cookie` or HSTS headers are recognized.
/// Returns an error if the protocol selected by the handshake doesn't
/// match the list of provided protocols in the original request.
fn process_ws_response(
    http_state: &HttpState,
    response: &Response,
    resource_url: &ServoUrl,
    protocols: &[String],
    takes_cookies: bool,
    partition: &NetworkPartition,
    began: Moment,
) -> Result<Option<String>, Error> {
    trace!("processing websocket http response for {}", resource_url);
    let mut protocol_in_use = None;
    if let Some(protocol_name) = response.headers().get("Sec-WebSocket-Protocol") {
        let protocol_name = protocol_name.to_str().unwrap_or("");
        if !protocols.is_empty() && !protocols.iter().any(|p| protocol_name == (*p)) {
            return Err(Error::Protocol(ProtocolError::InvalidHeader(Box::new(
                HeaderName::from_static("sec-websocket-protocol"),
            ))));
        }
        protocol_in_use = Some(protocol_name.to_string());
    }

    // As for every other answer: nothing that was cleared since the handshake began.
    let is_of_sites = |names: &[String]| is_address_of_sites(resource_url, names);
    let store_cookies = || {
        let mut jar = http_state.cookie_jar.write();
        // TODO(eijebong): Replace thise once typed headers settled on a cookie impl
        for cookie in response.headers().get_all(header::SET_COOKIE) {
            let cookie_bytes = cookie.as_bytes();
            if !ServoCookie::is_valid_name_or_value(cookie_bytes) {
                continue;
            }
            if let Ok(s) = std::str::from_utf8(cookie_bytes) &&
                let Some(cookie) =
                    ServoCookie::from_cookie_string(s, resource_url, CookieSource::HTTP)
            {
                jar.push(cookie, resource_url, CookieSource::HTTP);
            }
        }
    };
    let clearings = http_state.clearings();
    if takes_cookies {
        clearings.unless_cleared(began, Kept::Cookies, is_of_sites, store_cookies);
    }

    clearings.unless_cleared(began, Kept::Hsts, is_of_sites, || {
        http_state.hsts_list.write().update_hsts_list_from_response(
            resource_url,
            response.headers(),
            partition,
        )
    });

    Ok(protocol_in_use)
}

#[derive(Debug)]
enum DomMsg {
    Abort,
    Send(Message),
    Close(Option<(u16, String)>),
    /// The process wrote an action that cannot be read: the connection fails.
    Fail,
}

/// Sends the page its last event, `Fail`, if this is dropped while still armed: the task that
/// serves a connection ended without having sent one, by a panic.
pub(crate) struct FailIfDropped(Option<ProfileGenericCallback<WebSocketNetworkEvent>>);

impl FailIfDropped {
    pub(crate) fn new(sender: ProfileGenericCallback<WebSocketNetworkEvent>) -> Self {
        FailIfDropped(Some(sender))
    }

    /// The task has come to its own end.
    pub(crate) fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for FailIfDropped {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(WebSocketNetworkEvent::Fail);
        }
    }
}

/// Initialize a listener for DOM actions. These are routed from the IPC channel
/// to a tokio channel that the main WS client task uses to receive them.
///
/// The listener keeps `counted`, a sender of the events, so that the WebSocket is counted as long
/// as the listener is there. The page lets go of its actions at the last event (`Close` or
/// `Fail`), so each end of a connection sends one.
fn setup_dom_listener(
    dom_action_receiver: CallbackSetter<WebSocketDomAction>,
    initiated_close: Arc<AtomicBool>,
    unreadable_report: UnreadableReport,
    counted: ProfileGenericCallback<WebSocketNetworkEvent>,
    closing: Arc<Notify>,
) -> UnboundedReceiver<DomMsg> {
    let (sender, receiver) = unbounded_channel();

    let mut failed = false;

    let group = unreadable_report.group();
    dom_action_receiver.set_callback_in_group(group, move |message| {
        let _held = &counted;
        let _end = unreadable_report.end_at_panic();
        // The process writes these, and this runs on the router, which is one thread for every
        // process: an action that cannot be read ends this WebSocket only.
        let dom_action = match message {
            Ok(dom_action) => dom_action,
            Err(error) => {
                warn!("A WebSocket action cannot be read: {error}");
                unreadable_report.tell(&error.to_string());
                failed = true;
                let _ = sender.send(DomMsg::Fail);
                return;
            },
        };
        // A `Close` or `Abort` handled now would mark the closing as ours: no `Fail` for the page.
        if failed {
            return;
        }
        trace!("handling WS DOM action: {:?}", dom_action);
        match dom_action {
            WebSocketDomAction::Abort => {
                initiated_close.store(true, Ordering::SeqCst);
                let _ = sender.send(DomMsg::Abort);
            },
            WebSocketDomAction::SendMessage(MessageData::Text(data)) => {
                if let Err(e) = sender.send(DomMsg::Send(Message::Text(data.into()))) {
                    warn!("Error sending websocket message: {:?}", e);
                }
            },
            WebSocketDomAction::SendMessage(MessageData::Binary(data)) => {
                if let Err(e) = sender.send(DomMsg::Send(Message::Binary(data.into()))) {
                    warn!("Error sending websocket message: {:?}", e);
                }
            },
            WebSocketDomAction::Close(code, reason) => {
                if initiated_close.fetch_or(true, Ordering::SeqCst) {
                    return;
                }
                // From here on, not from when the close frame is written: a server that reads
                // nothing any more holds up that write for ever.
                closing.notify_one();
                let frame = code.map(move |c| (c, reason.unwrap_or_default()));
                if let Err(e) = sender.send(DomMsg::Close(frame)) {
                    warn!("Error closing websocket: {:?}", e);
                }
            },
        }
    });

    receiver
}

/// Serve an open connection until it ends, as a task on the WS tokio runtime. A server that has
/// not answered the page's closing after `network_websocket_closing_timeout` is left.
///
/// The task holds the state that its connection was made with. A change of the proxy closes the
/// connections of the states that are still held (XP10), also those of an ended private session.
async fn run_ws_loop(
    _http_state: Arc<HttpState>,
    dom_receiver: UnboundedReceiver<DomMsg>,
    resource_event_sender: ProfileGenericCallback<WebSocketNetworkEvent>,
    stream: WebSocketStream<ClientStream<Counted<Guarded>>>,
    cancellation_listener: Arc<CancellationListener>,
    closing: Arc<Notify>,
) {
    let last_event = FailIfDropped::new(resource_event_sender.clone());
    let limit = Duration::from_secs(pref!(network_websocket_closing_timeout));
    let unanswered = async {
        closing.notified().await;
        tokio::time::sleep(limit).await;
    };
    select! {
        // The time limit goes first: a server that sends without a pause must not hide it.
        biased;
        _ = unanswered => {
            debug!("A WebSocket server has not answered the closing");
            let _ = resource_event_sender.send(WebSocketNetworkEvent::Fail);
        },
        _ = serve_connection(
            dom_receiver,
            resource_event_sender.clone(),
            stream,
            cancellation_listener,
        ) => {},
    }
    last_event.disarm();
}

/// Listen for WS events from the DOM and the network until one side
/// closes the connection or an error occurs.
async fn serve_connection(
    mut dom_receiver: UnboundedReceiver<DomMsg>,
    resource_event_sender: ProfileGenericCallback<WebSocketNetworkEvent>,
    mut stream: WebSocketStream<ClientStream<Counted<Guarded>>>,
    cancellation_listener: Arc<CancellationListener>,
) {
    // The listener is kept here: the resource thread only holds it weakly.
    let mut cancelled = Box::pin(cancellation_listener.clone().cancellation_notified());
    loop {
        // Fair between the two: a page that has much to send must still hear its server.
        let next = async {
            select! {
                dom_msg = dom_receiver.recv() => Either::Left(dom_msg),
                ws_msg = stream.next() => Either::Right(ws_msg),
            }
        };
        let next = select! {
            // The cancellation goes first: once it can be seen, nothing more is written.
            biased;
            _ = &mut cancelled => {
                let _ = resource_event_sender.send(WebSocketNetworkEvent::Fail);
                break;
            }
            next = next => next,
        };
        match next {
            Either::Left(dom_msg) => {
                trace!("processing dom msg: {:?}", dom_msg);
                let dom_msg = match dom_msg {
                    Some(msg) => msg,
                    None => break,
                };
                match dom_msg {
                    DomMsg::Abort | DomMsg::Fail => {
                        let _ = resource_event_sender.send(WebSocketNetworkEvent::Fail);
                        break;
                    },
                    DomMsg::Send(m) => {
                        #[cfg(feature = "test-util")]
                        crate::test_util::panic_if_asked(m.to_text().ok());
                        if let Err(e) = stream.send(m).await {
                            warn!("error sending websocket message: {:?}", e);
                        }
                    },
                    DomMsg::Close(frame) => {
                        if let Err(e) = stream
                            .close(frame.map(|(code, reason)| CloseFrame {
                                code: code.into(),
                                reason: reason.into(),
                            }))
                            .await
                        {
                            warn!("error closing websocket: {:?}", e);
                        }
                    },
                }
            },
            Either::Right(ws_msg) => {
                trace!("processing WS stream: {:?}", ws_msg);
                let msg = match ws_msg {
                    Some(Ok(msg)) => msg,
                    Some(Err(e)) => {
                        warn!("Error in WebSocket communication: {:?}", e);
                        let _ = resource_event_sender.send(WebSocketNetworkEvent::Fail);
                        break;
                    },
                    None => {
                        warn!("Error in WebSocket communication");
                        let _ = resource_event_sender.send(WebSocketNetworkEvent::Fail);
                        break;
                    },
                };
                match msg {
                    Message::Text(s) => {
                        let message = MessageData::Text(s.as_str().to_owned());
                        if let Err(e) = resource_event_sender
                            .send(WebSocketNetworkEvent::MessageReceived(message))
                        {
                            warn!("Error sending websocket notification: {:?}", e);
                            break;
                        }
                    },

                    Message::Binary(v) => {
                        let message = MessageData::Binary(v.to_vec());
                        if let Err(e) = resource_event_sender
                            .send(WebSocketNetworkEvent::MessageReceived(message))
                        {
                            warn!("Error sending websocket notification: {:?}", e);
                            break;
                        }
                    },

                    Message::Ping(_) | Message::Pong(_) => {},

                    Message::Close(frame) => {
                        let (reason, code) = match frame {
                            Some(frame) => (frame.reason, Some(frame.code.into())),
                            None => ("".into(), None),
                        };
                        debug!(
                            "Websocket connection closing due to ({:?}) {}",
                            code, reason
                        );
                        let _ = resource_event_sender
                            .send(WebSocketNetworkEvent::Close(code, reason.to_string()));
                        break;
                    },

                    Message::Frame(_) => {
                        warn!("Unexpected websocket frame message");
                    },
                }
            },
        }
    }
}

/// Initiate a new async WS connection. Returns an error if the connection fails
/// for any reason, or if the response isn't valid. Otherwise, the endless WS
/// listening loop will be started.
#[expect(clippy::too_many_arguments)]
pub(crate) async fn start_websocket(
    http_state: Arc<HttpState>,
    road: &Road,
    resource_event_sender: ProfileGenericCallback<WebSocketNetworkEvent>,
    protocols: &[String],
    client: &net_traits::request::Request,
    partition: &NetworkPartition,
    tls_config: TlsConfig,
    dom_action_receiver: CallbackSetter<WebSocketDomAction>,
    cancellation_listener: Arc<CancellationListener>,
    began: Moment,
) -> Result<Response, Error> {
    trace!("starting WS connection to {}", client.url());

    let initiated_close = Arc::new(AtomicBool::new(false));
    let closing = Arc::new(Notify::new());
    let mut dom_receiver = setup_dom_listener(
        dom_action_receiver,
        initiated_close.clone(),
        client.unreadable_report,
        resource_event_sender.clone(),
        closing.clone(),
    );
    #[cfg(feature = "test-util")]
    crate::test_util::panic_if_asked(protocols.first().map(String::as_str));

    let url = client.url();
    let host = url
        .host_str()
        .ok_or_else(|| Error::Url(UrlError::NoHostName))?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| Error::Url(UrlError::UnableToConnect("Unknown port".into())))?;
    // `ws:` and `wss:` arrive here as `http:` and `https:`. The port is always written out, since
    // a tunnel without one asks the proxy for 443.
    let destination: http::Uri = format!("{}://{host}:{port}/", url.scheme())
        .parse()
        .map_err(|_| Error::Url(UrlError::UnableToConnect("Unreadable address".into())))?;
    let mut door = Door::with_limits(road.proxy.clone(), road.gate.clone(), road.limits.clone());

    let admitted = Arc::new(Notify::new());
    let mut asker = Asker::of(client, partition, cancellation_listener.clone());
    asker.admitted = Some(admitted.clone());

    // Race the entire connection attempt (including DNS, TCP and TLS) against
    // cancellation, so a stalled handshake cannot retain the DOM callback.
    let connection = async {
        let socket = ASKER
            .sync_scope(asker, || door.tunnel(destination))
            .await
            .map_err(|error| Error::Io(std::io::Error::other(error)))?
            .into_inner();
        let connector = TlsConnector::from(Arc::new(tls_config));

        // TODO(pylbrecht): move request conversion to a separate function
        let mut original_url = client.original_url();
        if original_url.scheme() == "ws" && url.scheme() == "https" {
            original_url.as_mut_url().set_scheme("wss").unwrap();
        }
        let mut builder =
            ClientRequestBuilder::new(original_url.as_str().parse().expect("unable to parse URI"));
        for (key, value) in client.headers.iter() {
            builder = builder.with_header(
                key.as_str(),
                value
                    .to_str()
                    .expect("unable to convert header value to string"),
            );
        }

        client_async_tls_with_connector_and_config(builder, socket, Some(connector), None).await
    };
    let connection = within_setup_limit(road.proxy.setup_limit(), admitted, connection);
    let (stream, response) = select! {
        biased;
        // No messages can be sent while CONNECTING, so the first DOM action
        // must be Abort or Close. Dropping `connection` releases the pending socket.
        _ = dom_receiver.recv() => return Err(Error::ConnectionClosed),
        _ = cancellation_listener.clone().cancellation_notified() => {
            return Err(Error::ConnectionClosed);
        },
        result = connection => result?,
    };

    let protocol_in_use = process_ws_response(
        &http_state,
        &response,
        &url,
        protocols,
        may_use_cookies(client, &url, http_state.is_private),
        partition,
        began,
    )?;

    if !initiated_close.load(Ordering::SeqCst) {
        if resource_event_sender
            .send(WebSocketNetworkEvent::ConnectionEstablished { protocol_in_use })
            .is_err()
        {
            return Ok(response);
        }

        trace!("about to start ws loop for {}", url);
        spawn_task(run_ws_loop(
            http_state,
            dom_receiver,
            resource_event_sender,
            stream,
            cancellation_listener,
            closing,
        ));
    } else {
        trace!("client closed connection for {}, not running loop", url);
        let _ = resource_event_sender.send(WebSocketNetworkEvent::Fail);
    }
    Ok(response)
}
