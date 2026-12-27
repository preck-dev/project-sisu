// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A small web server on the local machine, for the smoke test.
//!
//! It serves the files of a directory over HTTP, so that test pages can use cookies, storage and
//! `fetch`, which `file:` pages cannot. It also serves two built-in resources that the isolation
//! test needs, and keeps a log of the requests it gets, tagged with the number of the run that
//! made them. A request with `?delay=300` in its address is answered 300 ms late. A `POST` to
//! `/upload` is answered with the body it sent (up to 1 MiB), so that a page can show that a form
//! with a file arrived whole.
//!
//! It listens on `127.0.0.1` and, where the machine has IPv6, on `::1` at the same port, because
//! the engine tries the addresses of `localhost` one after the other. With nothing at `::1`,
//! Windows spends about two seconds on the refused connection before `127.0.0.1` is tried. It
//! also listens on [`THIRD_SITE`] at that port, for the pages of a third site.

use std::fs;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::error::{Result, ResultExt};

const ISOLATION_PAGE: &str = include_str!("../tests/isolation/isolation.html");
const CACHED_SCRIPT: &str = include_str!("../tests/isolation/cached.js");
/// The page of the check that the first process refuses a `file:` request from an http page
/// (issue #95).
const FILE_REQUEST_PAGE: &str = include_str!("../tests/broker/file-request.html");
/// The page and the script of the check that the process of a shared worker is checked too
/// (issue #95).
const SHARED_WORKER_PAGE: &str = include_str!("../tests/broker/shared-worker.html");
const SHARED_WORKER_SCRIPT: &str = include_str!("../tests/broker/shared-worker.js");
/// The page, the frame and the script of the check that a shared worker's manager lets go of a
/// page that was closed (issue #400, check 37).
const SHARED_WORKER_FRAME_PAGE: &str = include_str!("../tests/broker/shared-worker-frame.html");
const SHARED_WORKER_FRAME_INNER: &str =
    include_str!("../tests/broker/shared-worker-frame-inner.html");
const SHARED_WORKER_QUIET_SCRIPT: &str = include_str!("../tests/broker/shared-worker-quiet.js");
/// The page and the script of the check that the font channel of a service worker's manager is a
/// gate of the first process (issue #1307).
const SERVICE_WORKER_PAGE: &str = include_str!("../tests/broker/service-worker.html");
const SERVICE_WORKER_SCRIPT: &str = include_str!("../tests/broker/service-worker.js");
/// The page of the check that a page's WebXR registry is a gate of the first process (issue #400,
/// check 38).
const WEBXR_PAGE: &str = include_str!("../tests/broker/webxr.html");
/// The page of the check of opaque response blocking (issue #395), and what it loads from another
/// name of this server.
const CROSS_SITE_PAGE: &str = include_str!("../tests/broker/cross-site-answers.html");
/// A page that plays a video of another site, and the video: ten seconds of white, one of the
/// web platform tests' files (`tests/wpt/tests/LICENSE.md`).
const CROSS_SITE_VIDEO_PAGE: &str = include_str!("../tests/broker/cross-site-video.html");
const CROSS_SITE_VIDEO: &[u8] = include_bytes!("../../../tests/wpt/tests/media/white.webm");
/// The address of that video.
pub const CROSS_SITE_VIDEO_PATH: &str = "/cross-site/clip.webm";
/// The same video, which the HTTP cache may keep.
pub const CROSS_SITE_CACHED_VIDEO_PATH: &str = "/cross-site/kept.webm";
/// The page of the check that a clip plays (issue #460), and the clip: green, one of the web
/// platform tests' files.
const VIDEO_PLAYS_PAGE: &str = include_str!("../tests/broker/video-plays.html");
const VIDEO_PLAYS_CLIP: &[u8] = include_bytes!("../../../tests/wpt/tests/media/2x2-green.webm");
/// The page of the check of what a page says to the constellation (issue #396), and the frame in it.
const WINDOWS_PAGE: &str = include_str!("../tests/broker/windows.html");
const WINDOWS_CHILD: &str = include_str!("../tests/broker/windows-child.html");
/// The page of the check that a frame of another site loads (issue #408), and the frame in it. The
/// frame's text holds what the server was told about the request for it.
const CROSS_SITE_FRAME_PAGE: &str = include_str!("../tests/broker/cross-site-frame.html");
const CROSS_SITE_FRAME_CHILD: &str = include_str!("../tests/broker/cross-site-frame-child.html");
/// The page of the check that four heavy frames of other sites load at once (issue #532).
const GALLERY_FRAMES_PAGE: &str = include_str!("../tests/broker/gallery-frames.html");
/// The pages of the check that a frame navigates itself (issue #843): the page, a frame around the
/// frame, and the frame, whose text holds how it was asked for.
const SELF_NAVIGATION_PAGE: &str = include_str!("../tests/broker/self-navigation.html");
const SELF_MIDDLE_PAGE: &str = include_str!("../tests/broker/self-middle.html");
const SELF_FRAME_PAGE: &str = include_str!("../tests/broker/self-frame.html");
/// The pages of the check that a frame of another site hears that it came into view (issue #711).
const UNASKED_FRAME_PAGE: &str = include_str!("../tests/broker/unasked-frame.html");
const UNASKED_FRAME_CHILD: &str = include_str!("../tests/broker/unasked-frame-child.html");
/// The pages of the check of a page that is left while its frames load (issue #659).
const LEFT_FRAMES_PAGE: &str = include_str!("../tests/broker/left-frames.html");
const LEFT_FRAME: &str = include_str!("../tests/broker/left-frame.html");
const LEFT_AWAY_PAGE: &str = include_str!("../tests/broker/left-away.html");
/// The pages of the check of the scripts of frames that arrive while their page is away (issue
/// #736).
const LEFT_SCRIPTS_PAGE: &str = include_str!("../tests/broker/left-scripts.html");
const LEFT_SCRIPTS_FRAME: &str = include_str!("../tests/broker/left-scripts-frame.html");
const LEFT_BIG_PAGE: &str = include_str!("../tests/broker/left-big.html");
/// The pages of the check of going back over a frame (issue #740).
const BACK_FRAMES_PAGE: &str = include_str!("../tests/broker/back-frames.html");
const BACK_FRAME: &str = include_str!("../tests/broker/back-frame.html");
/// The pages of the check of history in a frame (issue #832).
const FRAME_HISTORY_PAGE: &str = include_str!("../tests/broker/frame-history.html");
const HISTORY_FRAME: &str = include_str!("../tests/broker/history-frame.html");
const HISTORY_AWAY_PAGE: &str = include_str!("../tests/broker/history-away.html");
/// The addresses of `/history-once` that were answered once.
static ANSWERED_ONCE: Mutex<Vec<String>> = Mutex::new(Vec::new());
const BACK_TWO_FRAMES_PAGE: &str = include_str!("../tests/broker/back-two-frames.html");
/// The pages of the check of `frame-ancestors` below a sandboxed frame (issue #659).
const OPAQUE_TOP_PAGE: &str = include_str!("../tests/broker/opaque-top.html");
const OPAQUE_MIDDLE_PAGE: &str = include_str!("../tests/broker/opaque-middle.html");
/// The pages of the checks of the requests and the tasks of documents that go (issue #795).
const GONE_PAGES: [(&str, &str); 7] = [
    (
        "/unending.html",
        include_str!("../tests/broker/unending.html"),
    ),
    (
        "/unending-tab.html",
        include_str!("../tests/broker/unending-tab.html"),
    ),
    (
        "/unending-video.html",
        include_str!("../tests/broker/unending-video.html"),
    ),
    (
        "/unending-keepalive.html",
        include_str!("../tests/broker/unending-keepalive.html"),
    ),
    ("/flood.html", include_str!("../tests/broker/flood.html")),
    (
        "/flood-helper.html",
        include_str!("../tests/broker/flood-helper.html"),
    ),
    (
        "/flood-away.html",
        include_str!("../tests/broker/flood-away.html"),
    ),
];
/// The pages of the check that a sandbox holds after Back and after a reload (issue #925).
const SANDBOX_BACK_PAGE: &str = include_str!("../tests/broker/sandbox-back.html");
const SANDBOX_BACK_FRAME: &str = include_str!("../tests/broker/sandbox-back-frame.html");
/// The pages of the check of frames of other sites on several levels (issue #737).
const LEVELS_TOP_PAGE: &str = include_str!("../tests/broker/levels-top.html");
const LEVELS_PAGE: &str = include_str!("../tests/broker/levels.html");
/// The page of the check of two sites that hold frames of each other (issue #1260). Its frames
/// are [`LEVELS_PAGE`].
const EACH_OTHER_PAGE: &str = include_str!("../tests/broker/each-other.html");
const CROSS_SITE_SCRIPT: &str = "window.crossSiteScriptRan = true;\n";
const CROSS_SITE_STYLE: &str = "body { margin: 0; }\n";
/// A page of JSON that sets a cookie, as the page of a site that the user is logged in to would.
const CROSS_SITE_JSON: &str = "{\"name\": \"Ada\", \"balance\": 100}\n";
/// A page of plain text, which ORB would decide by parsing it as JavaScript.
const CROSS_SITE_TEXT: &str = "top\n";
/// A PNG of one pixel.
const CROSS_SITE_PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xfc, 0xcf, 0xc0, 0x50,
    0x0f, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xa9, 0x8c, 0x21, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
