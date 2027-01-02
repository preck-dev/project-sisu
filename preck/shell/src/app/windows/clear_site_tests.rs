// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The windows' wiring of "Clear this site's cookies and data" (issue #2876, rules SD5 and SD7
//! of `docs/design/ux/site-button.md`): two ordinary windows and a private one show the same
//! site. The button is pressed in one window; the windows of its kind load the site's page
//! again, and the others keep what they have. The engine can be started once in a process, so
//! the test that needs it is this test program again. It needs no display.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use super::*;
use crate::panel::Control;
use crate::strings;

const TEST: &str = "app::windows::clear_site_tests::the_windows_of_one_kind_follow_a_clearing";
const RUN: &str = "PRECK_WINDOW_CLEAR_SITE_RUN";
const FOLDER: &str = "PRECK_WINDOW_CLEAR_SITE_FOLDER";

const KEPT: &str = "read|kept=yes|yes";
const NOTHING: &str = "read||none";

/// A server on the loopback address: `/set` keeps a cookie and a value in `localStorage`, and
/// any other page says in its title what it finds.
fn server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
                let mut first = String::new();
                if reader.read_line(&mut first).unwrap_or(0) == 0 {
                    return;
                }
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                }
                let script = if first.starts_with("GET /set ") {
                    "document.cookie = 'kept=yes; max-age=600'; \
                     localStorage.setItem('kept', 'yes'); document.title = 'set';"
                } else {
                    "document.title = 'read|' + document.cookie + '|' + \
                     (localStorage.getItem('kept') || 'none');"
                };
                let body =
                    format!("<!doctype html><title>pending</title><script>{script}</script>");
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// How many times the page of the window in this place has loaded.
fn loads(windows: &Windows, at: usize) -> u64 {
    let engine = windows.open[at].1.engine.as_ref().expect("an engine");
    engine.page_of(0).expect("the tab").loads
}

fn spin(windows: &mut Windows) {
    for (_, app) in &mut windows.open {
        let _ = app.pump();
    }
    std::thread::sleep(Duration::from_millis(10));
}

/// Waits until the page in this place has loaded more than `after` times and says `title`.
fn wait(windows: &mut Windows, at: usize, after: u64, title: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        spin(windows);
        let engine = windows.open[at].1.engine.as_ref().expect("an engine");
        let page = engine.page_of(0).expect("the tab");
        if page.loads > after && page.title.as_deref() == Some(title) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "window {at} did not say {title:?}: {page:?}"
        );
    }
}

fn go(windows: &mut Windows, at: usize, address: &str, title: &str) {
    let before = loads(windows, at);
    let engine = windows.open[at].1.engine.as_ref().expect("an engine");
    engine.load(Url::parse(address).expect("an address"));
    wait(windows, at, before, title);
}

/// Presses the button and "Clear" in the window in this place.
fn clear_in(windows: &mut Windows, at: usize) {
    let id = windows.open[at].0;
    // After a clearing the panel stays open (rule SD5).
    if !windows.open[at].1.site.is_open() {
        let _ = windows.open[at].1.toggle_site_panel();
    }
    for control in [Control::ClearData, Control::ClearConfirm] {
        let _ = windows.update(Routed::One(id, Message::PanelPressed(control)));
    }
}

/// The windows in `cleared` load the page again and find nothing; those in `left` are not
/// loaded again, and a load after that still finds what was kept.
fn follow(windows: &mut Windows, before: &[u64], cleared: &[usize], left: &[usize]) {
    for &at in cleared {
        wait(windows, at, before[at], NOTHING);
    }
    // A load that should not have been asked for gets the time to arrive.
    let settled = Instant::now() + Duration::from_secs(3);
    while Instant::now() < settled {
        spin(windows);
    }
    for &at in left {
        assert_eq!(loads(windows, at), before[at], "window {at} was loaded");
        windows.open[at]
            .1
            .engine
            .as_ref()
            .expect("an engine")
            .reload();
        wait(windows, at, before[at], KEPT);
    }
}

fn one_run(folder: &Path) {
    let server = server();
    let (set, show) = (format!("{server}/set"), format!("{server}/show"));
    let url = |address: &str| Url::parse(address).expect("an address");
    let (app, _) = App::boot(Options {
        profile: Some(folder.to_owned()),
        address: Some(set.clone()),
        ..Options::default()
    });
    assert!(app.engine.is_some(), "{:?}", app.problem);
    let (second, _) = app.another_at(url(&show), WindowKind::Ordinary);
    let (private, _) = app.another_at(url(&set), WindowKind::Private);
    let mut windows = Windows {
        open: [app, second, private]
            .into_iter()
            .map(|app| (window::Id::unique(), app))
            .collect(),
        stack: Vec::new(),
        ended: false,
        check: None,
        tabs_check: None,
        private_check: None,
    };
    wait(&mut windows, 0, 0, "set");
    wait(&mut windows, 2, 0, "set");
    for at in 0..3 {
        go(&mut windows, at, &show, KEPT);
    }

    // Cleared in an ordinary window.
    let before: Vec<u64> = (0..3).map(|at| loads(&windows, at)).collect();
    clear_in(&mut windows, 0);
    assert_eq!(said(&windows, 0), strings::site_cleared("127.0.0.1"));
    follow(&mut windows, &before, &[0, 1], &[2]);

    // And in the private window, with something kept in the ordinary ones again.
    go(&mut windows, 0, &set, "set");
    go(&mut windows, 0, &show, KEPT);
    go(&mut windows, 1, &show, KEPT);
    let before: Vec<u64> = (0..3).map(|at| loads(&windows, at)).collect();
    clear_in(&mut windows, 2);
    follow(&mut windows, &before, &[2], &[0, 1]);

    // The cookie file cannot be written: the window does not say that it is done (issue
    // #2931). A folder where the file is written beside the old one stands for a full disk.
    let file = find(folder, "cookie_jar.json").expect("the cookie file");
    std::fs::create_dir(file.with_extension("json.new")).expect("a folder in the way");
    clear_in(&mut windows, 0);
    assert_eq!(said(&windows, 0), strings::history::COOKIES_NOT_SAVED);
}

/// The line that the tab in front of the window in this place shows.
fn said(windows: &Windows, at: usize) -> String {
    let app = &windows.open[at].1;
    app.tabs.active().notice.clone().unwrap_or_default()
}

fn find(folder: &Path, name: &str) -> Option<std::path::PathBuf> {
    std::fs::read_dir(folder).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if path.is_dir() {
            find(&path, name)
        } else {
            (entry.file_name() == name).then_some(path)
        }
    })
}

#[test]
fn the_windows_of_one_kind_follow_a_clearing() {
    if std::env::var_os(RUN).is_some() {
        let folder = std::env::var(FOLDER).expect("the folder");
        one_run(Path::new(&folder));
        return;
    }
    let folder = tempfile::tempdir().expect("a folder");
    let status = Command::new(std::env::current_exe().expect("this program"))
        .args(["--exact", TEST, "--nocapture"])
        .env(RUN, "1")
        .env(FOLDER, folder.path())
        .status()
        .expect("started");
    assert!(status.success());
}
