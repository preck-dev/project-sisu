/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::io::{Read, Write};
use std::net::{IpAddr, TcpListener};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use bytes::Bytes;
use content_security_policy::Destination;
use http::{HeaderMap, Method, header};
use http_body_util::combinators::BoxBody;
use hyper::body::Incoming;
use hyper::{Request as HyperRequest, Response as HyperResponse};
use ipc_channel::ipc;
use net::async_runtime::spawn_task;
use net::connector::CACertificates;
use net::protocols::ProtocolRegistry;
use net::resource_thread::{AuthCache, AuthCacheEntry, new_core_resource_thread};
use net::test::parse_hostsfile;
use net::test_util::{Server, make_body, make_frame_body, make_server, make_ssl_server};
use net_traits::CoreResourceMsg::{self, Fetch};
use net_traits::blob_url_store::{BlobBuf, BlobResolver, UrlWithBlobClaim};
use net_traits::filemanager_thread::{FileManagerThreadMsg, GetTokenForFileReply, RelativePos};
use net_traits::request::{
    BackpressureMode, BodySource, CredentialsMode, RedirectMode, Referrer, RequestBody,
    RequestBuilder, RequestId, RequestMode,
};
use net_traits::response::ResponseInit;
use net_traits::third_party::{self, Above};
use net_traits::{
    BlobTokenRefreshRequest, CookieOperationId, CookieSource, CoreResourceThread, FetchChannels,
    FetchResponseMsg, NetworkError, ResourceThreads,
};
use profile_traits::mem::ProfilerChan as MemProfilerChan;
use profile_traits::time::ProfilerChan;
use servo_base::generic_channel::{self, GenericCallback};
use servo_base::id::{
    HistoryStateId, Index, PipelineId, PipelineNamespace, PipelineNamespaceId, TEST_PIPELINE_ID,
};
use servo_config::prefs::Preferences;
use servo_url::ServoUrl;
use tempfile::TempDir;
use uuid::Uuid;

use crate::create_generic_embedder_proxy;

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

#[test]
fn test_exit() {
    let (tx, _rx) = generic_channel::channel().unwrap();
    let (mtx, _mrx) = generic_channel::channel().unwrap();
    let (sender, receiver) = generic_channel::oneshot().unwrap();
    let temporary_directory = TempDir::new().unwrap();
    let (resource_thread, _private_resource_thread) = new_core_resource_thread(
        None,
        ProfilerChan(Some(tx)),
        MemProfilerChan(mtx),
        create_generic_embedder_proxy(),
        temporary_directory.path().to_owned(),
        temporary_directory.path().to_owned(),
        CACertificates::Default,
        false, /* ignore_certificate_errors */
        std::sync::Arc::new(ProtocolRegistry::default()),
    );
    resource_thread.send(CoreResourceMsg::Exit(sender)).unwrap();
    receiver.recv().unwrap();
    // Workaround for https://github.com/servo/servo/issues/32912
    #[cfg(windows)]
    std::thread::sleep(std::time::Duration::from_millis(100));
}

/// With several processes, the state that a page stores and the constellation's deletion of it
/// come by different channels, in either order.
#[test]
fn test_a_deleted_history_state_is_not_stored_again() {
    let (tx, _rx) = generic_channel::channel().unwrap();
    let (mtx, _mrx) = generic_channel::channel().unwrap();
    let temporary_directory = TempDir::new().unwrap();
    let (resource_thread, _private_resource_thread) = new_core_resource_thread(
        None,
        ProfilerChan(Some(tx)),
        MemProfilerChan(mtx),
        create_generic_embedder_proxy(),
        temporary_directory.path().to_owned(),
        temporary_directory.path().to_owned(),
        CACertificates::Default,
        false, /* ignore_certificate_errors */
        std::sync::Arc::new(ProtocolRegistry::default()),
    );
    let send = |message| resource_thread.send(message).unwrap();
    // Returns once the answer says that the state was taken, as a page waits for it.
    let set = |id| {
        let (sender, receiver) = generic_channel::channel().unwrap();
        send(CoreResourceMsg::SetHistoryState(id, vec![1, 2, 3], sender));
        receiver.recv().unwrap()
    };
    let remove = |id| send(CoreResourceMsg::RemoveHistoryStates(vec![id]));
    let get = |id| {
        let (sender, receiver) = generic_channel::channel().unwrap();
        send(CoreResourceMsg::GetHistoryState(id, sender));
        receiver.recv().unwrap()
    };

    PipelineNamespace::install(PipelineNamespaceId(1));
    let (stored_first, deleted_first) = (HistoryStateId::new(), HistoryStateId::new());
    set(stored_first);
    assert_eq!(get(stored_first), Some(vec![1, 2, 3]));
    remove(stored_first);
    set(stored_first);
    assert_eq!(get(stored_first), None);
    remove(deleted_first);
    set(deleted_first);
    assert_eq!(get(deleted_first), None);

    let (sender, receiver) = generic_channel::oneshot().unwrap();
    send(CoreResourceMsg::Exit(sender));
    receiver.recv().unwrap();
    // Workaround for https://github.com/servo/servo/issues/32912
    #[cfg(windows)]
    std::thread::sleep(std::time::Duration::from_millis(100));
}

#[test]
fn test_parse_hostsfile() {
    let mock_hosts_file_content = "127.0.0.1 foo.bar.com\n127.0.0.2 servo.test.server";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(2, hosts_table.len());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("foo.bar.com").unwrap());
    assert_eq!(
        ip("127.0.0.2"),
        *hosts_table.get("servo.test.server").unwrap()
    );
}