/// The validator of the built-in cached script. A client that kept the script from an earlier run
/// would send it back in `If-None-Match`.
const CACHED_SCRIPT_ETAG: &str = "\"preck-cached-1\"";

/// The `Last-Modified` of every file that the server serves. Real servers send one, and a content
/// process turns it into the time zone of the machine to answer `document.lastModified`, which
/// reads the time zone files; so the smoke test under the lockdown sees whether it may.
const FILE_LAST_MODIFIED: &str = "Sat, 12 Dec 2026 04:00:00 GMT";

/// The address that takes a `POST` and answers with the body that was sent.
const UPLOAD_PATH: &str = "/upload";
/// Two more addresses that take a `POST`: the server reads the body and answers with a redirect to
/// [`UPLOAD_PATH`] that keeps the method and the body (307 and 308), so that a page can show that
/// the body of a redirected request arrives again.
const REDIRECT_307_PATH: &str = "/upload-307";
const REDIRECT_308_PATH: &str = "/upload-308";

/// The status of the redirect that a `POST` to `path` is answered with, if it is one.
fn redirect_status(path: &str) -> Option<u16> {
    match path {
        REDIRECT_307_PATH => Some(307),
        REDIRECT_308_PATH => Some(308),
        _ => None,
    }
}

/// The most bytes of an upload that the server reads and sends back.
const LARGEST_UPLOAD: usize = 1024 * 1024;

/// One request the server got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// The number set with [`Server::set_run`] when the request arrived.
    pub run: usize,
    pub path: String,
    /// What stood after the `?` of the address, or nothing.
    pub query: String,
    /// Whether the server has written its whole answer. It is `false` while the answer is
    /// still being held back or written, and for good if writing it failed.
    pub answered: bool,
    /// Whether the request asked to revalidate a copy it already had (`If-None-Match` or
    /// `If-Modified-Since`). That means the client kept a copy from before.
    pub conditional: bool,
    /// Where the part that was asked for begins, for a request with `Range: bytes=START-`.
    pub part_from: Option<usize>,
}

/// A second address of this machine, for a page of a third site (`127.0.0.1` and `localhost` are
/// the first two).
pub const THIRD_SITE: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);

pub struct Server {
    address: Ipv4Addr,
    port: u16,
    hits: Arc<Mutex<Vec<Hit>>>,
    run: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    /// One thread for each address that the server listens on.
    threads: Vec<(SocketAddr, JoinHandle<()>)>,
}

/// How many connections may wait until the server accepts them. The standard library asks for
/// 128, and `gallery.html` opens 400 at once. Where the queue is full, Linux drops what a client
/// sends, and the client sends it again only after 1 s, then 2 s, 4 s and so on: the answer to
/// one of those fetches can then come later than the smoke test waits (issue #1067).
#[cfg(unix)]
const WAITING_CONNECTIONS: libc::c_int = 1024;

/// Makes the queue of a listening socket [`WAITING_CONNECTIONS`] long. The system may cap it
/// (`net.core.somaxconn` on Linux, 4096 unless it was changed).
#[cfg(unix)]
fn lengthen_queue(listener: &TcpListener) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;

    // SAFETY: `listen` on a socket that is already listening only changes the length of its
    // queue. The descriptor is open while `listener` is borrowed, and no memory is passed.
    if unsafe { libc::listen(listener.as_raw_fd(), WAITING_CONNECTIONS) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(unix))]
fn lengthen_queue(_: &TcpListener) -> io::Result<()> {
    Ok(())
}

/// Listens on a free port of `127.0.0.1` and on the same port of [`THIRD_SITE`] and of `::1`,
/// each with a queue for many connections at once. A machine without IPv6 has the first two only.
fn listen() -> io::Result<Vec<TcpListener>> {
    let listeners = bind()?;
    for listener in &listeners {
        lengthen_queue(listener)?;
    }
    Ok(listeners)
}

