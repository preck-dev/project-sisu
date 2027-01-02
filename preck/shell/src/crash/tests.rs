// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A test that crashes runs itself again, and that second run is the one that crashes.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::{env, fs, thread};

use super::*;

/// Set for the second run of a test: the folder of its profile.
const PROFILE: &str = "PRECK_TEST_CRASH_PROFILE";

fn second_run_profile() -> Option<PathBuf> {
    env::var_os(PROFILE).map(PathBuf::from)
}

/// The command that runs the test `name` again with `profile`.
fn command(name: &str, profile: &Path) -> Command {
    let mut command = Command::new(env::current_exe().expect("this program"));
    command
        .args([
            "--exact",
            &format!("crash::tests::{name}"),
            "--nocapture",
            "--include-ignored",
        ])
        .env(PROFILE, profile);
    command
}

/// Run the test `name` again with `profile`, and give how it ended and what it wrote.
fn second_run(name: &str, profile: &Path) -> Output {
    command(name, profile).output().expect("the second run")
}

#[inline(never)]
fn the_function_that_crashes() {
    // SAFETY: `raise` takes a number and reads no memory of ours.
    #[cfg(unix)]
    unsafe {
        libc::raise(libc::SIGSEGV)
    };
    // SAFETY: none. Nothing is mapped at this address, and the write ends the process, which
    // is what this is for.
    #[cfg(windows)]
    unsafe {
        std::ptr::write_volatile(std::ptr::without_provenance_mut::<u8>(16), 1)
    };
    // Keep this function's frame: without it the call above could be a jump.
    std::hint::black_box(());
}

#[cfg(unix)]
const KIND: &str = "signal 11";
#[cfg(windows)]
const KIND: &str = "exception 0xc0000005";

fn assert_ended_by_the_crash(output: &Output) {
    let error = String::from_utf8_lossy(&output.stderr);
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(output.status.signal(), Some(libc::SIGSEGV), "{error}");
    }
    #[cfg(windows)]
    assert_eq!(
        output.status.code(),
        Some(0xc000_0005_u32 as i32),
        "{error}"
    );
}

fn trace_file(profile: &Path, number: usize) -> Option<String> {
    fs::read_to_string(profile.join(FOLDER).join(file_name(number))).ok()
}

/// Whether one of `places` is inside [`the_function_that_crashes`].
fn holds_the_function<'a>(places: impl Iterator<Item = &'a str>) -> bool {
    #[cfg(target_os = "linux")]
    remember_program();
    let mut buffer = [0; PLACE_CAPACITY];
    let function = the_function_that_crashes as fn() as *mut c_void;
    let start = place(function, &mut buffer).expect("the place of a function");
    let start = std::str::from_utf8(start).expect("a name in UTF-8");
    let (file, start) = start.rsplit_once("+0x").expect("a place");
    let start = u64::from_str_radix(start, 16).expect("a number");
    let prefix = format!("{file}+0x");
    let mut places = places;
    places.any(|line| {
        line.split_once(&prefix)
            .and_then(|(_, offset)| u64::from_str_radix(offset.trim(), 16).ok())
            .is_some_and(|offset| offset > start && offset < start + 0x200)
    })
}

#[test]
fn a_crash_of_the_window_writes_its_trace_in_the_profile() {
    if let Some(profile) = second_run_profile() {
        install(Process::Window);
        keep_in(&profile);
        let _ = thread::Builder::new()
            .name("WW:https://example.org/private".to_owned())
            .spawn(the_function_that_crashes)
            .expect("a thread")
            .join();
        return;
    }
    let profile = tempfile::tempdir().expect("a profile");
    let output = second_run(
        "a_crash_of_the_window_writes_its_trace_in_the_profile",
        profile.path(),
    );
    assert_ended_by_the_crash(&output);
    let text = trace_file(profile.path(), 1).expect("a trace");
    let head = format!(
        "version: {}\nsystem: {} {}\nprocess: window\nkind: {KIND}\nplaces:\n   0: ",
        crate::version::version(),
        env::consts::OS,
        env::consts::ARCH
    );
    assert!(text.starts_with(&head), "{text}");
    assert!(holds_the_function(text.lines()), "{text}");
    // No folder, and nothing of the thread's name.
    assert!(!text.contains(['/', '\\']), "{text}");
    assert!(!text.contains("example"), "{text}");
    assert!(trace_file(profile.path(), 2).is_none());
}