#[test]
fn test_parse_malformed_hostsfile() {
    let mock_hosts_file_content =
        "malformed file\n127.0.0.1 foo.bar.com\nservo.test.server 127.0.0.1";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(1, hosts_table.len());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("foo.bar.com").unwrap());
}

#[test]
fn test_parse_hostsfile_with_line_comment() {
    let mock_hosts_file_content =
        "# this is a line comment\n127.0.0.1 foo.bar.com\n# anothercomment";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(1, hosts_table.len());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("foo.bar.com").unwrap());
}

#[test]
fn test_parse_hostsfile_with_end_of_line_comment() {
    let mock_hosts_file_content =
        "127.0.0.1 foo.bar.com # line ending comment\n127.0.0.2 servo.test.server #comment";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(2, hosts_table.len());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("foo.bar.com").unwrap());
    assert_eq!(
        ip("127.0.0.2"),
        *hosts_table.get("servo.test.server").unwrap()
    );
}

#[test]
fn test_parse_hostsfile_with_2_hostnames_for_1_address() {
    let mock_hosts_file_content = "127.0.0.1 foo.bar.com baz.bar.com";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(2, hosts_table.len());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("foo.bar.com").unwrap());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("baz.bar.com").unwrap());
}

#[test]
fn test_parse_hostsfile_with_4_hostnames_for_1_address() {
    let mock_hosts_file_content = "127.0.0.1 moz.foo.com moz.bar.com moz.baz.com moz.moz.com";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(4, hosts_table.len());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("moz.foo.com").unwrap());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("moz.bar.com").unwrap());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("moz.baz.com").unwrap());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("moz.moz.com").unwrap());
}

#[test]
fn test_parse_hostsfile_with_tabs_instead_spaces() {
    let mock_hosts_file_content = "127.0.0.1\tfoo.bar.com\n127.0.0.2\tservo.test.server";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(2, hosts_table.len());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("foo.bar.com").unwrap());
    assert_eq!(
        ip("127.0.0.2"),
        *hosts_table.get("servo.test.server").unwrap()
    );
}

#[test]
fn test_parse_hostsfile_with_valid_ipv4_addresses() {
    let mock_hosts_file_content =
        "255.255.255.255 foo.bar.com\n169.0.1.201 servo.test.server\n192.168.5.0 servo.foo.com";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(3, hosts_table.len());
}

#[test]
fn test_parse_hostsfile_with_invalid_ipv4_addresses() {
    let mock_hosts_file_content = "256.255.255.255 foo.bar.com\n169.0.1000.201 servo.test.server \
                                   \n192.168.5.500 servo.foo.com\n192.abc.100.2 test.servo.com";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(0, hosts_table.len());
}

#[test]
fn test_parse_hostsfile_with_valid_ipv6_addresses() {
    let mock_hosts_file_content = "2001:0db8:0000:0000:0000:ff00:0042:8329 foo.bar.com\n\
                                   2001:db8:0:0:0:ff00:42:8329 moz.foo.com\n\
                                   2001:db8::ff00:42:8329 foo.moz.com moz.moz.com\n\
                                   0000:0000:0000:0000:0000:0000:0000:0001 bar.moz.com\n\
                                   ::1 foo.bar.baz baz.foo.com\n\
                                   2001:0DB8:85A3:0042:1000:8A2E:0370:7334 baz.bar.moz\n\
                                   :: unspecified.moz.com";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(9, hosts_table.len());
}

#[test]
fn test_parse_hostsfile_with_invalid_ipv6_addresses() {
    let mock_hosts_file_content = "12001:0db8:0000:0000:0000:ff00:0042:8329 foo.bar.com\n\
                                   2001:zdb8:0:0:0:gg00:42:t329 moz.foo.com\n\
                                   2002:0DB8:85A3:0042:1000:8A2E:0370:7334/1289 baz3.bar.moz";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(0, hosts_table.len());
}

#[test]
fn test_parse_hostsfile_with_end_of_line_whitespace() {
    let mock_hosts_file_content = "127.0.0.1 foo.bar.com \n\
                                   2001:db8:0:0:0:ff00:42:8329 moz.foo.com\n \
                                   127.0.0.2 servo.test.server ";
    let hosts_table = parse_hostsfile(mock_hosts_file_content);
    assert_eq!(3, hosts_table.len());
    assert_eq!(ip("127.0.0.1"), *hosts_table.get("foo.bar.com").unwrap());
    assert_eq!(
        ip("2001:db8:0:0:0:ff00:42:8329"),
        *hosts_table.get("moz.foo.com").unwrap()
    );
    assert_eq!(
        ip("127.0.0.2"),
        *hosts_table.get("servo.test.server").unwrap()
    );
}

