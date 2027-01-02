// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of clearing one site's cookies and data (issue #2876, rules SD1, SD2, SD5, SD7
//! and test ST7 of `docs/design/ux/site-button.md`). One server on two loopback addresses is two
//! sites. Both are visited and keep a cookie and a value in `localStorage`. The panel's question
//! is answered by the site button's own code (`SiteState`, as the window does): "Cancel" and a
//! clearing for private pages change nothing; "Clear" takes the cookie and the value of the one
//! site, loads its pages in both tabs again, and leaves the tab of the other site alone. A second
//! run of the engine on the same folder, as after a restart, finds the same.
//!
//! Each site also has two files that may be cached for ten minutes. The server numbers its
//! answers, so a page that reads the number of an earlier answer got the file from the cache.
//! One file of the cleared site is read again at once, the other only after the restart.
//!
//! The engine can be started once in a process, so each run is this test program again, told by
//! a variable what to do. It needs no display.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::engine::Engine;
use preck_shell::panel::Control;
use preck_shell::site_state::{Pressed, SiteState};
use preck_shell::switch::Blocker;
use preck_shell::window_kind::WindowKind;
use url::Url;

const TEST: &str = "one_site_is_cleared_and_the_other_keeps_what_it_has";
const RUN: &str = "PRECK_CLEAR_SITE_RUN";
const FOLDER: &str = "PRECK_CLEAR_SITE_FOLDER";
const PORT: &str = "PRECK_CLEAR_SITE_PORT";

const KEPT: &str = "read|cookie=kept=yes|local=yes";
const NOTHING: &str = "read|cookie=|local=none";
const READ_A: &str =
    "fetch('/file-a').then((r) => r.text()).then((t) => document.title = 'a=' + t);";
const READ_B: &str =
    "fetch('/file-b').then((r) => r.text()).then((t) => document.title = 'b=' + t);";

fn answer(mut stream: TcpStream, files_sent: &AtomicUsize) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    let path = request_line.split_whitespace().nth(1);
    if path.is_some_and(|path| path.starts_with("/file-")) {
        let number = (files_sent.fetch_add(1, Ordering::SeqCst) + 1).to_string();
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: max-age=600\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{number}",
            number.len()
        );
        return;
    }
    let (cookie, script) = match path {
        Some("/set") => (
            "Set-Cookie: kept=yes; Max-Age=600\r\n",
            "localStorage.setItem('kept', 'yes'); document.title = 'set';",
        ),
        Some("/read-a") => ("", READ_A),
        Some("/read-b") => ("", READ_B),
        _ => (
            "",
            "var v = localStorage.getItem('kept'); \
             document.title = 'read|cookie=' + document.cookie + '|local=' + (v || 'none');",
        ),
    };
    let body = format!(
        "<!doctype html><html><head><title>pending</title></head><body>\
         <script>{script}</script></body></html>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n{cookie}\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn serve(listener: TcpListener) {
    // Each site counts the files it sends.
    let files_sent = Arc::new(AtomicUsize::new(0));
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let files_sent = files_sent.clone();
            thread::spawn(move || answer(stream, &files_sent));
        }
    });
}

/// How many times the tab's page has loaded.
fn loads(engine: &Engine, tab: usize) -> u64 {
    engine.page_of(tab).expect("the tab").loads
}

