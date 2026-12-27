// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of downloads (issue #348, `docs/design/ux/downloads.md`): a server of its own on
//! the loopback address sends files slowly, the engine hands each to the window's download code
//! (`download_manager.rs`) as it does for the window, and the test shows that a download starts
//! and shows progress, that the page stays where it was, that a cancelled one stops and leaves
//! nothing, that a paused one goes on from the byte where it stopped and ends with the right
//! bytes, that one that failed in the middle is started again, and that the file ends in the
//! chosen folder with the bytes the server sent. A page that is not a file is still a page. It
//! needs no display.
//!
//! The same code in a real window, with the button and the page, is `preck-shell
//! --check-downloads` (`docs/checks.md`).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::download::{Action, State};
use preck_shell::download_manager::Manager;
use preck_shell::engine::Engine;
use url::Url;

/// The size of the file that the server sends, and of each piece.
const SIZE: usize = 1_000_000;
const PIECE: usize = 20_000;
/// The size of the file that comes after a pause.
const SAME_SIZE: usize = 50_000;

/// The byte at a place of the file: the same for every request, so that a file that was put
/// together from two requests can be told from one that was not.
fn byte_at(place: usize) -> u8 {
    ((place * 31 + 7) % 251) as u8
}

fn file_bytes(from: usize, to: usize) -> Vec<u8> {
    (from..to).map(byte_at).collect()
}

/// What the server saw: the `Range` header of each request for the file that can be resumed.
#[derive(Default)]
struct Seen {
    ranges: Mutex<Vec<String>>,
    flaky_requests: AtomicUsize,
    /// How often the file that a sandboxed frame goes to was asked for.
    frame_file_requests: AtomicUsize,
}

/// The first line of each request that the server has read, for the message of a failure.
static REQUESTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn serve(listener: TcpListener, seen: Arc<Seen>) {
    for stream in listener.incoming().flatten() {
        let seen = seen.clone();
        thread::spawn(move || answer(stream, &seen));
    }
}

fn answer(mut stream: TcpStream, seen: &Seen) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    REQUESTS
        .lock()
        .expect("the list")
        .push(request_line.trim_end().to_owned());
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_owned();
    let mut range = None;
    let mut if_range = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("range:") {
            range = Some(value.trim().to_owned());
        }
        if let Some(value) = lower.strip_prefix("if-range:") {
            if_range = Some(value.trim().to_owned());
        }
    }
    match path.as_str() {
        "/page" => {
            let body = "<!doctype html><title>the page</title><p>a page</p>";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        },
        "/other" => {
            let body = "<!doctype html><title>another page</title><p>a page</p>";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        },
        // A file of a type the engine cannot show, which takes ranges.
        "/whole.bin" | "/range.bin" | "/cancel.bin" => {
            let tracked = path == "/range.bin";
            if tracked {
                seen.ranges
                    .lock()
                    .expect("the list")
                    .push(range.clone().unwrap_or_default());
            }
            let start = range
                .as_deref()
                .and_then(|range| range.strip_prefix("bytes="))
                .and_then(|range| range.strip_suffix('-'))
                .and_then(|from| from.parse::<usize>().ok())
                .filter(|_| if_range.as_deref() == Some("\"v1\""))
                .unwrap_or(0);
            let (status, extra) = if start > 0 {
                (
                    "206 Partial Content",
                    format!("Content-Range: bytes {start}-{}/{SIZE}\r\n", SIZE - 1),
                )
            } else {
                ("200 OK", String::new())
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
                SIZE - start
            );
            let mut at = start;
            while at < SIZE {
                let end = (at + PIECE).min(SIZE);
                if stream.write_all(&file_bytes(at, end)).is_err() || stream.flush().is_err() {
                    return;
                }
                at = end;
                thread::sleep(Duration::from_millis(40));
            }
        },
        // A file with a name from the server, which dies in the middle the first time and
        // gives no validator.
        "/flaky" => {
            let count = seen.flaky_requests.fetch_add(1, Ordering::SeqCst);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename=\"flaky name.txt\"\r\nContent-Length: {SIZE}\r\nConnection: close\r\n\r\n"
            );
            let until = if count == 0 { SIZE / 4 } else { SIZE };
            let mut at = 0;
            while at < until {
                let end = (at + PIECE).min(until);
                if stream.write_all(&file_bytes(at, end)).is_err() {
                    return;
                }
                at = end;
                thread::sleep(Duration::from_millis(5));
            }
        },
        // A page with a frame that is sandboxed (no `allow-downloads`), whose script goes to a
        // file: nothing is offered (rule DL1).
        "/framed" => {
            let body = "<!doctype html><title>the framed page</title><p>a page</p>\
                <iframe sandbox=\"allow-scripts\" src=\"/frame\"></iframe>";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        },
        "/frame" => {
            let body = "<!doctype html><script>location.href = '/from-frame.bin';</script>";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        },
        "/from-frame.bin" => {
            seen.frame_file_requests.fetch_add(1, Ordering::SeqCst);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(&file_bytes(0, 1000));
        },
        // A file whose body comes only after a pause, so that two downloads of it are both
        // started before the first byte of either is written (rule DL2).
        "/same.bin" => {
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {SAME_SIZE}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.flush();
            thread::sleep(Duration::from_millis(2500));
            let _ = stream.write_all(&file_bytes(0, SAME_SIZE));
        },
        _ => {
            let _ = write!(
                stream,
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        },
    }
    let _ = stream.flush();
    // Say that this is all, and do not leave it to the drop: the engine is in this process, and
    // on Windows a content process that starts meanwhile may hold the socket open as well. The
    // download that dies in the middle would then never be seen to die.
    let _ = stream.shutdown(Shutdown::Write);
    let mut rest = Vec::new();
    let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
    let _ = reader.read_to_end(&mut rest);
}