fn bind() -> io::Result<Vec<TcpListener>> {
    let mut taken = None;
    // The port that is free for one address may be taken for another: try other ports.
    for _ in 0..16 {
        let first = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = first.local_addr()?.port();
        let third = match TcpListener::bind((THIRD_SITE, port)) {
            Ok(third) => third,
            Err(error) => {
                taken = Some(error);
                continue;
            },
        };
        match TcpListener::bind((Ipv6Addr::LOCALHOST, port)) {
            Ok(v6) => return Ok(vec![first, third, v6]),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => taken = Some(error),
            Err(_) => return Ok(vec![first, third]),
        }
    }
    Err(taken.unwrap_or_else(|| io::ErrorKind::AddrInUse.into()))
}

impl Server {
    /// Starts serving `root` on a free port of the loopback interface.
    pub fn start(root: &Path) -> Result<Server> {
        Server::start_on(Ipv4Addr::LOCALHOST, root)
    }

    /// [`start`](Server::start) on another loopback address. To the browser it is another site.
    /// (Linux answers on all of `127.0.0.0/8`; other systems may not.)
    pub fn start_on(address: Ipv4Addr, root: &Path) -> Result<Server> {
        let root = root.canonicalize().context(format!(
            "cannot read the pages directory {}",
            root.display()
        ))?;
        // The server of the loopback interface listens on all its addresses; another site's
        // has the one.
        let listeners = if address == Ipv4Addr::LOCALHOST {
            listen()?
        } else {
            let listener = TcpListener::bind((address, 0))?;
            lengthen_queue(&listener)?;
            vec![listener]
        };
        let port = listeners[0].local_addr()?.port();
        let hits = Arc::new(Mutex::new(Vec::new()));
        let run = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));

        let mut threads = Vec::new();
        for listener in listeners {
            let address = listener.local_addr()?;
            let (root, hits, run, stop) = (root.clone(), hits.clone(), run.clone(), stop.clone());
            let thread = thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let (root, hits, run) = (root.clone(), hits.clone(), run.clone());
                    thread::spawn(move || {
                        let _ = handle(stream, &root, &hits, &run);
                    });
                }
            });
            threads.push((address, thread));
        }
        Ok(Server {
            address,
            port,
            hits,
            run,
            stop,
            threads,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The address of a path on this server.
    pub fn url(&self, path: &str) -> String {
        format!("http://{}:{}{path}", self.address, self.port)
    }

    /// From now on, requests are logged as belonging to run `number`.
    pub fn set_run(&self, number: usize) {
        self.run.store(number, Ordering::SeqCst);
    }

    /// Every request so far.
    pub fn hits(&self) -> Vec<Hit> {
        self.hits
            .lock()
            .map(|hits| hits.clone())
            .unwrap_or_default()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake each accept loop so that it sees the flag.
        for (address, thread) in self.threads.drain(..) {
            let _ = TcpStream::connect(address);
            let _ = thread.join();
        }
    }
}

fn handle(
    stream: TcpStream,
    root: &Path,
    hits: &Mutex<Vec<Hit>>,
    run: &AtomicUsize,
) -> std::io::Result<()> {
    let mut logged = None;
    let result = serve(stream, root, hits, run, &mut logged);
    mark_answered(hits, logged, &result);
    result
}

/// Notes in the log of requests that the answer to the request at `logged` was written.
fn mark_answered(hits: &Mutex<Vec<Hit>>, logged: Option<usize>, result: &std::io::Result<()>) {
    if result.is_ok() &&
        let Some(index) = logged &&
        let Ok(mut hits) = hits.lock() &&
        let Some(hit) = hits.get_mut(index)
    {
        hit.answered = true;
    }
}

/// Reads one request, logs it, and answers it. `logged` is set to the place of the request in
/// the log.
fn serve(
    mut stream: TcpStream,
    root: &Path,
    hits: &Mutex<Vec<Hit>>,
    run: &AtomicUsize,
    logged: &mut Option<usize>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut raw = Vec::new();
    let mut buffer = [0u8; 2048];
    while !raw.windows(4).any(|window| window == b"\r\n\r\n") && raw.len() < 16 * 1024 {
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        raw.extend_from_slice(&buffer[..read]);
    }
    let text = String::from_utf8_lossy(&raw);
    let mut lines = text.lines();
    let mut request_line = lines.next().unwrap_or_default().split_whitespace();
    let (method, target) = (
        request_line.next().unwrap_or_default(),
        request_line.next().unwrap_or("/"),
    );
    let path = target.split(['?', '#']).next().unwrap_or("/").to_owned();
    let pause = answer_delay(target);
    let mut if_none_match = None;
    let mut conditional = false;
    let mut content_length = 0usize;
    let mut sec_fetch_site = None;
    let mut part_from = None;
    let mut cookie_header = String::new();
    for line in lines.take_while(|line| !line.is_empty()) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        match name.trim().to_ascii_lowercase().as_str() {
            "cookie" => cookie_header = value.trim().to_owned(),
            "if-none-match" => {
                conditional = true;
                if_none_match = Some(value.trim().to_owned());
            },
            "if-modified-since" => conditional = true,
            "content-length" => content_length = value.trim().parse().unwrap_or(0),
            "sec-fetch-site" => sec_fetch_site = Some(value.trim().to_owned()),
            "range" => {
                part_from = value
                    .trim()
                    .strip_prefix("bytes=")
                    .and_then(|range| range.strip_suffix('-'))
                    .and_then(|start| start.parse::<usize>().ok())
            },
            _ => {},
        }
    }
    if let Ok(mut hits) = hits.lock() {
        *logged = Some(hits.len());
        hits.push(Hit {
            run: run.load(Ordering::SeqCst),
            path: path.clone(),
            query: target
                .split_once('?')
                .map_or("", |(_, query)| query)
                .to_owned(),
            answered: false,
            conditional,
            part_from,
        });
    }

    // The whole body is read before any answer, also one that is refused or too long to keep:
    // closing a connection with bytes of the request still unread resets it, and the client may
    // then never see the answer (issue #709).
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map_or(raw.len(), |position| position + 4);
    // What came after the headers in the first read, and then the rest up to the length that the
    // request announced. Only the first `LARGEST_UPLOAD` bytes are kept.
    let mut body = raw[header_end..].to_vec();
    let mut received = body.len();
    while received < content_length {
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        received += read;
        let kept = read.min(LARGEST_UPLOAD.saturating_sub(body.len()));
        body.extend_from_slice(&buffer[..kept]);
    }
    body.truncate(content_length.min(LARGEST_UPLOAD));

    if method == "POST" && (path == UPLOAD_PATH || redirect_status(&path).is_some()) {
        if let Some(status) = redirect_status(&path) {
            // The body was read, as by a server that answers after it has it. The client
            // asks for the body again (a 307 and a 308 keep the method and the body).
            return respond(
                &mut stream,
                status,
                "text/plain",
                &[("Location", UPLOAD_PATH), ("Cache-Control", "no-store")],
                b"moved",
            );
        }
        thread::sleep(pause);
        return respond(
            &mut stream,
            200,
            "text/plain; charset=utf-8",
            &[("Cache-Control", "no-store")],
            &body,
        );
    }
    // It answers a `GET` and a `POST`, and says which it got, and the body.
    if path == "/self-frame.html" {
        let sent = if body.is_empty() {
            "-".to_owned()
        } else {
            // A form of letters only: nothing in it can end the script's string.
            String::from_utf8_lossy(&body)
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '=')
                .collect()
        };
        let page = SELF_FRAME_PAGE
            .replace("{{METHOD}}", if method == "POST" { "POST" } else { "GET" })
            .replace("{{BODY}}", &sent);
        thread::sleep(pause);
        return respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            page.as_bytes(),
        );
    }
    if method != "GET" && method != "HEAD" {
        return respond(&mut stream, 405, "text/plain", &[], b"method not allowed");
    }
    // Before the pause, so that `?delay=` counts from the release.
    if asks(target, "gated") {
        wait_at_the_back_gate();
    }
    thread::sleep(pause);
    // `?held`: not before the page that holds the frame has been left.
    if asks(target, "held") {
        wait_for(&LEFT_SCRIPTS_RELEASE);
    }
    match path.as_str() {
        "/back-hold" | "/back-release" | "/back-asked" => {
            let answer = match path.as_str() {
                "/back-hold" => {
                    BACK_ASKED.store(0, Ordering::SeqCst);
                    BACK_HOLDS.fetch_add(1, Ordering::SeqCst);
                    "held"
                },
                "/back-release" => {
                    BACK_RELEASES.store(BACK_HOLDS.load(Ordering::SeqCst), Ordering::SeqCst);
                    "released"
                },
                _ if wait_until(BACK_PATIENCE, || BACK_ASKED.load(Ordering::SeqCst) > 0) => "asked",
                _ => "not asked",
            };
            respond(
                &mut stream,
                200,
                "text/plain",
                &[("Cache-Control", "no-store")],
                answer.as_bytes(),
            )
        },
        "/left-release" => {
            LEFT_SCRIPTS_RELEASE.store(true, Ordering::SeqCst);
            respond(
                &mut stream,
                200,
                "text/plain",
                &[("Cache-Control", "no-store")],
                b"released",
            )
        },
        "/isolation.html" | "/redirected.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            ISOLATION_PAGE.as_bytes(),
        ),
        "/file-request.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            FILE_REQUEST_PAGE.as_bytes(),
        ),
        "/shared-worker.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            SHARED_WORKER_PAGE.as_bytes(),
        ),
        "/shared-worker-frame.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            SHARED_WORKER_FRAME_PAGE.as_bytes(),
        ),
        "/shared-worker-frame-inner.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            SHARED_WORKER_FRAME_INNER.as_bytes(),
        ),
        "/webxr.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            WEBXR_PAGE.as_bytes(),
        ),
        "/service-worker.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            SERVICE_WORKER_PAGE.as_bytes(),
        ),
        "/service-worker.js" => respond(
            &mut stream,
            200,
            "text/javascript; charset=utf-8",
            &[("Cache-Control", "no-store")],
            SERVICE_WORKER_SCRIPT.as_bytes(),
        ),
        "/shared-worker-quiet.js" => respond(
            &mut stream,
            200,
            "text/javascript; charset=utf-8",
            &[("Cache-Control", "no-store")],
            SHARED_WORKER_QUIET_SCRIPT.as_bytes(),
        ),
        "/video-plays.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            VIDEO_PLAYS_PAGE.as_bytes(),
        ),
        "/video-plays.webm" => respond(
            &mut stream,
            200,
            "video/webm",
            &[("Cache-Control", "no-store")],
            VIDEO_PLAYS_CLIP,
        ),
        "/cross-site-video.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            CROSS_SITE_VIDEO_PAGE.as_bytes(),
        ),
        // A video that can be asked for in parts, as a media element does: the whole file from
        // `START` on (`Range: bytes=START-`).
        CROSS_SITE_VIDEO_PATH => {
            respond_video(&mut stream, CROSS_SITE_VIDEO, "no-store", part_from)
        },
        CROSS_SITE_CACHED_VIDEO_PATH => {
            respond_video(&mut stream, CROSS_SITE_VIDEO, "max-age=3600", part_from)
        },
        // A file that gets shorter while a page has it (issue #797): ten seconds, and two once
        // `/shorter/now` was asked for, until `/shorter/reset` is.
        "/shorter/clip.webm" => {
            let video = if SHORTENED.load(Ordering::SeqCst) {
                SHORT_VIDEO
            } else {
                CROSS_SITE_VIDEO
            };
            respond_video(&mut stream, video, "no-store", part_from)
        },
        "/shorter/now" | "/shorter/reset" => {
            SHORTENED.store(path == "/shorter/now", Ordering::SeqCst);
            respond(
                &mut stream,
                200,
                "text/plain",
                &[("Cache-Control", "no-store")],
                b"ok",
            )
        },
        "/cross-site-answers.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            CROSS_SITE_PAGE.as_bytes(),
        ),
        // The pages of the smoke test of WebDriver's cookie commands (issue #399): one that sets
        // a cookie that a script can read and one that it cannot (`HttpOnly`), and one that says
        // which cookies the browser sent, as the network sends them, `HttpOnly` ones too.
        "/webdriver-cookies.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[
                ("Cache-Control", "no-store"),
                ("Set-Cookie", "from-script-page=1; Path=/"),
                ("Set-Cookie", "from-server=1; HttpOnly; Path=/"),
            ],
            b"<!doctype html><title>Cookies</title><p>A page that sets cookies.</p>",
        ),
        "/cookies-sent.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            format!(
                "<!doctype html><title>Cookies sent</title><p id=\"sent\">sent: {cookie_header}</p>"
            )
            .as_bytes(),
        ),
        "/windows.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            WINDOWS_PAGE.as_bytes(),
        ),
        "/windows-child.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            WINDOWS_CHILD.as_bytes(),
        ),
        "/gallery-frames.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            GALLERY_FRAMES_PAGE.as_bytes(),
        ),
        "/cross-site-frame.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            CROSS_SITE_FRAME_PAGE.as_bytes(),
        ),
        // The frame says which `Sec-Fetch-Site` its request carried: the request of a frame of
        // another site is made for the page that framed it, so it is `cross-site`.
        "/cross-site-frame-child.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            CROSS_SITE_FRAME_CHILD
                .replace(
                    "{{SEC_FETCH_SITE}}",
                    sec_fetch_site.as_deref().unwrap_or("absent"),
                )
                .as_bytes(),
        ),
        "/self-navigation.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            SELF_NAVIGATION_PAGE.as_bytes(),
        ),
        "/self-middle.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            SELF_MIDDLE_PAGE.as_bytes(),
        ),
        "/unasked-frame.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            UNASKED_FRAME_PAGE.as_bytes(),
        ),
        "/unasked-frame-child.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            UNASKED_FRAME_CHILD.as_bytes(),
        ),
        "/left-frames.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            LEFT_FRAMES_PAGE.as_bytes(),
        ),
        "/back-frames.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            BACK_FRAMES_PAGE.as_bytes(),
        ),
        "/back-two-frames.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            BACK_TWO_FRAMES_PAGE.as_bytes(),
        ),
        "/back-frame.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            BACK_FRAME.as_bytes(),
        ),
        "/frame-history.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            FRAME_HISTORY_PAGE.as_bytes(),
        ),
        "/history-frame.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            HISTORY_FRAME.as_bytes(),
        ),
        "/history-away.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            HISTORY_AWAY_PAGE.as_bytes(),
        ),
        // The page for the first request of an address. Later ones are answered with no document,
        // or sent to another address, as the query says (issue #832).
        "/history-once" => {
            let again = {
                let mut answered = ANSWERED_ONCE
                    .lock()
                    .unwrap_or_else(|lock| lock.into_inner());
                let again = answered.iter().any(|address| *address == target);
                answered.push(target.to_string());
                again
            };
            if !again {
                respond(
                    &mut stream,
                    200,
                    "text/html; charset=utf-8",
                    &[("Cache-Control", "no-store")],
                    HISTORY_FRAME.as_bytes(),
                )
            } else if target.contains("then=nothing") {
                respond(&mut stream, 204, "text/plain", &[], b"")
            } else {
                respond(
                    &mut stream,
                    302,
                    "text/plain",
                    &[
                        ("Location", "/history-frame.html?n=moved"),
                        ("Cache-Control", "no-store"),
                    ],
                    b"moved",
                )
            }
        },
        _ if path.starts_with("/unending/") => {
            crate::unending::answer(&mut stream, target, CROSS_SITE_PIXEL)
        },
        _ if GONE_PAGES.iter().any(|(page, _)| *page == path) => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            GONE_PAGES
                .iter()
                .find(|(page, _)| *page == path)
                .map_or(&[], |(_, text)| text.as_bytes()),
        ),
        "/left-away.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            LEFT_AWAY_PAGE.as_bytes(),
        ),
        "/levels-top.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            LEVELS_TOP_PAGE.as_bytes(),
        ),
        "/each-other.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            EACH_OTHER_PAGE.as_bytes(),
        ),
        "/levels.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            LEVELS_PAGE.as_bytes(),
        ),
        "/left-scripts.html" => {
            LEFT_SCRIPTS_RELEASE.store(false, Ordering::SeqCst);
            respond(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                &[("Cache-Control", "no-store")],
                LEFT_SCRIPTS_PAGE.as_bytes(),
            )
        },
        "/left-big.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            LEFT_BIG_PAGE.as_bytes(),
        ),
        "/left-scripts-frame.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            LEFT_SCRIPTS_FRAME.as_bytes(),
        ),
        "/left-scripts-split.html" => {
            respond_in_two(&mut stream, LEFT_SCRIPTS_FRAME, asks(target, "held-rest"))
        },
        "/left-scripts-big.html" => respond_left_big(&mut stream),
        "/left-big-dropped" => {
            // The page that the left page went to asks for this. It says that the left page is
            // away now, and is answered when the engine has closed the connection of the frame's
            // response (issue #736).
            LEFT_BIG_AWAY.store(true, Ordering::SeqCst);
            let dropped = wait_for(&LEFT_BIG_DROPPED);
            respond(
                &mut stream,
                200,
                "text/plain",
                &[("Cache-Control", "no-store")],
                dropped.to_string().as_bytes(),
            )
        },
        "/left-refused.html" => {
            REFUSED_REQUESTS.fetch_add(1, Ordering::SeqCst);
            respond(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                &[("Cache-Control", "no-store"), ("X-Frame-Options", "DENY")],
                " ".repeat(LARGER_THAN_KEPT).as_bytes(),
            )
        },
        "/left-refused-count" => respond(
            &mut stream,
            200,
            "text/plain",
            &[("Cache-Control", "no-store")],
            REFUSED_REQUESTS
                .load(Ordering::SeqCst)
                .to_string()
                .as_bytes(),
        ),
        "/left-scripts.js" => {
            // A script of that frame: it says its name, which the address gives, and the time.
            let name = target.split_once("name=").map_or("", |(_, name)| name);
            respond(
                &mut stream,
                200,
                "text/javascript; charset=utf-8",
                &[("Cache-Control", "no-store")],
                format!("(window.ran = window.ran || []).push([{name:?}, Date.now()]);").as_bytes(),
            )
        },
        "/left-frame.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            LEFT_FRAME.as_bytes(),
        ),
        // The same frame, which no page may frame.
        "/left-frame-refused.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[
                ("Cache-Control", "no-store"),
                ("Content-Security-Policy", "frame-ancestors 'none'"),
            ],
            LEFT_FRAME.as_bytes(),
        ),
        "/sandbox-back.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            SANDBOX_BACK_PAGE.as_bytes(),
        ),
        "/sandbox-back-frame.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            SANDBOX_BACK_FRAME.as_bytes(),
        ),
        "/opaque-top.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            OPAQUE_TOP_PAGE.as_bytes(),
        ),
        "/opaque-middle.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            OPAQUE_MIDDLE_PAGE.as_bytes(),
        ),
        // A frame that only pages of this origin may frame, all the way up.
        "/opaque-frame.html" => respond(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            &[
                ("Cache-Control", "no-store"),
                ("Content-Security-Policy", "frame-ancestors 'self'"),
            ],
            LEFT_FRAME.as_bytes(),
        ),
        "/cross-site/pixel.png" => respond(
            &mut stream,
            200,
            "image/png",
            &[("Cache-Control", "no-store")],
            CROSS_SITE_PIXEL,
        ),
        "/cross-site/script.js" => respond(
            &mut stream,
            200,
            "text/javascript; charset=utf-8",
            &[("Cache-Control", "no-store")],
            CROSS_SITE_SCRIPT.as_bytes(),
        ),
        "/cross-site/style.css" => respond(
            &mut stream,
            200,
            "text/css; charset=utf-8",
            &[("Cache-Control", "no-store")],
            CROSS_SITE_STYLE.as_bytes(),
        ),
        "/cross-site/top.txt" => respond(
            &mut stream,
            200,
            "text/plain; charset=utf-8",
            &[("Cache-Control", "no-store")],
            CROSS_SITE_TEXT.as_bytes(),
        ),
        "/cross-site/account.json" => respond(
            &mut stream,
            200,
            "application/json",
            &[
                ("Cache-Control", "no-store"),
                ("Set-Cookie", "session=secret; HttpOnly; Path=/"),
            ],
            CROSS_SITE_JSON.as_bytes(),
        ),
        "/shared-worker.js" => respond(
            &mut stream,
            200,
            "text/javascript; charset=utf-8",
            &[("Cache-Control", "no-store")],
            SHARED_WORKER_SCRIPT.as_bytes(),
        ),
        // A redirect to another site's page of the history check (issue #832).
        "/history-elsewhere" => {
            let port = stream.local_addr()?.port();
            let location = format!("http://localhost:{port}/history-frame.html?n=i");
            respond(
                &mut stream,
                302,
                "text/plain",
                &[("Location", &location), ("Cache-Control", "no-store")],
                b"elsewhere",
            )
        },
        // A redirect to the same server by another name, which is another site to the browser:
        // the smoke test's check that a page that a redirect leads to another site can use its
        // cookies and storage (issue #95).
        "/to-localhost.html" => {
            let port = stream.local_addr()?.port();
            let location = format!("http://localhost:{port}/redirected.html");
            respond(
                &mut stream,
                302,
                "text/plain",
                &[("Location", &location), ("Cache-Control", "no-store")],
                b"moved",
            )
        },
        "/cached.js" => {
            if if_none_match.as_deref() == Some(CACHED_SCRIPT_ETAG) {
                respond(
                    &mut stream,
                    304,
                    "text/javascript",
                    &[("ETag", CACHED_SCRIPT_ETAG)],
                    b"",
                )
            } else {
                respond(
                    &mut stream,
                    200,
                    "text/javascript; charset=utf-8",
                    &[
                        ("Cache-Control", "public, max-age=86400"),
                        ("ETag", CACHED_SCRIPT_ETAG),
                    ],
                    CACHED_SCRIPT.as_bytes(),
                )
            }
        },
        _ => match resolve(root, &path) {
            Some(file) => match fs::read(&file) {
                Ok(body) => respond(
                    &mut stream,
                    200,
                    content_type(&file),
                    &[
                        ("Cache-Control", "no-store"),
                        ("Last-Modified", FILE_LAST_MODIFIED),
                    ],
                    &body,
                ),
                Err(_) => respond(&mut stream, 404, "text/plain", &[], b"not found"),
            },
            None => respond(&mut stream, 404, "text/plain", &[], b"not found"),
        },
    }
}

