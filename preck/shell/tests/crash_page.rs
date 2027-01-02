// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of a lost content process (issue #934): with the pages in content processes, the
//! process of one tab is ended from outside. The engine tells the window that the tab crashed and
//! shows the page for a crashed tab in it, the other tab goes on, and "reload" brings the page
//! back in a new process. It needs no display. The content processes are `preck-shell`, so that
//! its `--content-process` is what is tested.
//!
//! The engine starts once in a process, so what is done with it here is one test. The others
//! start `preck-shell` with and without the options and see whether it starts a content process.

use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::broken::failure::Kind;
use preck_shell::data_folder;
use preck_shell::engine::{Engine, run_pages_in_content_processes};
use preck_shell::notice::{self, Which};
use preck_shell::settings::window;
use servo::{Key, KeyState, KeyboardEvent};
use url::Url;

/// The method and path of each request, as the server saw them.
type Seen = Arc<Mutex<Vec<String>>>;

/// While set, the server does not answer for `/held`.
static HOLD: AtomicBool = AtomicBool::new(false);

fn serve(listener: TcpListener, seen: Seen) {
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
    let mut words = request_line.split_whitespace();
    let method = words.next().unwrap_or("");
    let path = words.next().unwrap_or("/");
    seen.lock().unwrap().push(format!("{method} {path}"));
    let title = path.trim_start_matches('/').to_owned();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') &&
            name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut sent = vec![0; length];
    if reader.read_exact(&mut sent).is_err() {
        return;
    }
    while title == "held" && HOLD.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(10));
    }
    let body = match title.as_str() {
        // A page that sends a form as soon as it is there.
        "form" => "<!doctype html><title>form</title>\
                   <form method=post action=/posted><input name=a value=b></form>\
                   <script>document.forms[0].submit()</script>"
            .to_owned(),
        "untitled" => "<!doctype html><p>page untitled</p>".to_owned(),
        // A page with a field, for what a person has typed in the tab beside the lost one.
        "second" => "<!doctype html><title>second</title>\
             <script>addEventListener('load', () => document.getElementById('f').focus())</script>\
             <p>page second</p><input id='f'>"
            .to_owned(),
        // The script in the head shows that scripts run: after a reload of the crash page too
        // (issue #1030).
        _ => format!(
            "<!doctype html><title>no script</title><script>document.title = '{title}'</script>\
             <p>page {title}</p>"
        ),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// The content processes that the process `parent_id` has started and that have not ended.
#[cfg(target_os = "linux")]
fn content_processes(parent_id: u32) -> Vec<u32> {
    let own = parent_id.to_string();
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").expect("/proc").flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        // "pid (name) state parent ...": the name can hold anything, so read after it.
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
fn content_processes(parent_id: u32) -> Vec<u32> {
    // PowerShell is a child of the test's process, and its command line holds the word that is
    // looked for. Only `preck-shell` is counted, so it is not.
    let question = format!(
        "Get-CimInstance Win32_Process -Filter 'ParentProcessId={parent_id}' | \
         Where-Object {{ $_.Name -eq 'preck-shell.exe' -and $_.CommandLine -like '*--content-process*' }} | \
         ForEach-Object {{ $_.ProcessId }}"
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

/// Ends the content process `pid`. It may have ended by itself since it was listed: a process
/// with no page left does so.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn end(pid: u32) {
    let number = pid.to_string();
    let status = if cfg!(target_os = "windows") {
        Command::new("taskkill")
            .args(["/F", "/PID", &number])
            .status()
    } else {
        Command::new("kill").args(["-KILL", &number]).status()
    };
    if status.expect("a program that ends a process").success() {
        return;
    }
    let started = Instant::now();
    while content_processes(std::process::id()).contains(&pid) {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the content process {pid} could not be ended"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// Makes the content process `pid` crash, as a fault of its own would.
#[cfg(target_os = "linux")]
fn crash_in(pid: u32) {
    let status = Command::new("kill")
        .args(["-SEGV", &pid.to_string()])
        .status();
    assert!(status.expect("kill").success());
}

/// As above: a thread is started in it at an address where there is no code. (The breakpoint of
/// `DebugBreakProcess` does nothing in a process that no debugger watches.)
#[cfg(target_os = "windows")]
fn crash_in(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        CreateRemoteThread, LPTHREAD_START_ROUTINE, OpenProcess, PROCESS_ALL_ACCESS,
    };

    // SAFETY: the calls take numbers, null pointers and the handles that they give. The
    // address is not called in this process; in the other one the call of it is the fault.
    unsafe {
        let process = OpenProcess(PROCESS_ALL_ACCESS, 0, pid);
        assert!(!process.is_null(), "the content process cannot be opened");
        let nowhere = std::mem::transmute::<usize, LPTHREAD_START_ROUTINE>(1);
        let thread = CreateRemoteThread(
            process,
            std::ptr::null(),
            0,
            nowhere,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
        );
        assert!(!thread.is_null(), "no thread in it");
        CloseHandle(thread);
        CloseHandle(process);
    }
}

fn until(engine: &Engine, what: &str, done: impl Fn(&Engine) -> bool) {
    let started = Instant::now();
    while !done(engine) {
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "{what}: {:?}",
            (0..engine.tab_count())
                .map(|index| engine.page_of(index))
                .collect::<Vec<_>>()
        );
        engine.spin();
        thread::sleep(Duration::from_millis(10));
    }
}

fn loaded(engine: &Engine, index: usize, title: &str) -> bool {
    engine
        .page_of(index)
        .is_some_and(|page| page.loaded && page.title.as_deref() == Some(title))
}

/// What the text of the page that is shown is.
fn text(engine: &Engine) -> String {
    ask(engine, "document.body.textContent")
}

/// Presses `letter` on the page that is shown, and waits until its field holds `value`.
fn type_into_field(engine: &Engine, letter: &str, value: &str) {
    until(engine, "the field has the keyboard", |engine| {
        ask(engine, "document.activeElement.localName") == "input"
    });
    for state in [KeyState::Down, KeyState::Up] {
        let key = Key::Character(letter.to_owned());
        engine.key(KeyboardEvent::from_state_and_key(state, key));
    }
    until(engine, value, |engine| {
        ask(engine, "document.querySelector('input').value") == value
    });
}

/// What the page that is shown answers to `script`.
fn ask(engine: &Engine, script: &str) -> String {
    engine.read(script);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(30) {
        engine.spin();
        if let Some(text) = engine.take_read().into_iter().next() {
            return text;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("the page did not answer");
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn a_tab_whose_content_process_ends_shows_that_it_crashed_and_the_other_goes_on() {
    run_pages_in_content_processes(Some(env!("CARGO_BIN_EXE_preck-shell").into()));
    // Under the system's lockdown too where the run asks for it.
    processes::as_asked();

    // Issue #2797: what a crashed content process leaves is written by this process.
    let profile = tempfile::tempdir().expect("a profile");
    preck_shell::crash::keep_in(profile.path());

    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    let seen = Seen::default();
    let record = seen.clone();
    thread::spawn(move || serve(listener, record));
    let address = |title: &str| Url::parse(&format!("http://127.0.0.1:{port}/{title}")).unwrap();

    let mut engine = Engine::new(|| {}, PhysicalSize::new(800, 600), 1.0, address("first"))
        .expect("the engine starts");
    until(&engine, "the first page", |engine| {
        loaded(engine, 0, "first")
    });
    let own = std::process::id();
    let of_first = content_processes(own);
    assert_eq!(of_first.len(), 1, "the page runs in a process of its own");

    engine.open_tab(address("second"));
    until(&engine, "the second page", |engine| {
        loaded(engine, 1, "second")
    });
    assert_eq!(content_processes(own).len(), 2, "one process for each tab");
    // Issue #2584: what is typed in the other tab is not lost with this one's process.
    engine.select_tab(1);
    type_into_field(&engine, "a", "a");
    engine.select_tab(0);

    crash_in(of_first[0]);
    until(&engine, "the first tab is told of the crash", |engine| {
        engine.page_of(0).is_some_and(|page| page.crashed.is_some())
    });
    // Issue #2797: the trace of that crash, with its places, and nothing of the page.
    let file = profile
        .path()
        .join(preck_shell::crash::FOLDER)
        .join(preck_shell::crash::file_name(1));
    let trace = || std::fs::read_to_string(&file).unwrap_or_default();
    let kind = if cfg!(windows) {
        "exception 0xc0000005"
    } else {
        "signal 11"
    };
    // The places in this program are not known to the test, whose own program is another, and
    // are written as `?` here. Those of the system's libraries are known.
    until(&engine, "the trace of the crash", |_| {
        trace().contains("   0: ")
    });
    let trace = trace();
    assert!(
        trace.contains(&format!("process: content\nkind: {kind}\nplaces:\n   0: ")),
        "{trace}"
    );
    assert!(!trace.contains(['/', '\\']), "{trace}");
    // A read that is sent before the crash page is there can find a page whose process has
    // ended. It is answered with an error, and `until` asks again.
    let shown = |engine: &Engine| {
        let text = text(engine);
        text.contains("content process of this page")
    };
    until(&engine, "the page for a crashed tab", shown);
    // Issue #1378: the window shows its own page over the engine's, and the address and the
    // tab's name stay.
    let page = engine.page();
    assert_eq!(page.url.as_deref(), Some(address("first").as_str()));
    assert_eq!(page.title.as_deref(), Some("first"), "{page:?}");
    let screen = notice::State::default()
        .screen(&page)
        .expect("the window's page for a crash");
    assert_eq!(screen.which, Which::Failure(Kind::Crash));

    engine.select_tab(1);
    let other = engine.page();
    assert!(other.crashed.is_none(), "{other:?}");
    assert_eq!(text(&engine), "page second");
    // The field still holds what was typed, and goes on taking keys.
    type_into_field(&engine, "b", "ab");
    engine.load(address("third"));
    until(&engine, "the other tab loads another page", |engine| {
        loaded(engine, 1, "third")
    });

    engine.select_tab(0);
    engine.reload();
    until(&engine, "the first page is back", |engine| {
        engine.page().crashed.is_none() &&
            loaded(engine, 0, "first") &&
            text(engine) == "page first"
    });

    // Asking for another address leaves the crash too.
    for pid in content_processes(own) {
        end(pid);
    }
    until(&engine, "the tab is told of the second crash", |engine| {
        engine.page().crashed.is_some()
    });
    until(&engine, "the page for a crashed tab again", shown);
    engine.load(address("fourth"));
    until(&engine, "another page after a crash", |engine| {
        engine.page().crashed.is_none() && loaded(engine, 0, "fourth")
    });

    // An empty page is not fetched, but the page for its crash is.
    engine.load(Url::parse("about:blank").unwrap());
    until(&engine, "an empty page", |engine| text(engine).is_empty());
    for pid in content_processes(own) {
        end(pid);
    }
    until(&engine, "the tab is told of the third crash", |engine| {
        engine.page().crashed.is_some()
    });
    until(&engine, "the page for a crashed empty page", shown);

    // Issue #1155: what is asked for right after the crash, before the page for a crashed tab
    // is there, is done too.
    // Only the process of the page shown may be ended. The loss of any other that holds a page
    // of the tab, one in the history or one on its way out, is reported for the tab a second
    // time, perhaps after the next address has been asked for. So a new tab takes over, which
    // has no page for a crashed tab in its history, and each time the processes that pages
    // have left are waited for.
    let alone = engine.open_tab(address("alone"));
    engine.select_tab(alone);
    until(&engine, "a tab of its own", |engine| {
        loaded(engine, alone, "alone")
    });
    assert!(engine.close_tab(1, 0));
    assert!(engine.close_tab(0, 0));
    let crash = |engine: &Engine| {
        until(engine, "one content process", |_| {
            content_processes(own).len() == 1
        });
        for pid in content_processes(own) {
            end(pid);
        }
        until(engine, "the tab is told of a crash", |engine| {
            engine.page().crashed.is_some()
        });
    };
    let show = |engine: &Engine, title: &str| {
        until(engine, title, |engine| {
            engine.page().crashed.is_none() &&
                loaded(engine, 0, title) &&
                text(engine) == format!("page {title}")
        });
    };
    for round in 0..50 {
        let title = format!("address{round}");
        crash(&engine);
        engine.load(address(&title));
        show(&engine, &title);
    }
    crash(&engine);
    engine.reload();
    show(&engine, "address49");
    crash(&engine);
    engine.go_back();
    show(&engine, "address48");
    engine.go_forward();
    show(&engine, "address49");
    // The page that was lost is in the history behind the address that took its place.
    crash(&engine);
    engine.load(address("after"));
    show(&engine, "after");
    engine.go_back();
    show(&engine, "address49");

    // Issue #1378: every tab whose process ends shows the crash, and keeps its name.
    let second = engine.open_tab(address("beside"));
    engine.select_tab(second);
    until(&engine, "a second tab", |engine| {
        loaded(engine, second, "beside")
    });
    for pid in content_processes(own) {
        end(pid);
    }
    until(&engine, "both tabs are told of a crash", |engine| {
        (0..engine.tab_count()).all(|index| {
            engine
                .page_of(index)
                .is_some_and(|page| page.crashed.is_some())
        })
    });
    until(&engine, "the page for a crashed tab in the second", shown);
    assert_eq!(engine.page().title.as_deref(), Some("beside"));
    engine.select_tab(0);
    assert_eq!(engine.page().title.as_deref(), Some("address49"));

    // A name that was kept does not stay on a page that has none.
    engine.load(address("untitled"));
    until(&engine, "a page with no title", |engine| {
        text(engine) == "page untitled" &&
            engine.page().loaded &&
            engine.page().title.as_deref() != Some("address49")
    });

    // A page that something other than the window asks for is no longer the one that crashed.
    engine.load(address("form"));
    until(&engine, "the answer to a form", |engine| {
        loaded(engine, 0, "posted") && text(engine) == "page posted"
    });
    for pid in content_processes(own) {
        end(pid);
    }
    until(&engine, "a crash of the answer to a form", |engine| {
        engine.page().crashed.is_some()
    });
    until(&engine, "the page for that crash", shown);
    // "Try again" is a reload: it asks for the address and does not send the form again (#926).
    seen.lock().unwrap().clear();
    engine.reload();
    until(&engine, "the address of the answer again", |engine| {
        engine.page().crashed.is_none() &&
            loaded(engine, 0, "posted") &&
            text(engine) == "page posted"
    });
    let asked: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|request| !request.ends_with("/favicon.ico"))
        .cloned()
        .collect();
    assert_eq!(asked, ["GET /posted"]);

    for pid in content_processes(own) {
        end(pid);
    }
    until(&engine, "a last crash", |engine| {
        engine.page().crashed.is_some()
    });
    until(&engine, "the page for the last crash", shown);
    engine.read("location.href = '/elsewhere'");
    until(
        &engine,
        "another page that was not asked for here",
        |engine| {
            engine.page().crashed.is_none() &&
                loaded(engine, 0, "elsewhere") &&
                text(engine) == "page elsewhere"
        },
    );

    // The window's page stays while what "Try again" asks for is on its way, and after Stop:
    // the engine's page for the crash is behind it.
    engine.load(address("held"));
    until(&engine, "a page that can be held back", |engine| {
        loaded(engine, 0, "held") && text(engine) == "page held"
    });
    for pid in content_processes(own) {
        end(pid);
    }
    until(&engine, "a crash of that page", |engine| {
        engine.page().crashed.is_some()
    });
    until(&engine, "the page for that crash", shown);
    let covered = |engine: &Engine| {
        notice::State::default()
            .screen(&engine.page())
            .is_some_and(|screen| screen.which == Which::Failure(Kind::Crash))
    };
    let spin_a_while = |engine: &Engine| {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(1) {
            engine.spin();
            thread::sleep(Duration::from_millis(10));
        }
    };
    let try_again_held_back = |engine: &Engine| {
        HOLD.store(true, Ordering::SeqCst);
        seen.lock().unwrap().clear();
        engine.reload();
        until(engine, "the request that is held back", |_| {
            seen.lock()
                .unwrap()
                .iter()
                .any(|request| request == "GET /held")
        });
        spin_a_while(engine);
        assert!(covered(engine), "{:?}", engine.page());
    };
    try_again_held_back(&engine);
    engine.stop();
    spin_a_while(&engine);
    assert!(covered(&engine), "{:?}", engine.page());
    // The answer to the load that was stopped goes nowhere.
    HOLD.store(false, Ordering::SeqCst);
    spin_a_while(&engine);
    assert!(covered(&engine), "{:?}", engine.page());
    try_again_held_back(&engine);
    HOLD.store(false, Ordering::SeqCst);
    until(&engine, "the answer that was held back", |engine| {
        engine.page().crashed.is_none() && loaded(engine, 0, "held") && text(engine) == "page held"
    });
}

/// `preck-shell --multiprocess` runs its pages in content processes, each of them the program
/// itself started again. The run with no window is used, so this needs no display either. The run
/// takes a few seconds and can be over before a list of processes has been read (issue #1217), so
/// the processes are not looked for: the run is let come to its end, which it does with success
/// only if its pages loaded, and the engine's log names each process that it started.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn the_option_multiprocess_starts_a_content_process() {
    check_location_with(&["--multiprocess"], true);
}

/// Issue #2584: with no option, pages run in content processes on Windows and nowhere else, and
/// `--one-process` keeps them in the program's own process, as the switch in Settings does.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn without_an_option_content_processes_are_used_on_windows_only() {
    check_location_with(&[], cfg!(windows));
    check_location_with(&["--one-process"], false);

    // The switch turned off, as Settings keeps it for the next start.
    let account = tempfile::tempdir().expect("a folder for the account");
    let folder = data_folder::default_folder(|name| account_variable(name, account.path()))
        .expect("the folder of the account");
    let mut loaded = window::load(Some(&folder), None, &Default::default());
    let mut profile = loaded.profile.clone();
    profile
        .own
        .insert("pages.separate_processes".to_owned(), "off".to_owned());
    loaded.keep(&profile);
    check_location_in(account.path(), &[], false);
}

/// The variable that names where the account's data is, set to `account`.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn account_variable(name: &str, account: &Path) -> Option<OsString> {
    (name == ACCOUNT_VARIABLE).then(|| account.into())
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
const ACCOUNT_VARIABLE: &str = if cfg!(windows) {
    "LOCALAPPDATA"
} else {
    "XDG_DATA_HOME"
};

/// `preck-shell --sandbox` alone runs its pages in content processes, and on Linux they say that
/// they are locked down. (The Windows lockdown writes no line.)
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn the_option_sandbox_starts_a_locked_down_content_process() {
    let written = check_location_with(&["--sandbox"], true);
    if cfg!(target_os = "linux") {
        assert!(
            written.contains("preck-lockdown: content process "),
            "no content process said that it is locked down:\n{written}"
        );
    }
}

/// Runs `preck-shell --check-location` with `options` and returns what it wrote to stderr, after
/// requiring that it ended with success and that it started a content process if
/// `content_process` says so, and none if not. The run has an account's folder of its own, with
/// no settings in it, so that those of whoever runs the test are not read.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn check_location_with(options: &[&str], content_process: bool) -> String {
    let account = tempfile::tempdir().expect("a folder for the account");
    check_location_in(account.path(), options, content_process)
}

/// [`check_location_with`] with `account` as the folder of the account's data.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn check_location_in(account: &Path, options: &[&str], content_process: bool) -> String {
    // A file and not a pipe: nothing has to read it while the browser runs, and a content process
    // that outlives the browser holds nothing up.
    let log = account.join("stderr");
    let mut shell = Command::new(env!("CARGO_BIN_EXE_preck-shell"))
        .arg("--check-location")
        .args(options)
        .env("RUST_LOG", "preck::window=info")
        .env(ACCOUNT_VARIABLE, account)
        .stdout(Stdio::null())
        .stderr(File::create(&log).expect("a file for what preck-shell writes"))
        .spawn()
        .expect("preck-shell starts");
    let started = Instant::now();
    let ended = loop {
        if let Some(status) = shell.try_wait().expect("the state of preck-shell") {
            break Some(status);
        }
        if started.elapsed() > Duration::from_secs(90) {
            break None;
        }
        thread::sleep(Duration::from_millis(10));
    };
    let waited = started.elapsed();
    if ended.is_none() {
        let _ = shell.kill();
        let _ = shell.wait();
    }
    let written = std::fs::read(&log).expect("what preck-shell wrote");
    let written = String::from_utf8_lossy(&written);
    let seen = written
        .lines()
        .any(|line| line.contains("is started for ScriptEventLoop"));
    let state = match ended {
        Some(status) => format!("had ended ({status})"),
        None => "was still running".to_owned(),
    };
    assert!(
        seen == content_process && ended.is_some_and(|status| status.success()),
        "with {options:?}, content process seen: {seen}, expected: {content_process}. After \
         {waited:?} preck-shell {state}. It wrote to stderr:\n{written}"
    );
    written.into_owned()
}