#[test]
fn test_backpressure_end_to_end() {
    let frames: Vec<Bytes> = vec!["foo", "bar", "baz", "qux"]
        .into_iter()
        .map(|s| Bytes::from(s))
        .collect();
    let (_server, url) =
        make_server(move |_, res| *res.body_mut() = make_frame_body(frames.clone()));
    let initial_bytes = 3 * 3;

    let (tx, _rx) = generic_channel::channel().unwrap();
    let (mtx, _mrx) = generic_channel::channel().unwrap();

    let temporary_directory = TempDir::new().unwrap();
    let temporary_directory_path = temporary_directory.path().to_path_buf();

    let (resource_thread, _private_resource_thread) = new_core_resource_thread(
        None,
        ProfilerChan(Some(tx)),
        MemProfilerChan(mtx),
        create_generic_embedder_proxy(),
        temporary_directory_path.clone(),
        temporary_directory_path,
        CACertificates::Default,
        false, /* ignore_certificate_errors */
        std::sync::Arc::new(ProtocolRegistry::default()),
    );

    let request = RequestBuilder::new(None, url.clone(), Referrer::NoReferrer)
        .method(Method::GET)
        .destination(Destination::Document)
        .origin(url.clone().origin())
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .policy_container(Default::default())
        .backpressure_mode(BackpressureMode::Controlled { initial_bytes });

    let (cbtx, cbrx) = GenericCallback::new_blocking().unwrap();
    resource_thread
        .send(Fetch(request, FetchChannels::ResponseMsg(cbtx)))
        .unwrap();

    let mut bytes_received = 0;
    let mut requesting_more_bytes = false;
    let expecting_remaining_bytes = Arc::new(AtomicBool::new(false));
    let mut resource_thread = Some(resource_thread);
    loop {
        let msg = cbrx.recv();
        match msg.unwrap() {
            FetchResponseMsg::ProcessResponseChunk(request_id, chunk) => {
                bytes_received += chunk.len();
                if requesting_more_bytes {
                    assert!(
                        expecting_remaining_bytes.load(Ordering::Acquire),
                        "Chunk arrived too early!"
                    );
                    continue;
                }
                assert!(bytes_received <= 9);
                if bytes_received != 9 {
                    continue;
                }
                requesting_more_bytes = true;
                let resource_thread = resource_thread.take().unwrap();
                let expecting_remaining_bytes = expecting_remaining_bytes.clone();
                spawn_task(async move {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    expecting_remaining_bytes.store(true, Ordering::Release);
                    resource_thread
                        .send(CoreResourceMsg::SetResponseBackpressure(
                            request_id,
                            u64::MAX,
                        ))
                        .unwrap();
                });
            },
            FetchResponseMsg::ProcessResponseEOF(_, result, _) => {
                assert_eq!(bytes_received, 12);
                assert!(result.is_ok());
                return;
            },
            _ => {},
        }
    }
}

type NetworkThreads = (CoreResourceThread, CoreResourceThread, TempDir);

/// The (public, private) network threads for a server with a certificate of its own.
pub(crate) fn network_threads_that_trust_anyone() -> (CoreResourceThread, CoreResourceThread) {
    let (public, private, _directory) = network_threads_with(true);
    (public, private)
}

/// The (public, private) network threads, and the directory that they write to.
fn network_threads() -> NetworkThreads {
    network_threads_with(false)
}

fn network_threads_with(ignore_certificate_errors: bool) -> NetworkThreads {
    network_threads_in(TempDir::new().unwrap(), ignore_certificate_errors)
}

/// The network threads that read what is in `directory`, and write to it.
fn network_threads_in(directory: TempDir, ignore_certificate_errors: bool) -> NetworkThreads {
    let (tx, _rx) = generic_channel::channel().unwrap();
    let (mtx, _mrx) = generic_channel::channel().unwrap();
    let (public, private) = new_core_resource_thread(
        None,
        ProfilerChan(Some(tx)),
        MemProfilerChan(mtx),
        create_generic_embedder_proxy(),
        directory.path().to_owned(),
        directory.path().to_owned(),
        CACertificates::Default,
        ignore_certificate_errors,
        std::sync::Arc::new(ProtocolRegistry::default()),
    );
    (public, private, directory)
}

fn example_url() -> ServoUrl {
    ServoUrl::parse("http://example.com/").unwrap()
}

fn cookies(thread: &CoreResourceThread) -> usize {
    ResourceThreads::new(thread.clone())
        .cookies_for_url(example_url(), CookieSource::HTTP)
        .len()
}

fn set_cookie(thread: &CoreResourceThread) {
    ResourceThreads::new(thread.clone()).set_cookie_for_url(
        example_url(),
        cookie::Cookie::new("kept", "private"),
        CookieSource::HTTP,
    );
}

/// Store a blob and return its id.
fn promote_blob(thread: &CoreResourceThread) -> Uuid {
    let id = Uuid::new_v4();
    let blob = BlobBuf {
        filename: None,
        type_string: "text/plain".into(),
        size: 1,
        bytes: Bytes::from_static(b"x"),
    };
    thread
        .send(CoreResourceMsg::ToFileManager(
            FileManagerThreadMsg::PromoteMemory(id, blob, true, example_url().origin(), None),
        ))
        .unwrap();
    id
}

fn blob_token(thread: &CoreResourceThread, id: Uuid) -> GetTokenForFileReply {
    let (sender, receiver) = generic_channel::channel().unwrap();
    thread
        .send(CoreResourceMsg::ToFileManager(
            FileManagerThreadMsg::GetTokenForFile(id, sender),
        ))
        .unwrap();
    receiver.recv().unwrap()
}

/// What clears the cookies of every site, or the cached files.
pub(crate) const CLEARINGS: [(&str, fn(&ResourceThreads)); 3] = [
    ("cached files", |threads| threads.clear_cache()),
    ("cookies", |threads| {
        threads.clear_cookies();
    }),
    ("cookies, not waited for", |threads| {
        threads.clear_cookies_async(CookieOperationId(1))
    }),
];

/// Whether a request sent to `thread` gets a whole answer.
fn answered(thread: &CoreResourceThread, url: &ServoUrl) -> bool {
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
        Referrer::NoReferrer,
    )
    .destination(Destination::Document)
    .origin(url.origin())
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .policy_container(Default::default());
    is_answered(thread, request)
}