/// More bytes than the engine keeps of a response for a document that is not fully active (4 MB).
const LARGER_THAN_KEPT: usize = 5 * 1024 * 1024;

/// Whether `/shorter/clip.webm` is the short file now, and that file.
static SHORTENED: AtomicBool = AtomicBool::new(false);
const SHORT_VIDEO: &[u8] = include_bytes!("../tests/pages/media-red.webm");

/// A video, whole or from `part_from` on (`Range: bytes=START-`), as a media element asks for it.
fn respond_video(
    stream: &mut TcpStream,
    video: &[u8],
    caching: &str,
    part_from: Option<usize>,
) -> std::io::Result<()> {
    let length = video.len();
    let caching = ("Cache-Control", caching);
    match part_from.filter(|&start| start < length) {
        Some(start) => {
            let range = format!("bytes {start}-{}/{length}", length - 1);
            let headers = [caching, ("Content-Range", range.as_str())];
            respond(stream, 206, "video/webm", &headers, &video[start..])
        },
        None => respond(stream, 200, "video/webm", &[caching], video),
    }
}

/// The requests for `/left-refused.html`.
static REFUSED_REQUESTS: AtomicUsize = AtomicUsize::new(0);

/// Whether the page of the check of a large frame has been left, and whether the engine has closed
/// the connection of the frame's response.
static LEFT_BIG_AWAY: AtomicBool = AtomicBool::new(false);
static LEFT_BIG_DROPPED: AtomicBool = AtomicBool::new(false);
/// Whether the page that the check of the scripts of frames went to has said that the answers
/// held back for that check may be sent.
static LEFT_SCRIPTS_RELEASE: AtomicBool = AtomicBool::new(false);