/// A stack that has run over is seen by the handler too, which has a stack of its own.
#[cfg(target_os = "linux")]
#[test]
fn a_stack_that_runs_over_leaves_a_trace() {
    #[expect(unconditional_recursion)]
    #[inline(never)]
    fn deeper(depth: usize) -> usize {
        let held = std::hint::black_box([depth; 64]);
        deeper(depth + 1) + held[0]
    }

    if let Some(profile) = second_run_profile() {
        install(Process::Window);
        keep_in(&profile);
        let _ = thread::spawn(|| deeper(0)).join();
        return;
    }
    let profile = tempfile::tempdir().expect("a profile");
    let output = second_run("a_stack_that_runs_over_leaves_a_trace", profile.path());
    assert!(!output.status.success());
    let text = trace_file(profile.path(), 1).expect("a trace");
    assert!(text.contains("kind: signal 11\n"), "{text}");
    assert!(text.lines().count() > 10, "{text}");
}

/// Run the test `name` again as a child that the first process watches, and give how it ended
/// and what came out of the pipe for its trace.
fn second_run_watched(name: &str, profile: &Path) -> (Output, Vec<u8>) {
    let mut command = command(name, profile);
    let pipe = preck_process::TracePipe::new(&mut command).expect("a pipe");
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the second run");
    drop(command);
    let mut reader = pipe.into_reader();
    let trace = thread::spawn(move || {
        let mut trace = Vec::new();
        reader.read_to_end(&mut trace).expect("the pipe is read");
        trace
    });
    let output = child.wait_with_output().expect("its end");
    (output, trace.join().expect("what it said"))
}

/// Whether the watch of a content process takes `said` for a crash; a file is written from it
/// as from a child's pipe.
fn watched(said: &[u8]) -> bool {
    let mut watch = watch(ChildKind::Content);
    let mut ending = false;
    for line in said.split(|&byte| byte == b'\n') {
        ending |= watch(Some(line));
    }
    watch(None);
    ending
}

/// A child writes no file: the first process does, from what the child's handler says on the
/// pipe for it. A panic message with the same lines says nothing there.
#[test]
fn a_crash_of_a_child_is_said_and_the_first_process_writes_it() {
    const NAME: &str = "a_crash_of_a_child_is_said_and_the_first_process_writes_it";
    // The lines of a trace, as text of a page could bring them into a log or a panic message:
    // at the start of a line, and after more than is passed on in one piece.
    let forged = format!(
        "\n{MARK}{KIND}\n{MARK}at ?+0x1\n{MARK}end\n{}{MARK}{KIND}\n",
        "x".repeat(5000)
    );
    if let Some(profile) = second_run_profile() {
        if profile.join("crash-here").exists() {
            install(Process::Child);
            eprint!("{forged}");
            let _ = std::panic::catch_unwind(|| panic!("{forged}"));
            if profile.join("only-panic").exists() {
                return;
            }
            the_function_that_crashes();
            return;
        }
        keep_in(&profile);
        fs::write(profile.join("crash-here"), "").expect("a mark");

        fs::write(profile.join("only-panic"), "").expect("a mark");
        let (output, said) = second_run_watched(NAME, &profile);
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(MARK));
        assert!(said.is_empty(), "{}", String::from_utf8_lossy(&said));
        assert!(!watched(&said));
        assert!(trace_file(&profile, 1).is_none());
        fs::remove_file(profile.join("only-panic")).expect("the mark");

        let (output, said) = second_run_watched(NAME, &profile);
        assert_ended_by_the_crash(&output);
        assert!(trace_file(&profile, 1).is_none(), "the child wrote a file");
        assert!(watched(&said));
        return;
    }
    let profile = tempfile::tempdir().expect("a profile");
    let output = second_run(NAME, profile.path());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = trace_file(profile.path(), 1).expect("a trace");
    assert!(
        text.contains(&format!("process: content\nkind: {KIND}\n")),
        "{text}"
    );
    assert!(holds_the_function(text.lines()), "{text}");
    assert!(!text.contains("?+0x0\n"), "{text}");
    assert!(trace_file(profile.path(), 2).is_none());
}