/// Whether `request`, sent to `thread`, gets a whole answer.
pub(crate) fn is_answered(thread: &CoreResourceThread, request: RequestBuilder) -> bool {
    let (sender, receiver) = std::sync::mpsc::channel();
    net_traits::fetch_async(
        thread,
        request,
        None,
        Box::new(move |message| {
            if let FetchResponseMsg::ProcessResponseEOF(_, result, _) = message {
                let _ = sender.send(result.is_ok());
            }
        }),
    );
    receiver
        .recv_timeout(Duration::from_secs(20))
        .expect("the request got no answer")
}

/// End the private session of `thread`, tell it to leave, and wait until it has.
fn retire(thread: &CoreResourceThread) {
    // Sending fails if the thread has left already, on an order that was sent before.
    let _ = thread.send(CoreResourceMsg::EndPrivateSession);
    let _ = thread.send(CoreResourceMsg::RetirePrivateSession);
    let start = std::time::Instant::now();
    while thread
        .send(CoreResourceMsg::DeleteCookies(None, None))
        .is_ok()
    {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the thread still listens"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) fn exit(thread: &CoreResourceThread) {
    let (sender, receiver) = generic_channel::oneshot().unwrap();
    thread.send(CoreResourceMsg::Exit(sender)).unwrap();
    receiver.recv().unwrap();
}

fn page_server() -> (Server, ServoUrl, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let (server, url) = make_server(
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            count.fetch_add(1, Ordering::SeqCst);
            *response.body_mut() = make_body(b"page".to_vec());
        },
    );
    (server, url.url(), asked)
}

/// The thread of private pages keeps nothing once their session is over, not even what is sent
/// to it afterwards, and it leaves when it is told to (PV4).
#[test]
fn test_end_of_private_session_drops_the_private_state() {
    let (public, private, _directory) = network_threads();
    let (_server, url, asked) = page_server();
    set_cookie(&private);
    assert_eq!(cookies(&private), 1);
    assert!(answered(&private, &url), "before the end");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    let before = promote_blob(&private);
    assert!(blob_token(&private, before).token.is_some());

    private.send(CoreResourceMsg::EndPrivateSession).unwrap();
    assert_eq!(cookies(&private), 0);
    assert!(blob_token(&private, before).token.is_none());

    set_cookie(&private);
    assert_eq!(cookies(&private), 0, "a late cookie is kept");
    let late = promote_blob(&private);
    assert!(
        blob_token(&private, late).token.is_none(),
        "a late blob is kept"
    );
    assert!(!answered(&private, &url), "a late request is sent");
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    retire(&private);
    set_cookie(&public);
    assert_eq!(cookies(&public), 1);
    exit(&public);
}

/// The thread of private pages keeps its own list of the hosts that asked for encrypted
/// connections, and so does the public one (PV2).
#[test]
fn test_hosts_that_asked_for_https_are_kept_apart() {
    // As the constellation does for the page of a tab. What a host asked for itself is followed
    // only for a page that is known.
    third_party::note_page(TEST_PIPELINE_ID, Above::Nothing, false);
    for private_learns in [true, false] {
        let (public, private) = network_threads_that_trust_anyone();
        let (learns, other) = if private_learns {
            (&private, &public)
        } else {
            (&public, &private)
        };
        let (server, url) = make_ssl_server(
            |_: HyperRequest<Incoming>,
             response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                response.headers_mut().insert(
                    header::STRICT_TRANSPORT_SECURITY,
                    header::HeaderValue::from_static("max-age=31536000"),
                );
                // The server has one connection at a time: the other kind's request would
                // wait behind one that is kept open.
                response.headers_mut().insert(
                    header::CONNECTION,
                    header::HeaderValue::from_static("close"),
                );
                *response.body_mut() = make_body(b"page".to_vec());
            },
        );
        // The address is an `http` one, and the server speaks TLS alone: a request for it
        // gets an answer only if the list has the host, and it goes as `https`.
        let plain = url.url();
        let mut encrypted = plain.clone();
        encrypted.as_mut_url().set_scheme("https").unwrap();

        assert!(!answered(learns, &plain), "before the server asked");
        assert!(answered(learns, &encrypted));
        assert!(answered(learns, &plain), "the host is listed");
        assert!(
            !answered(other, &plain),
            "the other kind must not have the list"
        );

        let _ = server.close();
        retire(&private);
        exit(&public);
    }
}

/// Clearing one site forgets that its hosts asked for encrypted connections, and not that those of
/// another one did, in ordinary and in private windows.
#[test]
fn test_clearing_a_site_forgets_that_it_asked_for_https() {
    let (public, private) = network_threads_that_trust_anyone();
    for (thread, is_private) in [(&public, false), (&private, true)] {
        third_party::note_page(TEST_PIPELINE_ID, Above::Nothing, is_private);
        let (server, url) = make_ssl_server(
            |_: HyperRequest<Incoming>,
             response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                for (name, value) in [
                    (header::STRICT_TRANSPORT_SECURITY, "max-age=31536000"),
                    // The server has one connection at a time.
                    (header::CONNECTION, "close"),
                ] {
                    response
                        .headers_mut()
                        .insert(name, header::HeaderValue::from_static(value));
                }
                *response.body_mut() = make_body(b"page".to_vec());
            },
        );
        // The server speaks TLS alone, so the `http` address is answered only if the list has
        // its host.
        let plain = url.url();
        let mut encrypted = plain.clone();
        encrypted.as_mut_url().set_scheme("https").unwrap();
        let threads = ResourceThreads::new(thread.clone());

        assert!(answered(thread, &encrypted));
        threads.clear_cookies_for_sites(&["other.test"]);
        assert!(answered(thread, &plain), "private: {is_private}");
        threads.clear_cookies_for_sites(&["other.test", "localhost"]);
        assert!(!answered(thread, &plain), "private: {is_private}");
        let _ = server.close();
    }
    exit(&public);
}