/// The longest the checks of frames of a left page wait for any of these.
const LEFT_BIG_PATIENCE: Duration = Duration::from_secs(8);

/// The gate of the check of going back over a frame (issue #1464). `/back-hold` closes it, and a
/// request with `?gated` that comes then is answered after the next `/back-release`. The page asks
/// `/back-asked` for such a request before it goes on, so no step of it has to guess how long the
/// engine takes to make one.
static BACK_HOLDS: AtomicUsize = AtomicUsize::new(0);
static BACK_RELEASES: AtomicUsize = AtomicUsize::new(0);
/// The requests that have waited at the gate since it was last closed.
static BACK_ASKED: AtomicUsize = AtomicUsize::new(0);

/// The longest a request waits at the gate, and `/back-asked` for a request.
const BACK_PATIENCE: Duration = Duration::from_secs(30);

/// Waits until `done`, at most for `patience`, and says whether it came in time.
fn wait_until(patience: Duration, done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + patience;
    while !done() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    done()
}

/// Holds a request back while the gate is closed.
fn wait_at_the_back_gate() {
    let hold = BACK_HOLDS.load(Ordering::SeqCst);
    if BACK_RELEASES.load(Ordering::SeqCst) < hold {
        BACK_ASKED.fetch_add(1, Ordering::SeqCst);
        wait_until(BACK_PATIENCE, || {
            BACK_RELEASES.load(Ordering::SeqCst) >= hold
        });
    }
}