/// Waits until the tab has loaded more than `after` times and says `title`.
fn wait(engine: &Engine, tab: usize, after: u64, title: &str) {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(60) {
        engine.spin();
        let page = engine.page_of(tab).expect("the tab");
        assert!(page.crashed.is_none(), "{:?}", page.crashed);
        if page.loads > after && page.title.as_deref() == Some(title) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("tab {tab} did not say {title:?}: {:?}", engine.page_of(tab));
}

/// Loads `address` in the first tab, which is the one that is shown.
fn go(engine: &Engine, address: &str, title: &str) {
    let before = loads(engine, 0);
    engine.load(Url::parse(address).expect("an address"));
    wait(engine, 0, before, title);
}

fn one_run(run: &str, folder: &Path, port: &str) {
    let first = format!("http://127.0.0.1:{port}");
    let second = format!("http://127.0.0.2:{port}");
    processes::as_asked();
    let mut engine = Engine::with_storage(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        Url::parse("about:blank").expect("an address"),
        None,
        None,
        false,
        Some(folder.to_owned()),
    )
    .unwrap_or_else(|error| panic!("{}", error.0));
    if run == "after-a-restart" {
        go(&engine, &format!("{first}/show"), NOTHING);
        go(&engine, &format!("{second}/show"), KEPT);
        // The file that was not read again since "Clear" is not brought back.
        go(&engine, &format!("{first}/read-b"), "b=4");
        return;
    }

    go(&engine, &format!("{first}/set"), "set");
    go(&engine, &format!("{second}/set"), "set");
    // Both files of both sites are sent once, and then come from the cache.
    for site in [&first, &second] {
        go(&engine, &format!("{site}/read-a"), "a=1");
        go(&engine, &format!("{site}/read-b"), "b=2");
        go(&engine, &format!("{site}/read-a"), "a=1");
    }
    let page = format!("{first}/show");
    go(&engine, &page, KEPT);
    // Behind it: a tab of the other site, and a second tab of the first.
    let other = engine.open_tab(Url::parse(&format!("{second}/show")).expect("an address"));
    let behind = engine.open_tab(Url::parse(&page).expect("an address"));
    wait(&engine, other, 0, KEPT);
    wait(&engine, behind, 0, KEPT);

    let mut site = SiteState::new(Blocker::Off, None);
    site.open_panel();
    // "Cancel", and a clearing of what private pages keep: nothing of it goes.
    assert_eq!(site.press(Control::ClearData, &page), Pressed::Nothing);
    assert_eq!(site.press(Control::ClearCancel, &page), Pressed::Nothing);
    engine.clear_site("127.0.0.1", WindowKind::Private);
    let before = loads(&engine, 0);
    engine.reload();
    wait(&engine, 0, before, KEPT);

    assert_eq!(site.press(Control::ClearData, &page), Pressed::Nothing);
    let Pressed::Clear(name) = site.press(Control::ClearConfirm, &page) else {
        panic!("\"Clear\" did not ask for the site to be cleared");
    };
    assert_eq!(name, "127.0.0.1");
    let (shown, second_tab, left) = (
        loads(&engine, 0),
        loads(&engine, behind),
        loads(&engine, other),
    );
    engine.clear_site(&name, WindowKind::Ordinary);
    engine.reload_site(&name);
    wait(&engine, 0, shown, NOTHING);
    wait(&engine, behind, second_tab, NOTHING);
    assert_eq!(loads(&engine, other), left, "the other site's page stays");
    go(&engine, &format!("{second}/show"), KEPT);
    go(&engine, &format!("{first}/read-a"), "a=3");
    go(&engine, &format!("{second}/read-a"), "a=1");
    go(&engine, &format!("{second}/read-b"), "b=2");
}

#[test]
fn one_site_is_cleared_and_the_other_keeps_what_it_has() {
    if let Ok(run) = std::env::var(RUN) {
        let folder = std::env::var(FOLDER).expect("the folder");
        let port = std::env::var(PORT).expect("the server");
        one_run(&run, Path::new(&folder), &port);
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    serve(TcpListener::bind(("127.0.0.2", port)).expect("the same port on 127.0.0.2"));
    serve(listener);
    let folder = tempfile::tempdir().expect("a folder");
    for run in ["clear", "after-a-restart"] {
        let status = Command::new(std::env::current_exe().expect("this program"))
            .args(["--exact", TEST, "--nocapture"])
            .env(RUN, run)
            .env(FOLDER, folder.path())
            .env(PORT, port.to_string())
            .status()
            .expect("started");
        assert!(status.success(), "the run {run:?} failed");
    }
}