/// Lets the engine and the window's download code work until `done` is true.
fn pump(engine: &Engine, manager: &mut Manager, what: &str, done: impl FnMut(&Manager) -> bool) {
    let changes_before = engine.page().changes;
    if !pump_for(engine, manager, Duration::from_secs(90), done) {
        panic!(
            "timed out: {what}; {}",
            state_of(engine, manager, changes_before)
        );
    }
}

/// As [`pump`], for at most `limit`; false if `done` did not become true.
fn pump_for(
    engine: &Engine,
    manager: &mut Manager,
    limit: Duration,
    mut done: impl FnMut(&Manager) -> bool,
) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        engine.spin();
        for offered in engine.take_downloads() {
            manager.accept(offered);
        }
        manager.tick();
        if done(manager) {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

/// The rows, and what became of a request that brought no row (issue #1508): whether the
/// window's side gave it to the engine, whether the server read it, and what the tab says of
/// itself.
fn state_of(engine: &Engine, manager: &Manager, changes_before: u64) -> String {
    let rows: Vec<_> = manager
        .list
        .all()
        .map(|row| (row.name.clone(), row.state.clone(), row.received))
        .collect();
    let page = engine.page();
    format!(
        "rows: {rows:?}; the engine was given: {:?}; the server read: {:?}; \
         the tab: url {:?}, title {:?}, loaded {}, loading {}, loads {}, changes \
         {changes_before} then {}, crashed {:?}",
        engine.requested(),
        REQUESTS.lock().expect("the list"),
        page.url,
        page.title,
        page.loaded,
        engine.is_loading(),
        page.loads,
        page.changes,
        page.crashed,
    )
}

fn row<'a>(manager: &'a Manager, name: &str) -> Option<&'a preck_shell::download::Entry> {
    manager.list.all().find(|row| row.name == name)
}

fn title(engine: &Engine) -> Option<String> {
    engine.page().title
}

fn leaves_nothing(folder: &Path, name: &str) -> bool {
    !folder.join(name).exists() && !folder.join(format!("{name}.part")).exists()
}