fn sign_in() -> AuthCacheEntry {
    AuthCacheEntry {
        user_name: "username".to_owned(),
        password: "test".to_owned(),
    }
}

/// The passwords for every server of a cleared site go, by either scheme and at any port, and none
/// of another site.
#[test]
fn test_clearing_sites_forgets_the_passwords_for_their_servers() {
    let mut passwords = AuthCache::default();
    for origin in [
        "https://a.com",
        "http://a.com",
        "https://www.a.com:8443",
        "http://127.0.0.1:8000",
        "http://127.0.0.2:8000",
        "https://nota.com",
    ] {
        passwords.entries.insert(origin.to_owned(), sign_in());
    }
    passwords.clear_sites(&["a.com".to_owned(), "127.0.0.1".to_owned()]);
    let mut left: Vec<_> = passwords.entries.keys().map(String::as_str).collect();
    left.sort_unstable();
    assert_eq!(left, ["http://127.0.0.2:8000", "https://nota.com"]);
}

/// A server is told the password for it until its site is cleared, or the cookies of every site
/// are. Clearing another site or the cached files leaves it.
#[test]
fn test_clearing_forgets_the_passwords_of_sign_ins() {
    let of_sites: [(&str, fn(&ResourceThreads)); 2] = [
        ("the site", |threads| {
            threads.clear_cookies_for_sites(&["other.test", "localhost"]);
        }),
        ("another site", |threads| {
            threads.clear_cookies_for_sites(&["other.test"]);
        }),
    ];
    for (name, clear) in CLEARINGS.into_iter().chain(of_sites) {
        let told = Arc::new(AtomicUsize::new(0));
        let count = told.clone();
        let (server, url) = make_server(
            move |request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                if request.headers().contains_key(header::AUTHORIZATION) {
                    count.fetch_add(1, Ordering::SeqCst);
                }
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    header::HeaderValue::from_static("no-store"),
                );
                *response.body_mut() = make_body(b"page".to_vec());
            },
        );
        let url = url.url();

        // The thread of ordinary pages reads the passwords in its folder when it starts.
        let directory = TempDir::new().unwrap();
        let mut passwords = AuthCache::default();
        passwords
            .entries
            .insert(url.origin().ascii_serialization().into_owned(), sign_in());
        servo_base::write_json_to_file(&passwords, directory.path(), "auth_cache.json");
        let (public, _private, _directory) = network_threads_in(directory, false);

        third_party::note_page(TEST_PIPELINE_ID, Above::Nothing, false);
        let visit = || {
            let request = RequestBuilder::new(
                None,
                UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
                Referrer::NoReferrer,
            )
            .destination(Destination::Document)
            .credentials_mode(CredentialsMode::Include)
            .origin(url.origin())
            .pipeline_id(Some(TEST_PIPELINE_ID))
            .policy_container(Default::default());
            assert!(is_answered(&public, request), "{name}");
        };
        visit();
        assert_eq!(told.load(Ordering::SeqCst), 1, "{name}");
        clear(&ResourceThreads::new(public.clone()));
        visit();
        let stays = ["cached files", "another site"].contains(&name);
        assert_eq!(
            told.load(Ordering::SeqCst),
            1 + usize::from(stays),
            "{name}"
        );

        exit(&public);
        let _ = server.close();
    }
}

/// A token of a blob that went with its session is asked for again: the one who asks gets a
/// token that is no good, and the thread goes on.
#[test]
fn test_blob_token_refresh_after_the_end_of_a_private_session() {
    let (public, private, _directory) = network_threads();
    let id = promote_blob(&private);
    let reply = blob_token(&private, id);
    assert!(reply.token.is_some());
    private.send(CoreResourceMsg::EndPrivateSession).unwrap();

    let (sender, receiver) = generic_channel::channel().unwrap();
    reply
        .refresh_sender
        .send(CoreResourceMsg::RefreshTokenForFile(
            BlobTokenRefreshRequest {
                blob_id: id,
                new_token_sender: sender,
            },
        ))
        .unwrap();
    assert!(receiver.recv().is_ok());
    assert_eq!(cookies(&private), 0, "the thread is gone");
    exit(&public);
}

/// A claim on a blob can be passed on after the thread of its session has left.
#[test]
fn test_blob_claim_passed_on_after_the_thread_of_its_session_left() {
    let (public, private, _directory) = network_threads();
    let id = promote_blob(&private);
    let url = ServoUrl::parse(&format!("blob:http://example.com/{id}")).unwrap();
    let threads = ResourceThreads::new(private.clone());
    let guard = BlobResolver {
        origin: example_url().origin(),
        resource_threads: &threads,
    }
    .acquire_blob_token_for(&url);
    assert!(guard.is_some());
    retire(&private);
    let _transfer = UrlWithBlobClaim::new(url, guard).into_transfer();
    exit(&public);
}

