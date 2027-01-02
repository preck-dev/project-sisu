/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Unit tests exercising Servo API functionality with multiprocess mode enabled.
//!
//! Since all Servo tests must run serially on the same thread, it is important
//! that tests never panic. In order to ensure this, use `anyhow::ensure!` instead
//! of `assert!` for test assertions. `ensure!` will produce a `Result::Err` in
//! place of panicking.
//!
//! Servo can only be started once in a process, so the test program runs the one test that is
//! named on its command line, as `nextest` does, and runs each test in a program of its own when
//! none is named.
//!
//! Each test, or group of tests, has a file of its own in `multiprocess/`, with its own imports
//! and its own `tests!` line. A new file adds one line below, in its place by name; a new test in
//! a file that is there adds none. What several files use is in this file.

/// The tests of one file, by the name `nextest` gives them.
struct Tests(&'static [(&'static str, fn())]);

inventory::collect!(Tests);

/// Names the tests of a file to this program.
macro_rules! tests {
    ($($(#[$attribute:meta])* $test:ident),+ $(,)?) => {
        inventory::submit! {
            crate::Tests(&[$($(#[$attribute])* (stringify!($test), $test)),+])
        }
    };
}

mod common;

// `mod multiprocess { .. }`, one module for each file of `multiprocess/`: `../build.rs` writes it,
// so a new file needs no line here. `etc/ci/check_multiprocess_tests.py` (the Style check) fails for
// a test that its file does not name in `tests!`.
include!(concat!(env!("OUT_DIR"), "/multiprocess_files.rs"));

use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use servo::profile_traits::mem::MemoryReportResult;
use servo::{ContentProcessParameters, JSValue, run_content_process};
use servo_base::generic_channel::GenericCallback;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};

/// The name of the environment variable that tells a content process where to write down its
/// process id. The content processes of a test are this program again, and they inherit it.
const CONTENT_PROCESS_LIST_VARIABLE: &str = "SERVO_TEST_CONTENT_PROCESS_LIST";

/// With a file of this name in the list of content processes, a content process reports its panics
/// to the constellation through its log, as `servoshell`'s content processes do. (A content
/// process is given only the environment variables on a written list, so it is told by a file.)
const LOG_PANICS_FILE: &str = "log-panics";

/// With [`LOG_PANICS_FILE`], each content process also writes its panics to a file of its own in
/// the list, named this and its process id: a panic off the script thread names no event loop, so
/// the embedder is not told of it.
const PANICS_FILE_PREFIX: &str = "panics-";

/// The process ids that the content processes started so far have written down (see
/// [`write_down_content_process`]), in the order they were started.
fn content_processes(list: &Path) -> Vec<u32> {
    let mut found: Vec<(std::time::SystemTime, u32)> = std::fs::read_dir(list)
        .expect("The list of content processes should be readable")
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let pid = entry
                .file_name()
                .to_str()?
                .split('.')
                .next()?
                .parse()
                .ok()?;
            Some((entry.metadata().ok()?.modified().ok()?, pid))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, pid)| pid).collect()
}

/// The processes that have written themselves down since `before` was read, in the order they were
/// started. One of them may have the id of an ended process of `before`: Windows soon gives an id
/// out again (issue #2816). So one entry is taken away for each of `before`, not every entry with
/// its id.
fn content_processes_since(list: &Path, before: &[u32]) -> Vec<u32> {
    let mut since = content_processes(list);
    let all = since.clone();
    for (index, old) in before.iter().enumerate() {
        if all.iter().filter(|pid| *pid == old).count() >
            before.iter().filter(|pid| *pid == old).count() &&
            !before[..index].contains(old)
        {
            eprintln!("REUSED-ID {old}");
        }
        if let Some(at) = since.iter().position(|process| process == old) {
            since.remove(at);
        }
    }
    since
}

/// End a process at once, without any chance to say goodbye (`SIGKILL`; `taskkill /F` on Windows).
fn kill(pid: u32) {
    #[cfg(unix)]
    let status = Command::new("kill").args(["-9", &pid.to_string()]).status();
    #[cfg(windows)]
    let status = Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .status();
    assert!(
        status.is_ok_and(|status| status.success()),
        "Could not kill process {pid}"
    );
}

/// A page that has `title` as its title. A page from a `data:` URL has no site, so each tab
/// that shows one gets a content process of its own.
fn page(title: &str) -> Url {
    Url::parse(&format!(
        "data:text/html,<title>{title}</title><body>{title}</body>"
    ))
    .expect("The URL of the page should be valid")
}

/// Spin Servo's event loop while `keep_waiting` holds, but not longer than `limit`. Returns whether
/// it stopped because the time was up.
fn spin_for_at_most(
    servo_test: &ServoTest,
    limit: Duration,
    keep_waiting: impl Fn() -> bool,
) -> bool {
    let start = Instant::now();
    servo_test.spin(|| keep_waiting() && start.elapsed() < limit);
    start.elapsed() >= limit
}

/// How long a test waits for the first page it opens. The first content process is started for that
/// page, which on a slow machine takes longer than any later wait is given (issue #1494). The test
/// runner ends a test after 20 seconds, on Windows after 60 (`.config/nextest.toml`).
const FIRST_PAGE_LIMIT: Duration = Duration::from_secs(if cfg!(windows) { 30 } else { 15 });

/// Whether the first page of the test has been there. Each test runs in a program of its own.
static FIRST_PAGE_SEEN: AtomicBool = AtomicBool::new(false);

/// The limit of a wait for a page: at least [`FIRST_PAGE_LIMIT`] until the first page has been
/// there, and `later` from then on.
fn page_limit(later: Duration) -> Duration {
    if FIRST_PAGE_SEEN.load(Ordering::Relaxed) {
        later
    } else {
        FIRST_PAGE_LIMIT.max(later)
    }
}

/// The first page of the test is there: the waits from now on have their own limits.
fn first_page_seen() {
    FIRST_PAGE_SEEN.store(true, Ordering::Relaxed);
}

/// How long a wait is given in a test that loads so much that a busy machine takes more than 10
/// seconds for one step of it (issue #1795). Each such test has a longer limit on Windows in
/// `.config/nextest.toml` too. Elsewhere the test runner ends most of them after 20 seconds, so a
/// wait gives up before that and says what is missing.
const BUSY_MACHINE_LIMIT: Duration = Duration::from_secs(if cfg!(windows) { 60 } else { 15 });

/// Whether the title of the page in `webview` is `title` within 10 seconds, or within
/// [`FIRST_PAGE_LIMIT`] for the first page of the test. A page that is still loading, or the crash
/// page that it replaces, has another title.
fn wait_for_title(servo_test: &ServoTest, webview: &servo::WebView, title: &str) -> bool {
    let limit = page_limit(Duration::from_secs(10));
    wait_for_title_within(servo_test, webview, title, limit)
}

/// [`wait_for_title`] with a limit of the caller's.
fn wait_for_title_within(
    servo_test: &ServoTest,
    webview: &servo::WebView,
    title: &str,
    limit: Duration,
) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        let result = evaluate_javascript(servo_test, webview.clone(), "document.title");
        if result == Ok(JSValue::String(title.into())) {
            first_page_seen();
            return true;
        }
        spin_for_at_most(servo_test, Duration::from_millis(100), || true);
    }
    false
}

/// Whether `script` comes to answer `true` within 10 seconds, or within [`FIRST_PAGE_LIMIT`] for
/// the first page of the test. (`nextest` ends a test that is
/// too slow without its message; `.config/nextest.toml` gives the tests of media processes 60.)
fn comes_true(servo_test: &ServoTest, webview: &servo::WebView, script: &str) -> bool {
    let limit = page_limit(Duration::from_secs(10));
    let start = Instant::now();
    while start.elapsed() < limit {
        if evaluate_javascript(servo_test, webview.clone(), script) == Ok(JSValue::Boolean(true)) {
            first_page_seen();
            return true;
        }
        spin_for_at_most(servo_test, Duration::from_millis(100), || true);
    }
    false
}

/// The bytes that WebRender holds of `kind`: `fonts` or `images`.
fn webrender_bytes(servo_test: &ServoTest, kind: &str) -> usize {
    reported_bytes(servo_test, ["webrender", kind])
}

/// The bytes that the memory reports name under `path`.
fn reported_bytes(servo_test: &ServoTest, path: [&str; 2]) -> usize {
    let report: Arc<Mutex<Option<MemoryReportResult>>> = Arc::default();
    let report_from_callback = report.clone();
    let callback = GenericCallback::new(move |result| {
        if let Ok(result) = result {
            *report_from_callback.lock().unwrap() = Some(result);
        }
    })
    .expect("Should be able to create a memory report callback");
    servo_test.servo().create_memory_report(callback);
    let waiting = report.clone();
    servo_test.spin(move || waiting.lock().unwrap().is_none());

    let result = report.lock().unwrap().take().expect("a memory report");
    result
        .results
        .iter()
        .flat_map(|process| process.reports.iter())
        .filter(|report| report.path == path)
        .map(|report| report.size)
        .sum()
}

/// What a content process does first: write its process id into the list that the test program
/// that started it keeps, so that the test can tell which process is which.
fn write_down_content_process() {
    if let Some(list) = std::env::var_os(CONTENT_PROCESS_LIST_VARIABLE) {
        write_down(Path::new(&list), std::process::id());
    }
}

/// Adds `pid` to the list of content processes. Each start has a file of its own: a later
/// process may have the id of an ended one, and on Windows writing nothing into the empty file
/// of that one leaves its time, and so its place in the list, as it was.
fn write_down(list: &Path, pid: u32) {
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("The clock should be past 1970");
    std::fs::write(list.join(format!("{pid}.{}", started.as_nanos())), "")
        .expect("A content process should be able to write down its process id");
}

/// All tests of all files, in the order of their names.
fn tests() -> Vec<(&'static str, fn())> {
    let mut tests: Vec<_> = inventory::iter::<Tests>
        .into_iter()
        .flat_map(|file| file.0.iter().copied())
        .collect();
    tests.sort_by_key(|(name, _)| *name);
    assert!(
        tests.windows(2).all(|pair| pair[0].0 != pair[1].0),
        "Two tests have the same name"
    );
    tests
}

fn main() {
    // As the browser does it, for the tests that play media and for their content processes.
    #[cfg(all(feature = "media-gstreamer", target_os = "linux"))]
    // SAFETY: this is the start of the process, before anything makes a thread.
    unsafe {
        servo::choose_playback_pipeline()
    };

    let mut token = None;
    let mut take_next = false;
    for arg in std::env::args() {
        if take_next {
            token = Some(arg);
            break;
        }
        if arg == "--content-process" {
            take_next = true;
        }
    }

    if let Some(token) = token {
        write_down_content_process();
        let logs_panics = std::env::var_os(CONTENT_PROCESS_LIST_VARIABLE)
            .is_some_and(|list| Path::new(&list).join(LOG_PANICS_FILE).exists());
        if logs_panics {
            // Opened now, so that a panic is written down by a process with no descriptor left.
            let panics = std::env::var_os(CONTENT_PROCESS_LIST_VARIABLE).map(|list| {
                let name = format!("{PANICS_FILE_PREFIX}{}", std::process::id());
                std::fs::File::create(Path::new(&list).join(name))
                    .expect("The list of content processes should be writable")
            });
            std::panic::set_hook(Box::new(move |info| {
                if let Some(mut panics) = panics.as_ref() {
                    let _ = writeln!(panics, "{info}");
                }
                log::error!("{info}");
                // The report goes before the news that the process has ended.
                std::thread::sleep(Duration::from_millis(500));
            }));
        }
        return run_content_process(token, ContentProcessParameters::default());
    }

    // See nextest custom test harness requirements:
    // <https://nexte.st/docs/design/custom-test-harnesses/>
    let args = std::env::args().collect::<Vec<_>>();

    // If there are no ignored tests or if the test harness doesn't support ignored tests,
    // the output MUST be empty
    if args.contains(&String::from("--ignored")) {
        return;
    }

    // Expected output:
    // ```
    // my-test-1: test
    // my-test-2: test
    // ```
    let tests = tests();
    if args.contains(&String::from("--list")) {
        for (name, _) in &tests {
            println!("{name}: test");
        }
        return;
    }

    let Some((_, test)) = tests
        .iter()
        .find(|(name, _)| args.iter().skip(1).any(|arg| arg == name))
    else {
        // No test is named: run each in a program of its own.
        let program = std::env::current_exe().expect("The test program should know its path");
        for (name, _) in &tests {
            let status = Command::new(&program)
                .arg(name)
                .status()
                .expect("The test program should be able to start itself");
            if !status.success() {
                std::process::exit(status.code().unwrap_or(1));
            }
        }
        return;
    };

    // The content processes of the test write their process ids into a directory of the test's.
    let list = tempfile::tempdir().expect("A directory for the list of content processes");
    // SAFETY: nothing else is running yet: Servo has not been started, and this is the only
    // thread of the program.
    unsafe { std::env::set_var(CONTENT_PROCESS_LIST_VARIABLE, list.path()) };
    test();
}