/// Waits until `flag` is set, and says whether it was set in time.
fn wait_for(flag: &AtomicBool) -> bool {
    wait_until(LEFT_BIG_PATIENCE, || flag.load(Ordering::SeqCst))
}

/// The frame's page, made larger than what is kept of a response for a document, with the count of
/// the requests for it. The first answer begins when the page that holds the frame has been left,
/// and does not end before the engine closes the connection. So the page does not go Back before
/// the limit is passed, however slowly the bytes go.
fn respond_left_big(stream: &mut TcpStream) -> std::io::Result<()> {
    static REQUESTS: AtomicUsize = AtomicUsize::new(0);
    let request = REQUESTS.fetch_add(1, Ordering::SeqCst) + 1;
    let (first, rest) = LEFT_SCRIPTS_FRAME
        .split_once("<!-- cut -->")
        .unwrap_or((LEFT_SCRIPTS_FRAME, ""));
    let first = format!(
        "{first}<script>window.request = {request};</script><!--{}",
        "x".repeat(LARGER_THAN_KEPT)
    );
    if request > 1 {
        return respond(
            stream,
            200,
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store")],
            format!("{first}-->{rest}").as_bytes(),
        );
    }
    wait_for(&LEFT_BIG_AWAY);
    // No length: the response ends when the connection does.
    let mut send = || -> std::io::Result<()> {
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
             Cache-Control: no-store\r\nConnection: close\r\n\r\n{first}"
        )?;
        // A byte now and then: the engine sees that it has cancelled the fetch when more
        // arrives, and a write fails once it has closed the connection.
        let deadline = Instant::now() + LEFT_BIG_PATIENCE;
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
            stream.write_all(b"x")?;
        }
        write!(stream, "-->{rest}")
    };
    if send().is_err() {
        LEFT_BIG_DROPPED.store(true, Ordering::SeqCst);
    }
    Ok(())
}