/// Every call that waits for an answer returns, with nothing, when the thread of its session
/// has left or leaves before it reads the question.
#[test]
fn test_calls_to_a_network_thread_that_leaves_return_nothing() {
    let calls: [fn(&ResourceThreads); 8] = [
        |threads| assert!(threads.cookies().is_empty()),
        |threads| assert!(threads.cache_entries().is_empty()),
        |threads| {
            let cookies = threads.cookies_for_url(example_url(), CookieSource::HTTP);
            assert!(cookies.is_empty());
        },
        |threads| threads.clear_cache(),
        |threads| {
            threads.clear_cookies();
        },
        |threads| {
            threads.clear_session_cookies();
        },
        |threads| {
            threads.clear_cookies_for_sites(&["example.com"]);
        },
        |threads| {
            let cookie = cookie::Cookie::new("late", "private");
            threads.set_cookie_for_url_sync(example_url(), cookie, CookieSource::HTTP);
        },
    ];
    for call in calls {
        // Asked while it leaves: the question waits behind the order to leave, or comes after.
        let (public, private, _directory) = network_threads();
        private.send(CoreResourceMsg::EndPrivateSession).unwrap();
        private.send(CoreResourceMsg::RetirePrivateSession).unwrap();
        call(&ResourceThreads::new(private.clone()));
        // Asked after it has left.
        retire(&private);
        call(&ResourceThreads::new(private));
        exit(&public);
    }
}

/// The calls that a worker's script waits for on a blob give an error when the network thread
/// has left, or leaves before it reads the question (#1141).
#[test]
fn test_blob_calls_to_a_network_thread_that_leaves_fail() {
    let origin = example_url().origin();
    let (time_sender, _time_receiver) = generic_channel::channel().unwrap();
    let profiler = || ProfilerChan(Some(time_sender.clone()));
    let slice = |threads: &ResourceThreads, id| {
        threads.add_sliced_blob_url_entry(
            id,
            RelativePos::full_range(),
            String::new(),
            origin.clone(),
            None,
            profiler(),
        )
    };

    // What the calls give while the thread is there.
    let (public, private, _directory) = network_threads();
    let id = promote_blob(&private);
    let threads = ResourceThreads::new(private.clone());
    assert!(threads.activate_blob_url(id, origin.clone(), None, profiler()));
    assert_eq!(
        threads.read_blob_file(id, origin.clone(), profiler()),
        Ok(b"x".to_vec())
    );
    assert!(slice(&threads, id).is_some());
    threads.revoke_blob_url(id, origin.clone(), None, profiler());

    let calls: [&dyn Fn(&ResourceThreads); 4] = [
        &|threads| assert!(!threads.activate_blob_url(id, origin.clone(), None, profiler())),
        &|threads| {
            let bytes = threads.read_blob_file(id, origin.clone(), profiler());
            assert_eq!(bytes, Err(()));
        },
        &|threads| assert_eq!(slice(threads, id), None),
        &|threads| threads.revoke_blob_url(id, origin.clone(), None, profiler()),
    ];
    exit(&public);
    retire(&private);
    for call in calls {
        // Asked while it leaves: the question waits behind the order to leave, or comes after.
        let (public, private, _directory) = network_threads();
        private.send(CoreResourceMsg::EndPrivateSession).unwrap();
        private.send(CoreResourceMsg::RetirePrivateSession).unwrap();
        call(&ResourceThreads::new(private.clone()));
        // Asked after it has left.
        retire(&private);
        call(&ResourceThreads::new(private));
        exit(&public);
    }
}

/// A request to a network thread that has left fails, and the requests to other threads go on.
#[test]
fn test_request_to_a_network_thread_that_has_left() {
    let (public, private, _directory) = network_threads();
    let (_server, url, _asked) = page_server();
    retire(&private);
    assert!(!answered(&private, &url));
    assert!(answered(&public, &url));
    exit(&public);
}

/// What a page that is gone still asks for is cancelled at once, such as the next source of a
/// web font after the first one was cancelled with the page (#743).
#[test]
fn test_a_web_font_asked_for_after_its_page_is_gone_is_cancelled() {
    // Takes connections into its backlog and never answers.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = ServoUrl::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();

    let (time_sender, _time_receiver) = generic_channel::channel().unwrap();
    let (memory_sender, _memory_receiver) = generic_channel::channel().unwrap();
    let directory = TempDir::new().unwrap();
    let (thread, _private_thread) = new_core_resource_thread(
        None,
        ProfilerChan(Some(time_sender)),
        MemProfilerChan(memory_sender),
        create_generic_embedder_proxy(),
        directory.path().to_owned(),
        directory.path().to_owned(),
        CACertificates::Default,
        false, /* ignore_certificate_errors */
        Arc::new(ProtocolRegistry::default()),
    );
    thread
        .send(CoreResourceMsg::ForgetPreloadsOfPage(TEST_PIPELINE_ID))
        .unwrap();

    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
        Referrer::NoReferrer,
    )
    .destination(Destination::Font)
    .origin(url.origin())
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .policy_container(Default::default());
    let (sender, receiver) = std::sync::mpsc::channel();
    let callback = GenericCallback::new(move |message| {
        if let Ok(FetchResponseMsg::ProcessResponseEOF(_, result, _)) = message {
            let _ = sender.send(result);
        }
    })
    .unwrap();
    thread
        .send(Fetch(request, FetchChannels::ResponseMsg(callback)))
        .unwrap();

    let result = receiver
        .recv_timeout(Duration::from_secs(30))
        .expect("the request was not cancelled");
    assert!(result.is_err(), "{result:?}");
}

