// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of what an assistive tool is given when a tab goes (issue #2304): a tab that is
//! closed, a page whose process is lost, and a navigation in the middle of moving a tab to
//! another window. The trees are the engine's own. They are handed, after the window's tree, to
//! AccessKit's reader through the check of the window (`page_tree::Reader`), as the window hands
//! them to the system's adapter: the reader ends the test if the check lets through what it
//! cannot take, and the page that is shown in the end must be found in it. It needs no display.
//! The content processes are `preck-shell`.
//!
//! The engine starts once in a process, so the three are one test.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[path = "support/processes.rs"]
mod processes;

use accesskit::{TreeId, TreeUpdate};
use dpi::PhysicalSize;
use preck_shell::access::{self, Layout, PageTree, State};
use preck_shell::engine::{Engine, run_pages_in_content_processes};
use preck_shell::page_tree::Reader;
use preck_shell::window_kind::WindowKind;
use url::Url;

/// While set, the server does not answer for `/held`.
static HOLD: AtomicBool = AtomicBool::new(true);

fn answer(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
    let title = path.trim_start_matches('/').to_owned();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    while title == "held" && HOLD.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(10));
    }
    // The paragraph changes all the time, so that there is always something on the way.
    let body = format!(
        "<!doctype html><title>{title}</title><h1>Heading {title}</h1><p id=count>0</p>\
         <script>let n = 0; setInterval(() => count.textContent = ++n, 20)</script>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// What one window hands to its adapter.
struct Told {
    reader: Reader,
    page: Option<TreeId>,
}

fn window_tree(page: Option<TreeId>, shown: bool) -> TreeUpdate {
    access::build(
        &State {
            tabs: vec!["a tab".to_owned()],
            page_tree: page.map(|id| PageTree {
                id,
                sent: false,
                shown,
            }),
            ..State::default()
        },
        &Layout::default(),
    )
}

impl Told {
    fn new() -> Told {
        Told {
            reader: Reader::new(window_tree(None, true)),
            page: None,
        }
    }

    /// What the window does when another page is shown, or a tool first asks.
    fn join(&mut self, engine: &Engine) {
        self.page = engine.start_page_tree();
        assert!(self.page.is_some(), "the engine builds no tree of the page");
        self.window(true);
    }

    fn window(&mut self, shown: bool) {
        assert!(self.reader.apply(window_tree(self.page, shown)));
    }

    /// Hands over what the engine has sent.
    fn pump(&mut self, engine: &Engine) {
        engine.spin();
        for update in engine.take_tree_updates() {
            self.reader.apply(update);
        }
    }

    fn finds(&self, title: &str) -> bool {
        self.reader.facts().headings == [format!("Heading {title}")]
    }

    fn until_it_finds(&mut self, engine: &Engine, title: &str) {
        until(engine, &format!("the heading of {title}"), |engine| {
            self.pump(engine);
            self.finds(title)
        });
    }
}

fn until(engine: &Engine, what: &str, mut done: impl FnMut(&Engine) -> bool) {
    let started = Instant::now();
    while !done(engine) {
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "{what}: {:?}",
            engine.page()
        );
        engine.spin();
        thread::sleep(Duration::from_millis(10));
    }
}

/// The content processes that this test has started and that have not ended.
#[cfg(target_os = "linux")]
fn content_processes() -> Vec<u32> {
    let own = std::process::id().to_string();
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").expect("/proc").flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let parent = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().nth(1));
        let line = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
        if parent == Some(&own) &&
            line.split(|byte| *byte == 0)
                .any(|argument| argument == b"--content-process")
        {
            found.push(pid);
        }
    }
    found
}

#[cfg(target_os = "windows")]
fn content_processes() -> Vec<u32> {
    let question = format!(
        "Get-CimInstance Win32_Process -Filter 'ParentProcessId={}' | \
         Where-Object {{ $_.Name -eq 'preck-shell.exe' -and $_.CommandLine -like '*--content-process*' }} | \
         ForEach-Object {{ $_.ProcessId }}",
        std::process::id()
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &question])
        .output()
        .expect("PowerShell");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .filter_map(|pid| pid.parse().ok())
        .collect()
}

/// Ends a content process. One with no page left may have ended by itself.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn end(pid: u32) {
    let number = pid.to_string();
    let _ = if cfg!(target_os = "windows") {
        Command::new("taskkill")
            .args(["/F", "/PID", &number])
            .status()
    } else {
        Command::new("kill").args(["-KILL", &number]).status()
    }
    .expect("a program that ends a process");
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn a_closed_tab_a_crash_and_a_navigation_during_a_move_leave_the_page_that_is_shown() {
    run_pages_in_content_processes(Some(env!("CARGO_BIN_EXE_preck-shell").into()));
    processes::as_asked();

    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || answer(stream));
        }
    });
    let address = |title: &str| Url::parse(&format!("http://127.0.0.1:{port}/{title}")).unwrap();
    let size = PhysicalSize::new(800, 600);

    let mut engine = Engine::new(|| {}, size, 1.0, address("first")).expect("the engine starts");
    engine.open_tab(address("second"));
    let mut told = Told::new();
    told.join(&engine);
    told.until_it_finds(&engine, "first");

    // A tab is closed while updates of its page are on the way to the window.
    let mut late = Vec::new();
    until(&engine, "an update of the first page", |engine| {
        late.extend(engine.take_tree_updates());
        !late.is_empty()
    });
    assert!(engine.close_tab(0, 0));
    told.join(&engine);
    for update in late {
        assert!(
            !told.reader.apply(update),
            "a tree of the closed tab was taken"
        );
    }
    told.until_it_finds(&engine, "second");

    // The process of the page is lost: the window shows its own page over the engine's, and
    // the page's after a reload.
    for pid in content_processes() {
        end(pid);
    }
    until(&engine, "the tab is told of the crash", |engine| {
        told.pump(engine);
        engine.page().crashed.is_some()
    });
    told.window(false);
    for _ in 0..50 {
        told.pump(&engine);
        thread::sleep(Duration::from_millis(10));
    }
    engine.reload();
    until(&engine, "the page is back", |engine| {
        told.pump(engine);
        engine.page().crashed.is_none()
    });
    told.window(true);
    told.until_it_finds(&engine, "second");

    // A tab moves to another window while it loads another page.
    let mut other = engine
        .another_window(size, 1.0, address("other"), WindowKind::Ordinary)
        .expect("a second window");
    let mut told_other = Told::new();
    told_other.join(&other);
    told_other.until_it_finds(&other, "other");

    engine.open_tab(address("moving"));
    engine.select_tab(1);
    told.join(&engine);
    told.until_it_finds(&engine, "moving");
    engine.load(address("held"));
    until(&engine, "the load has begun", |engine| {
        told.pump(engine);
        engine.is_loading()
    });
    assert!(engine.move_tab_to(1, 0, &mut other), "the tab moves");
    told.join(&engine);
    other.select_tab(1);
    told_other.join(&other);
    HOLD.store(false, Ordering::SeqCst);
    told_other.until_it_finds(&other, "held");
    told.until_it_finds(&engine, "second");
    for _ in 0..50 {
        told.pump(&engine);
        told_other.pump(&other);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(told_other.finds("held"));
    assert!(told.finds("second"));
}