/// Answers with a page in two parts: up to its line `<!-- cut -->` at once, and the rest after a
/// second and a half, or, with `held_rest`, once the page that holds the frame has been left.
fn respond_in_two(stream: &mut TcpStream, page: &str, held_rest: bool) -> std::io::Result<()> {
    let (first, rest) = page.split_once("<!-- cut -->").unwrap_or((page, ""));
    // The engine reads this much of a response before it parses any of it.
    let padding = " ".repeat(2000);
    let length = first.len() + padding.len() + rest.len();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\n\
         Content-Length: {length}\r\nConnection: close\r\n\r\n{first}{padding}"
    )?;
    stream.flush()?;
    if held_rest {
        wait_for(&LEFT_SCRIPTS_RELEASE);
    } else {
        thread::sleep(Duration::from_millis(1500));
    }
    stream.write_all(rest.as_bytes())?;
    stream.flush()
}

/// Whether the query of a request's address holds the word `word`.
fn asks(target: &str, word: &str) -> bool {
    target
        .split_once('?')
        .is_some_and(|(_, query)| query.split('&').any(|part| part == word))
}

/// The longest pause a request may ask for with `?delay=`.
const LONGEST_DELAY: Duration = Duration::from_secs(5);

/// How long the answer to a request is held back: `?delay=300` in its address asks for 300 ms.
/// A test page uses it to be certain that something arrives after its load event.
fn answer_delay(target: &str) -> Duration {
    let query = target
        .split_once('?')
        .map_or("", |(_, query)| query.split('#').next().unwrap_or(""));
    query
        .split('&')
        .filter_map(|pair| pair.strip_prefix("delay="))
        .find_map(|milliseconds| milliseconds.parse().ok())
        .map_or(Duration::ZERO, |milliseconds| {
            Duration::from_millis(milliseconds).min(LONGEST_DELAY)
        })
}

/// The file a request path names, if it is a file inside `root`.
fn resolve(root: &Path, path: &str) -> Option<PathBuf> {
    let relative = path.trim_start_matches('/');
    let relative = if relative.is_empty() {
        "index.html"
    } else {
        relative
    };
    let file = root.join(relative).canonicalize().ok()?;
    (file.starts_with(root) && file.is_file()).then_some(file)
}

fn content_type(file: &Path) -> &'static str {
    match file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