/// A server for one request: it takes the request, sends `answer` and then says nothing more.
/// The receiver gets a message when the request is there, and one when the client has closed
/// the connection.
fn make_silent_server(answer: &'static str) -> (ServoUrl, Receiver<()>, Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = ServoUrl::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let (arrived_sender, arrived) = channel();
    let (closed_sender, closed) = channel();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0; 4096];
        assert!(stream.read(&mut buffer).unwrap() > 0);
        stream.write_all(answer.as_bytes()).unwrap();
        let _ = arrived_sender.send(());
        while matches!(stream.read(&mut buffer), Ok(read) if read > 0) {}
        let _ = closed_sender.send(());
    });
    (url, arrived, closed)
}

/// A server that answers a request for `/answer` and says nothing to any other. The receiver
/// gets a message for each request that is not answered.
fn make_server_of_many_requests() -> (ServoUrl, Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = ServoUrl::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let (arrived_sender, arrived) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let arrived = arrived_sender.clone();
            thread::spawn(move || {
                let mut buffer = [0; 4096];
                let Ok(read @ 1..) = stream.read(&mut buffer) else {
                    return;
                };
                if buffer[..read].starts_with(b"POST /answer ") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                } else {
                    let _ = arrived.send(());
                }
                while matches!(stream.read(&mut buffer), Ok(read) if read > 0) {}
            });
        }
    });
    (url, arrived)
}

/// Sends a `keepalive` request of [`TEST_PIPELINE_ID`] with a body of `length` bytes to `path`.
/// With `redirected`, it is a navigation that follows a redirect to there, as `FetchRedirect`
/// sends it. The receiver gets the result when the request ends.
fn send_keepalive(
    thread: &CoreResourceThread,
    url: &ServoUrl,
    path: &str,
    id: RequestId,
    length: usize,
    redirected: bool,
) -> Receiver<Result<(), NetworkError>> {
    // A body that came with the request: it needs no writer.
    let (writer, _) = ipc::channel().unwrap();
    let body = RequestBody::new(writer, BodySource::Object, Some(length));
    body.keep(&vec![b'x'; length]);
    let target = url.join(path).unwrap();
    let first = if redirected {
        url.join("/from").unwrap()
    } else {
        target.clone()
    };
    let mut request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::new(first.clone(), None),
        Referrer::NoReferrer,
    )
    .method(Method::POST)
    .body(Some(body))
    .origin(url.origin())
    .pipeline_id(Some(TEST_PIPELINE_ID))
    .policy_container(Default::default());
    request.id = id;
    request.keep_alive = true;
    let (sender, ended) = channel();
    let callback = GenericCallback::new(move |response| {
        if let Ok(FetchResponseMsg::ProcessResponseEOF(_, result, _)) = response {
            let _ = sender.send(result);
        }
    })
    .unwrap();
    let message = if redirected {
        let request = request
            .destination(Destination::Document)
            .mode(RequestMode::Navigate)
            .redirect_mode(RedirectMode::Manual);
        // The redirect is followed by the `Location` header, not by `location_url`.
        let mut headers = HeaderMap::new();
        headers.insert(header::LOCATION, target.as_str().parse().unwrap());
        let answer = ResponseInit {
            url: first,
            headers,
            status_code: 307,
            referrer: None,
            location_url: Some(Ok(target)),
        };
        CoreResourceMsg::FetchRedirect(request, answer, callback)
    } else {
        Fetch(request, FetchChannels::ResponseMsg(callback))
    };
    thread.send(message).unwrap();
    ended
}

/// The number of a request is the page's process's to write. Requests that have the same one
/// are each added up (the standard's 64 KiB, step 8.10 of HTTP-network-or-cache fetch).
#[test]
fn keepalive_requests_with_the_same_number_are_each_added_up() {
    const LIMIT: usize = 64 * 1024;
    let (url, arrived) = make_server_of_many_requests();
    let (time_sender, _time_receiver) = generic_channel::channel().unwrap();
    let (memory_sender, _memory_receiver) = generic_channel::channel().unwrap();
    let directory = TempDir::new().unwrap();
    let (thread, _private_thread) = new_core_resource_thread(
        None,
        ProfilerChan(Some(time_sender)),
        MemProfilerChan(memory_sender),
        create_generic_embedder_proxy(),
        directory.path().to_owned(),
        directory.path().to_owned(),
        CACertificates::Default,
        false, /* ignore_certificate_errors */
        Arc::new(ProtocolRegistry::default()),
    );
    let send = |path: &str, id: RequestId, length: usize| {
        send_keepalive(&thread, &url, path, id, length, false)
    };
    let wait = Duration::from_secs(10);
    let too_many = |ended: Receiver<Result<(), NetworkError>>, what: &str| {
        let result = ended.recv_timeout(wait).expect(what);
        assert!(
            matches!(result, Err(NetworkError::TooManyInFlightKeepAliveRequests)),
            "{what}: {result:?}"
        );
    };
    let one = RequestId::default();

    // Up to the limit, under one number.
    let _first = send("/waits", one, LIMIT / 2);
    arrived.recv_timeout(wait).unwrap();
    let _second = send("/waits", one, LIMIT / 2);
    arrived.recv_timeout(wait).expect("at the limit");
    too_many(send("/waits", one, 1), "one byte over, the same number");
    too_many(
        send("/waits", RequestId::default(), 1),
        "one byte over, another number",
    );

    // One that ends takes only its own bytes with it.
    let ended = send("/answer", one, 0);
    assert!(ended.recv_timeout(wait).unwrap().is_ok());
    // Its record goes after its answer.
    thread::sleep(Duration::from_secs(1));
    too_many(
        send("/waits", RequestId::default(), 1),
        "after another with the same number ended",
    );
}