/// Issue #2946: a thread that holds the error output does not cut the trace short.
#[test]
fn a_held_error_output_does_not_cut_a_childs_trace_short() {
    const NAME: &str = "a_held_error_output_does_not_cut_a_childs_trace_short";
    if let Some(profile) = second_run_profile() {
        if profile.join("crash-here").exists() {
            install(Process::Child);
            let (held, is_held) = std::sync::mpsc::channel();
            thread::spawn(move || {
                let _lock = std::io::stderr().lock();
                held.send(()).expect("the test waits");
                loop {
                    thread::park();
                }
            });
            is_held.recv().expect("the lock is taken");
            the_function_that_crashes();
            return;
        }
        fs::write(profile.join("crash-here"), "").expect("a mark");
        let (output, said) = second_run_watched(NAME, &profile);
        assert!(!output.status.success());
        let said = String::from_utf8_lossy(&said);
        assert!(said.contains(&format!("{MARK}at ")), "{said}");
        assert!(said.ends_with(&format!("{MARK}end\n")), "{said}");
        return;
    }
    let profile = tempfile::tempdir().expect("a profile");
    let output = second_run(NAME, profile.path());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// With no profile the window's process still ends a crashed child whose handler is stuck
/// (`preck-process` tests the ending itself).
#[test]
fn the_children_are_watched_in_a_run_without_a_profile() {
    if let Some(profile) = second_run_profile() {
        install(Process::Child);
        assert!(!preck_process::child_traces_watched());
        install(Process::Window);
        assert!(preck_process::child_traces_watched());
        let mut watch = watch(ChildKind::Content);
        assert!(watch(Some(format!("{MARK}{KIND}").as_bytes())));
        watch(None);
        assert!(!profile.join(FOLDER).exists());
        return;
    }
    let profile = tempfile::tempdir().expect("a profile");
    let output = second_run(
        "the_children_are_watched_in_a_run_without_a_profile",
        profile.path(),
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_handler_that_waits_for_ever_does_not_keep_the_process() {
    if let Some(profile) = second_run_profile() {
        install(Process::Window);
        keep_in(&profile);
        HANG.store(true, Ordering::SeqCst);
        the_function_that_crashes();
        return;
    }
    let profile = tempfile::tempdir().expect("a profile");
    let mut child = command(
        "a_handler_that_waits_for_ever_does_not_keep_the_process",
        profile.path(),
    )
    .stdout(Stdio::null())
    .stderr(Stdio::piped())
    .spawn()
    .expect("the second run");
    // The limit, and the start of a test program on a busy machine.
    let started = Instant::now();
    while child.try_wait().expect("its state").is_none() {
        if started.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the crashed process did not end");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().expect("its output");
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{error}");
    assert!(error.contains(&format!("{MARK}{KIND}")), "{error}");
}

#[test]
fn a_panic_that_ends_the_program_is_kept_five_at_most_and_none_of_a_private_window() {
    if let Some(profile) = second_run_profile() {
        keep_in(&profile);
        let panic = || {
            let _ = std::panic::catch_unwind(|| panic!("https://example.org/private"));
            ended_by_panic();
        };
        private_windows(1);
        panic();
        assert!(trace_file(&profile, 1).is_none());
        // Its processes are still ending.
        private_windows(0);
        panic();
        assert!(trace_file(&profile, 1).is_none());
        QUIET_UNTIL.store(0, Ordering::SeqCst);
        for _ in 0..MOST_FILES + 2 {
            panic();
        }
        let text = trace_file(&profile, MOST_FILES).expect("the oldest that is kept");
        assert!(
            text.contains("process: window\nkind: panic\nplaces:\n   0: "),
            "{text}"
        );
        assert!(!text.contains("example"), "{text}");
        assert_eq!(
            fs::read_dir(profile.join(FOLDER))
                .expect("the folder")
                .count(),
            MOST_FILES
        );
        remove(&profile);
        assert!(!profile.join(FOLDER).exists());
        return;
    }
    let profile = tempfile::tempdir().expect("a profile");
    let output = second_run(
        "a_panic_that_ends_the_program_is_kept_five_at_most_and_none_of_a_private_window",
        profile.path(),
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn only_numbers_and_places_are_taken_from_a_child() {
    let mut said = Said::default();
    for line in [
        "https://example.org/a title",
        "preck-crash at preck-shell+0x1",
        "preck-crash signal https://example.org",
        "preck-crash signal 11",
        "preck-crash exception 0xc0000005",
        "preck-crash at https://example.org/a+0x1f",
        "preck-crash at secret words+0x2",
        "preck-crash at nothing+0xzz",
        "preck-crash at +0x3",
        "typed text",
    ] {
        assert!(said.take(Some(line.as_bytes())).is_none(), "{line}");
    }
    for _ in 0..2 * MOST_FRAMES {
        assert!(said.take(Some(b"preck-crash at x+0x4")).is_none());
    }
    let (kind, places) = said.take(None).expect("the trace");
    assert_eq!(kind, Kind::Signal(11));
    assert_eq!(places.len(), MOST_FRAMES);
    assert_eq!(places[..3], ["?+0x1f", "?+0x2", "?+0x3"]);
    assert!(
        places[3..].iter().all(|place| place == "?+0x4"),
        "{places:?}"
    );
    // Once for a child.
    assert!(said.take(Some(b"preck-crash end")).is_none());

    assert!(Said::default().take(None).is_none());
}