#[test]
fn a_file_starts_shows_progress_stops_resumes_and_is_asked_for_again() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Seen::default());
    let server_seen = seen.clone();
    thread::spawn(move || serve(listener, server_seen));
    let address = |name: &str| Url::parse(&format!("http://127.0.0.1:{port}/{name}")).unwrap();

    let folder = tempfile::tempdir().expect("a folder for the files");
    processes::as_asked();
    let engine = Engine::new(|| {}, PhysicalSize::new(800, 600), 1.0, address("page"))
        .expect("the engine starts");
    let mut manager = Manager::new(
        None,
        Some(folder.path().to_path_buf()),
        false,
        Arc::new(|| {}),
    );
    assert!(!manager.list.button_shown(), "no button before a download");

    // 0. A page that is not a file is a page, and nothing is offered.
    let started = Instant::now();
    while title(&engine).as_deref() != Some("the page") {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the page did not load"
        );
        engine.spin();
        thread::sleep(Duration::from_millis(10));
    }
    assert!(engine.take_downloads().is_empty());

    // 1. A download starts, shows progress, and the tab stays on its page.
    engine.load(address("whole.bin"));
    pump(&engine, &mut manager, "a download starts", |manager| {
        manager.list.all().any(|row| row.received > 0)
    });
    assert!(
        manager.list.button_shown(),
        "the button is there from the first download"
    );
    let first = manager.list.all().next().expect("a row").clone();
    assert_eq!(first.name, "whole.bin");
    assert_eq!(first.state, State::Running);
    assert_eq!(first.total, Some(SIZE as u64));
    assert!(
        first.received < SIZE as u64,
        "progress is shown before the end"
    );
    assert!(
        folder.path().join("whole.bin.part").is_file(),
        "the part file while it arrives"
    );
    assert_eq!(first.actions(), vec![Action::Pause, Action::Cancel]);
    assert_eq!(
        title(&engine).as_deref(),
        Some("the page"),
        "the page stays"
    );
    pump(&engine, &mut manager, "the file arrives", |manager| {
        row(manager, "whole.bin").is_some_and(|row| row.state == State::Finished)
    });
    assert_eq!(
        std::fs::read(folder.path().join("whole.bin")).expect("the file"),
        file_bytes(0, SIZE),
        "the right bytes"
    );
    assert!(!folder.path().join("whole.bin.part").exists());
    assert_eq!(
        row(&manager, "whole.bin").map(|row| row.actions()),
        Some(vec![Action::Open, Action::ShowInFolder, Action::Remove])
    );
    assert_eq!(
        title(&engine).as_deref(),
        Some("the page"),
        "the page still stays"
    );

    // 2. A download that is cancelled stops and leaves nothing.
    engine.load(address("cancel.bin"));
    let second_starts =
        |manager: &Manager| row(manager, "cancel.bin").is_some_and(|row| row.received > 0);
    pump(
        &engine,
        &mut manager,
        "the second download starts",
        second_starts,
    );
    let id = row(&manager, "cancel.bin").expect("a row").id;
    manager.press(&engine, id, Action::Cancel);
    pump(
        &engine,
        &mut manager,
        "the cancelled download is gone from the folder",
        |manager| {
            row(manager, "cancel.bin").is_some_and(|row| row.state == State::Cancelled) &&
                !manager.is_busy()
        },
    );
    assert!(leaves_nothing(folder.path(), "cancel.bin"));
    assert_eq!(
        row(&manager, "cancel.bin").map(|row| row.actions()),
        Some(vec![Action::Retry, Action::Remove]),
        "a cancelled one has nothing left to go on from"
    );

    // 3. A paused download goes on from the byte where it stopped and ends with the right bytes.
    engine.load(address("range.bin"));
    pump(
        &engine,
        &mut manager,
        "the third download starts",
        |manager| row(manager, "range.bin").is_some_and(|row| row.received > 100_000),
    );
    let id = row(&manager, "range.bin").expect("a row").id;
    manager.press(&engine, id, Action::Pause);
    pump(&engine, &mut manager, "the download is paused", |manager| {
        row(manager, "range.bin").is_some_and(|row| row.state == State::Paused) &&
            !manager.is_busy()
    });
    let paused = row(&manager, "range.bin").expect("a row").clone();
    assert!(paused.received > 0 && paused.received < SIZE as u64);
    let on_disk = std::fs::metadata(folder.path().join("range.bin.part"))
        .expect("the part file is kept")
        .len();
    assert_eq!(
        on_disk, paused.received,
        "what the row says is what is on disk"
    );
    assert!(!folder.path().join("range.bin").exists());
    assert_eq!(paused.actions(), vec![Action::Resume, Action::Cancel]);
    manager.press(&engine, id, Action::Resume);
    pump(&engine, &mut manager, "the download ends", |manager| {
        row(manager, "range.bin").is_some_and(|row| row.state == State::Finished)
    });
    assert_eq!(
        std::fs::read(folder.path().join("range.bin")).expect("the file"),
        file_bytes(0, SIZE),
        "the right bytes, from two requests"
    );
    let ranges = seen.ranges.lock().expect("the list").clone();
    assert_eq!(ranges.len(), 2, "{ranges:?}");
    assert_eq!(ranges[0], "");
    assert_eq!(
        ranges[1],
        format!("bytes={on_disk}-"),
        "the second request asks for the rest"
    );

    // 4. A download that failed in the middle is asked for again from the start, and ends with
    // the right bytes, under the name that the server gave.
    engine.load(address("flaky"));
    pump(
        &engine,
        &mut manager,
        "the flaky download fails",
        |manager| {
            row(manager, "flaky name.txt").is_some_and(|row| matches!(row.state, State::Failed(_)))
        },
    );
    let failed = row(&manager, "flaky name.txt").expect("a row").clone();
    assert_eq!(
        failed.actions(),
        vec![Action::Retry, Action::Remove],
        "no validator: no resume"
    );
    assert_eq!(failed.state_words(), "Failed: the connection was cut");
    assert!(
        !folder.path().join("flaky name.txt").exists(),
        "half a file never has the name"
    );
    manager.press(&engine, failed.id, Action::Retry);
    pump(
        &engine,
        &mut manager,
        "the retried download ends",
        |manager| row(manager, "flaky name.txt").is_some_and(|row| row.state == State::Finished),
    );
    assert_eq!(
        std::fs::read(folder.path().join("flaky name.txt")).expect("the file"),
        file_bytes(0, SIZE),
        "the right bytes after a retry"
    );
    assert_eq!(seen.flaky_requests.load(Ordering::SeqCst), 2);

    // 5. Remove takes the row off and leaves the file; clear empties the list; the page that is
    // not a file is still a page.
    manager.press(&engine, failed.id, Action::Remove);
    assert!(row(&manager, "flaky name.txt").is_none());
    assert!(folder.path().join("flaky name.txt").is_file());
    manager.clear(preck_shell::window_kind::WindowKind::Ordinary);
    assert!(manager.list.is_empty());
    assert!(folder.path().join("whole.bin").is_file());
    engine.load(address("other"));
    let started = Instant::now();
    while title(&engine).as_deref() != Some("another page") {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the page did not load"
        );
        engine.spin();
        thread::sleep(Duration::from_millis(10));
    }
    assert!(engine.take_downloads().is_empty());

    // 6. A frame that is sandboxed without `allow-downloads` goes to a file by its script: the
    // server is asked for the file, and nothing is offered (rule DL1).
    engine.load(address("framed"));
    pump(&engine, &mut manager, "the frame asks for its file", |_| {
        seen.frame_file_requests.load(Ordering::SeqCst) > 0
    });
    let waited = Instant::now();
    pump(&engine, &mut manager, "a moment more", |_| {
        waited.elapsed() > Duration::from_secs(2)
    });
    assert!(
        manager.list.is_empty(),
        "no download from a sandboxed frame: {:?}",
        manager
            .list
            .all()
            .map(|row| row.name.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(title(&engine).as_deref(), Some("the framed page"));
    eprintln!("step 6, the sandboxed frame: nothing was offered");

    // 7. Two downloads of one name, both started before the first byte of either, are two
    // rows and two files: one does not write the other's `.part` or take its name (rule DL2).
    engine.load(address("same.bin"));
    pump(
        &engine,
        &mut manager,
        "the first of two starts",
        |manager| manager.list.all().count() == 1,
    );
    engine.load(address("same.bin"));
    pump(
        &engine,
        &mut manager,
        "the second of two starts",
        |manager| manager.list.all().count() == 2,
    );
    let mut names: Vec<_> = manager.list.all().map(|row| row.name.clone()).collect();
    names.sort();
    assert_eq!(names, ["same (1).bin", "same.bin"]);
    pump(&engine, &mut manager, "both end", |manager| {
        manager.list.all().all(|row| row.state == State::Finished)
    });
    for name in ["same.bin", "same (1).bin"] {
        assert_eq!(
            std::fs::read(folder.path().join(name)).expect("the file"),
            file_bytes(0, SAME_SIZE),
            "{name}"
        );
    }
    assert!(!folder.path().join("same.bin.part").exists());
}