/// A request that follows a redirect that the page's process was told of is added up like any
/// other while it is under way, also when it is not a subresource request.
#[test]
fn a_followed_redirect_of_a_keepalive_request_is_added_up() {
    const LIMIT: usize = 64 * 1024;
    let (url, arrived) = make_server_of_many_requests();
    let (time_sender, _time_receiver) = generic_channel::channel().unwrap();
    let (memory_sender, _memory_receiver) = generic_channel::channel().unwrap();
    let directory = TempDir::new().unwrap();
    let (thread, _private_thread) = new_core_resource_thread(
        None,
        ProfilerChan(Some(time_sender)),
        MemProfilerChan(memory_sender),
        create_generic_embedder_proxy(),
        directory.path().to_owned(),
        directory.path().to_owned(),
        CACertificates::Default,
        false, /* ignore_certificate_errors */
        Arc::new(ProtocolRegistry::default()),
    );
    let send = |path: &str, length: usize, redirected: bool| {
        send_keepalive(
            &thread,
            &url,
            path,
            RequestId::default(),
            length,
            redirected,
        )
    };
    let wait = Duration::from_secs(10);

    // One that ends leaves nothing behind.
    let ended = send("/answer", LIMIT, true);
    assert!(ended.recv_timeout(wait).unwrap().is_ok());
    // Its record goes after its answer.
    thread::sleep(Duration::from_secs(1));

    let _waits = send("/waits", LIMIT, true);
    arrived.recv_timeout(wait).expect("at the limit");
    let result = send("/waits", 1, false)
        .recv_timeout(wait)
        .expect("one byte over");
    assert!(
        matches!(result, Err(NetworkError::TooManyInFlightKeepAliveRequests)),
        "{result:?}"
    );
}

/// What a `keepalive` request does when its page goes, with a time limit of one second.
/// `gone_first` is for a request that reaches the network after the news of its page, and
/// `others_after` pages go between that news and the request.
fn check_keepalive_time_limit(answer: &'static str, gone_first: bool, others_after: u32) {
    servo_config::prefs::set(Preferences {
        network_keepalive_time_after_page_ms: 1000,
        ..Default::default()
    });
    let (url, arrived, closed) = make_silent_server(answer);
    let (tx, _rx) = generic_channel::channel().unwrap();
    let (mtx, _mrx) = generic_channel::channel().unwrap();
    let temporary_directory = TempDir::new().unwrap();
    let temporary_directory_path = temporary_directory.path().to_path_buf();
    let (resource_thread, _private_resource_thread) = new_core_resource_thread(
        None,
        ProfilerChan(Some(tx)),
        MemProfilerChan(mtx),
        create_generic_embedder_proxy(),
        temporary_directory_path.clone(),
        temporary_directory_path,
        CACertificates::Default,
        false, /* ignore_certificate_errors */
        std::sync::Arc::new(ProtocolRegistry::default()),
    );
    let page_goes = || {
        resource_thread
            .send(CoreResourceMsg::ForgetPreloadsOfPage(TEST_PIPELINE_ID))
            .unwrap()
    };
    let request_url = UrlWithBlobClaim::new(url.clone(), None);
    let mut request = RequestBuilder::new(None, request_url, Referrer::NoReferrer)
        .method(Method::GET)
        .origin(url.clone().origin())
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .policy_container(Default::default());
    request.keep_alive = true;

    if gone_first {
        page_goes();
    }
    for index in 1..=others_after {
        let other = PipelineId {
            namespace_id: PipelineNamespaceId(77),
            index: Index::new(index).unwrap(),
        };
        resource_thread
            .send(CoreResourceMsg::ForgetPreloadsOfPage(other))
            .unwrap();
    }
    // The test reads the answers only at the end. A callback that waited for it (`new_blocking`
    // does, from the second answer on) would hold up the thread that closes the connection.
    let (response_sender, responses) = channel();
    let callback = GenericCallback::new(move |response| {
        let _ = response_sender.send(response.unwrap());
    })
    .unwrap();
    resource_thread
        .send(Fetch(request, FetchChannels::ResponseMsg(callback)))
        .unwrap();
    arrived.recv_timeout(Duration::from_secs(10)).unwrap();
    if !gone_first {
        // While its page is there, the request has no time limit.
        assert!(closed.recv_timeout(Duration::from_secs(2)).is_err());
        page_goes();
    }
    // It goes on without the page for a while, and then it is ended.
    assert!(closed.recv_timeout(Duration::from_millis(300)).is_err());
    closed.recv_timeout(Duration::from_secs(10)).unwrap();
    // Whoever still listens, such as a shared worker, is told that the fetch is over.
    loop {
        let response = responses.recv_timeout(Duration::from_secs(10)).unwrap();
        if let FetchResponseMsg::ProcessResponseEOF(..) = response {
            break;
        }
    }
}

#[test]
fn keepalive_request_waiting_for_its_answer_has_a_time_limit_without_its_page() {
    check_keepalive_time_limit("", false, 0);
}

#[test]
fn keepalive_request_waiting_for_the_rest_of_the_body_has_a_time_limit_without_its_page() {
    check_keepalive_time_limit(
        "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nstart",
        false,
        0,
    );
}

#[test]
fn keepalive_request_that_arrives_after_its_page_has_gone_has_a_time_limit() {
    check_keepalive_time_limit("", true, 0);
}

#[test]
fn keepalive_request_of_a_page_that_went_before_many_others_has_a_time_limit() {
    // More pages than the network used to remember.
    check_keepalive_time_limit("", true, 1025);
}