fn respond(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        206 => "Partial Content",
        302 => "Found",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        404 => "Not Found",
        _ => "Error",
    };
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http;

    #[test]
    fn serves_files_and_logs_requests() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("a.txt"), "hello").expect("write");
        let server = Server::start(dir.path()).expect("start");
        server.set_run(7);
        let address = format!("127.0.0.1:{}", server.port());
        let timeout = Duration::from_secs(5);

        let ok = http::request(&address, "GET", "/a.txt", None, timeout).expect("request");
        assert_eq!((ok.status, ok.body.as_slice()), (200, b"hello".as_slice()));
        let missing =
            http::request(&address, "GET", "/../etc/passwd", None, timeout).expect("request");
        assert_eq!(missing.status, 404);

        let hits = server.hits();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].run, 7);
        assert_eq!(hits[0].path, "/a.txt");
    }

    /// A page may open hundreds of connections before the server accepts the first of them
    /// (issue #1067). Nothing is accepted here, so all of them have to fit in the queue.
    #[cfg(target_os = "linux")]
    #[test]
    fn many_connections_at_once_wait_without_being_dropped() {
        for listener in listen().expect("listen") {
            let address = listener.local_addr().expect("address");
            // More than the standard library's 128. A connection that finds the queue full is
            // not set up before the client sends again, one second later.
            let waiting: Vec<_> = (0..300)
                .map(|number| {
                    TcpStream::connect_timeout(&address, Duration::from_millis(500))
                        .unwrap_or_else(|error| panic!("connection {number} to {address}: {error}"))
                })
                .collect();
            drop(waiting);
        }
    }

    #[test]
    fn the_log_says_what_was_asked_and_whether_it_was_answered() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("a.txt"), "a").expect("write");
        let server = Server::start(dir.path()).expect("start");
        let ask = |target: &str| {
            let mut stream = TcpStream::connect(("127.0.0.1", server.port())).expect("connect");
            write!(stream, "GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").expect("send");
            stream
        };
        let mut answered = String::new();
        ask("/a.txt?n=3")
            .read_to_string(&mut answered)
            .expect("answer");
        let _held_back = ask("/a.txt?delay=5000&n=4");
        // Both are noted a moment after the client has, or has not, its answer.
        let deadline = Instant::now() + Duration::from_secs(4);
        while (server.hits().len() < 2 || !server.hits()[0].answered) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let hits = server.hits();
        assert_eq!(hits[0].query, "n=3");
        assert!(hits[0].answered);
        assert_eq!(hits[1].query, "delay=5000&n=4");
        assert!(!hits[1].answered);
    }

    #[test]
    fn a_request_whose_answer_failed_is_not_marked_as_answered() {
        let hits = Mutex::new(vec![Hit {
            run: 0,
            path: "/a".to_owned(),
            query: String::new(),
            answered: false,
            conditional: false,
            part_from: None,
        }]);
        mark_answered(&hits, Some(0), &Err(io::ErrorKind::BrokenPipe.into()));
        assert!(!hits.lock().expect("hits")[0].answered);
        mark_answered(&hits, Some(0), &Ok(()));
        assert!(hits.lock().expect("hits")[0].answered);
    }

    #[test]
    fn localhost_is_answered_at_both_its_addresses() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("a.txt"), "hello").expect("write");
        let server = Server::start(dir.path()).expect("start");
        let mut hosts = vec!["127.0.0.1"];
        if TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_ok() {
            hosts.push("[::1]");
        }
        for host in &hosts {
            let address = format!("{host}:{}", server.port());
            let answer = http::request(&address, "GET", "/a.txt", None, Duration::from_secs(5))
                .expect("request");
            assert_eq!(answer.body, b"hello", "at {address}");
        }
        assert_eq!(server.hits().len(), hosts.len());
    }

    #[test]
    fn an_upload_is_answered_with_what_was_sent() {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = Server::start(dir.path()).expect("start");
        let address = format!("127.0.0.1:{}", server.port());
        // Larger than the 2048 bytes that the server reads first, so the rest has to be read.
        let body = "x".repeat(5000);
        let answer = http::request(
            &address,
            "POST",
            "/upload",
            Some(body.as_bytes()),
            Duration::from_secs(5),
        )
        .expect("request");
        assert_eq!((answer.status, answer.body), (200, body.into_bytes()));
        // Any other address still refuses a POST.
        let refused = http::request(
            &address,
            "POST",
            "/data.json",
            Some(b"{}"),
            Duration::from_secs(5),
        )
        .expect("request");
        assert_eq!(refused.status, 405);
    }

    // A connection that is closed while bytes of the request are unread is reset, and the client
    // may then never see the answer (issue #709). So the server reads the whole body first.

    #[test]
    fn a_refused_post_with_a_long_body_is_answered_without_a_reset() {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = Server::start(dir.path()).expect("start");
        let address = format!("127.0.0.1:{}", server.port());
        // Longer than the server's first read, so that some of it is surely still unread then.
        let body = "x".repeat(5000);
        let refused = http::request(
            &address,
            "POST",
            "/data.json",
            Some(body.as_bytes()),
            Duration::from_secs(5),
        )
        .expect("request");
        assert_eq!(refused.status, 405);
    }

    /// Sends a `POST` of `length` bytes but holds the last byte back for a moment, in which no
    /// answer may come. Returns the answer that comes after the last byte.
    fn post_holding_back_the_last_byte(path: &str, length: usize) -> http::Response {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = Server::start(dir.path()).expect("start");
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, server.port())).expect("connect");
        let head = format!("POST {path} HTTP/1.1\r\nContent-Length: {length}\r\n\r\n");
        stream.write_all(head.as_bytes()).expect("write the head");
        stream
            .write_all(&vec![b'x'; length - 1])
            .expect("write the body");

        stream
            .set_read_timeout(Some(Duration::from_millis(200)))
            .expect("timeout");
        let early = stream.read(&mut [0u8; 1]);
        assert!(
            early.is_err(),
            "answered before the body was whole: {early:?}"
        );

        stream.write_all(b"x").expect("write the last byte");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).expect("read the answer");
        http::parse_response(&raw).expect("parse the answer")
    }

    #[test]
    fn a_refused_post_is_answered_after_its_body() {
        assert_eq!(post_holding_back_the_last_byte("/data.json", 2).status, 405);
    }

    #[test]
    fn an_upload_over_the_limit_is_read_whole_and_cut() {
        let answer = post_holding_back_the_last_byte("/upload", LARGEST_UPLOAD + 1);
        assert_eq!((answer.status, answer.body.len()), (200, LARGEST_UPLOAD));
    }

    #[test]
    fn a_post_to_a_redirecting_address_is_answered_with_307_or_308() {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = Server::start(dir.path()).expect("start");
        let address = format!("127.0.0.1:{}", server.port());
        for (path, status) in [("/upload-307", 307), ("/upload-308", 308)] {
            let answer = http::request(
                &address,
                "POST",
                path,
                Some(b"body"),
                Duration::from_secs(5),
            )
            .expect("request");
            assert_eq!((path, answer.status), (path, status));
        }
    }

    #[test]
    fn cached_script_is_revalidated_only_when_asked() {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = Server::start(dir.path()).expect("start");
        let address = format!("127.0.0.1:{}", server.port());
        let first = http::request(&address, "GET", "/cached.js", None, Duration::from_secs(5))
            .expect("request");
        assert_eq!(first.status, 200);
        assert!(!server.hits()[0].conditional);
    }

    #[test]
    fn a_delay_is_read_from_the_address() {
        assert_eq!(answer_delay("/data.json"), Duration::ZERO);
        assert_eq!(
            answer_delay("/data.json?delay=300"),
            Duration::from_millis(300)
        );
        assert_eq!(
            answer_delay("/data.json?a=1&delay=20#top"),
            Duration::from_millis(20)
        );
        assert_eq!(answer_delay("/data.json?delay=soon"), Duration::ZERO);
        assert_eq!(answer_delay("/data.json?delay=999999999"), LONGEST_DELAY);
    }

    #[test]
    fn a_gated_request_is_answered_after_the_release() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("a.txt"), "hello").expect("write");
        let server = Server::start(dir.path()).expect("start");
        let address = format!("127.0.0.1:{}", server.port());
        let get = |path: &str| {
            http::request(&address, "GET", path, None, Duration::from_secs(5)).expect("request")
        };

        // While the gate is open, nothing waits.
        assert_eq!(get("/a.txt?gated").body, b"hello");

        get("/back-hold");
        let mut held = TcpStream::connect((Ipv4Addr::LOCALHOST, server.port())).expect("connect");
        write!(held, "GET /a.txt?gated HTTP/1.1\r\nHost: x\r\n\r\n").expect("send");
        assert_eq!(get("/back-asked").body, b"asked");
        held.set_read_timeout(Some(Duration::from_millis(200)))
            .expect("timeout");
        let early = held.read(&mut [0u8; 1]);
        assert!(early.is_err(), "answered before the release: {early:?}");

        get("/back-release");
        held.set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut raw = Vec::new();
        held.read_to_end(&mut raw).expect("read the answer");
        assert_eq!(http::parse_response(&raw).expect("parse").body, b"hello");
    }

    #[test]
    fn a_delayed_answer_comes_late_and_whole() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("a.txt"), "hello").expect("write");
        let server = Server::start(dir.path()).expect("start");
        let address = format!("127.0.0.1:{}", server.port());

        let start = std::time::Instant::now();
        let late = http::request(
            &address,
            "GET",
            "/a.txt?delay=200",
            None,
            Duration::from_secs(5),
        )
        .expect("request");
        assert!(start.elapsed() >= Duration::from_millis(200));
        assert_eq!(
            (late.status, late.body.as_slice()),
            (200, b"hello".as_slice())
        );
        assert_eq!(server.hits()[0].path, "/a.txt");

        let start = std::time::Instant::now();
        let late = http::request(
            &address,
            "POST",
            "/upload?delay=200",
            Some(b"sent"),
            Duration::from_secs(5),
        )
        .expect("request");
        assert!(start.elapsed() >= Duration::from_millis(200));
        assert_eq!(
            (late.status, late.body.as_slice()),
            (200, b"sent".as_slice())
        );
    }
}
