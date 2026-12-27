// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of `Launcher` against a real child: the program `preck-process-test-child`, started the
//! way the engine starts servoshell.

#[path = "../test-support/probe.rs"]
mod probe;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ipc_channel::ipc;
use preck_process::{ChildKind, Confinement, Launcher, StartError};

use crate::probe::{Probe, RecordingLockdown, log, read_log};

/// The program that is a child in these tests: not the test program itself, so that a test also
/// shows that the program named for a child is the one that runs.
const CHILD: &str = env!("CARGO_BIN_EXE_preck-process-test-child");

const LOCKDOWN_ENTERED_BEFORE_THE_PAYLOAD: [&str; 4] = [
    "launcher: prepare",
    "launcher: adopt",
    "child: enter",
    "launcher: payload sent",
];

fn launcher_with_lockdown(log: &Path, fail_in_child: bool) -> Launcher {
    Launcher::new()
        .program(Some(PathBuf::from(CHILD)))
        .lockdown(Some(Arc::new(RecordingLockdown {
            log: log.to_owned(),
            fail_in_child,
        })))
}

fn failure(result: Result<preck_process::ChildProcess, StartError>) -> StartError {
    match result {
        Ok(mut process) => {
            process.kill();
            panic!("the start should have failed");
        },
        Err(error) => error,
    }
}

/// The order that issue #90 asks for. The log is written by both processes, a line at a time, so
/// its order is the order in which things happened: the child's lockdown is entered, and only
/// then does the launcher send the payload (and with it the child's channels), and only then does
/// the child receive it.
#[test]
fn the_lockdown_runs_before_the_child_receives_its_channels() {
    let directory = tempfile::tempdir().unwrap();
    let log_path = directory.path().join("log");
    let (reply, replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        log: log_path.clone(),
        reply,
        end_before_started: false,
        descriptors: None,
        say: None,
    };

    let mut process = launcher_with_lockdown(&log_path, false)
        .spawn(ChildKind::Content, Confinement::LockedDown, probe)
        .expect("a child with a lockdown starts");

    let mut expected = LOCKDOWN_ENTERED_BEFORE_THE_PAYLOAD.to_vec();
    expected.push("child: payload received");
    assert_eq!(read_log(&log_path), expected);

    // The child has its channels, and they work: it answers on one of them.
    let answer = replies.recv().expect("the child answers on its channel");
    assert!(answer.contains("kind=Content"), "{answer}");
    process.wait();
}

/// Gap G14: the program that is a child is the one that the embedder names.
#[test]
fn the_child_is_the_program_that_the_embedder_names() {
    let directory = tempfile::tempdir().unwrap();
    let log_path = directory.path().join("log");
    let (reply, replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        log: log_path,
        reply,
        end_before_started: false,
        descriptors: None,
        say: None,
    };

    let mut process = Launcher::new()
        .program(Some(PathBuf::from(CHILD)))
        .spawn(ChildKind::Worker, Confinement::Open, probe)
        .expect("a child starts");

    let answer = replies.recv().expect("the child answers");
    assert!(answer.contains("kind=Worker"), "{answer}");
    assert!(
        answer.contains("program=preck-process-test-child"),
        "{answer}"
    );
    process.wait();
}

/// A child that is not to be locked down is not touched by the lockdown, and still gets its
/// payload.
#[test]
fn a_child_that_is_not_locked_down_skips_the_hooks() {
    let directory = tempfile::tempdir().unwrap();
    let log_path = directory.path().join("log");
    let (reply, replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        log: log_path.clone(),
        reply,
        end_before_started: false,
        descriptors: None,
        say: None,
    };

    let mut process = launcher_with_lockdown(&log_path, false)
        .spawn(ChildKind::Content, Confinement::Open, probe)
        .expect("a child starts");

    replies.recv().expect("the child answers");
    process.wait();
    assert_eq!(
        read_log(&log_path),
        ["launcher: payload sent", "child: payload received"]
    );
}

/// A lockdown that fails in the child stops the start before the payload is even serialised: the
/// child never had its channels, and the error says why.
#[test]
fn a_lockdown_that_fails_in_the_child_stops_the_payload() {
    let directory = tempfile::tempdir().unwrap();
    let log_path = directory.path().join("log");
    let (reply, _replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        log: log_path.clone(),
        reply,
        end_before_started: false,
        descriptors: None,
        say: None,
    };

    let started = Instant::now();
    let error = failure(launcher_with_lockdown(&log_path, true).spawn(
        ChildKind::Content,
        Confinement::LockedDown,
        probe,
    ));

    assert!(started.elapsed() < Duration::from_secs(15));
    let message = error.message();
    assert!(
        message.starts_with("Could not start a content process"),
        "{message}"
    );
    assert!(message.contains("could not lock itself down"), "{message}");
    assert!(
        message.contains("the test lockdown was told to fail"),
        "{message}"
    );
    assert_eq!(
        read_log(&log_path),
        ["launcher: prepare", "launcher: adopt", "child: enter"],
        "the payload was never sent"
    );
}

/// `--sandbox` on a build that has no lockdown for this system is an error that says so, and
/// nothing is started. Linux has one now (issue #92), and Windows a test token (issue #91), so the
/// test takes the lockdown away, as the builds for the other systems have none.
#[test]
fn a_lockdown_that_is_asked_for_and_not_there_is_an_error_and_starts_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let log_path = directory.path().join("log");
    let (reply, _replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        log: log_path.clone(),
        reply,
        end_before_started: false,
        descriptors: None,
        say: None,
    };

    let error = failure(
        Launcher::new()
            .program(Some(PathBuf::from(CHILD)))
            .lockdown(None)
            .spawn(ChildKind::Content, Confinement::LockedDown, probe),
    );

    let message = error.message();
    assert!(
        message.starts_with("Could not start a content process"),
        "{message}"
    );
    assert!(message.contains("--sandbox"), "{message}");
    assert!(message.contains("has none for this system"), "{message}");
    assert!(message.contains("nothing was started"), "{message}");
    assert!(
        read_log(&log_path).is_empty(),
        "no hook ran and no child started"
    );
}

/// A program that cannot be run is an error that names the content process and the program.
#[test]
fn a_program_that_does_not_exist_is_an_error() {
    let directory = tempfile::tempdir().unwrap();
    let (reply, _replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        log: directory.path().join("log"),
        reply,
        end_before_started: false,
        descriptors: None,
        say: None,
    };

    let error = failure(
        Launcher::new()
            .program(Some(PathBuf::from("/this/program/does/not/exist")))
            .spawn(ChildKind::Content, Confinement::Open, probe),
    );

    let message = error.message();
    assert!(
        message.contains("Could not start a content process"),
        "{message}"
    );
    assert!(
        message.contains("/this/program/does/not/exist"),
        "{message}"
    );
}

/// A child that ends without connecting ends the wait at once, with an error that says so, and
/// does not leave the constellation waiting for ever. The test program stands in for it: it does
/// not know `--content-process`, and ends at once.
#[test]
fn a_child_that_ends_without_connecting_is_an_error() {
    let directory = tempfile::tempdir().unwrap();
    let (reply, _replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        log: directory.path().join("log"),
        reply,
        end_before_started: false,
        descriptors: None,
        say: None,
    };

    let started = Instant::now();
    let error = failure(Launcher::new().spawn(ChildKind::Content, Confinement::Open, probe));

    assert!(started.elapsed() < Duration::from_secs(15));
    let message = error.message();
    assert!(
        message.contains("Could not start a content process"),
        "{message}"
    );
    assert!(
        message.contains("ended before it could connect"),
        "{message}"
    );
}

/// A child that has its payload and ends before it says that it has started is an error at once.
#[test]
fn a_child_that_ends_before_it_has_started_is_an_error() {
    let directory = tempfile::tempdir().unwrap();
    let log_path = directory.path().join("log");
    let (reply, _replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        log: log_path,
        reply,
        end_before_started: true,
        descriptors: None,
        say: None,
    };

    let started = Instant::now();
    let error = failure(Launcher::new().program(Some(PathBuf::from(CHILD))).spawn(
        ChildKind::Content,
        Confinement::Open,
        probe,
    ));

    assert!(started.elapsed() < Duration::from_secs(15));
    let message = error.message();
    assert!(message.contains("ended before it could start"), "{message}");
}

/// Set in the program that the next test starts: the folder in which it and its child meet.
#[cfg(target_os = "linux")]
const HELD_FOLDER: &str = "PRECK_TEST_HELD_START";

/// Issue #1910: a time in which the launcher and its child did not run is not taken from the
/// child's time to start. The test stops both for longer than that time, in a program of their own,
/// as a computer that sleeps and a debugger that reads them do.
#[cfg(target_os = "linux")]
#[test]
fn a_start_that_was_held_is_not_given_up() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    if let Some(folder) = std::env::var_os(HELD_FOLDER) {
        let folder = PathBuf::from(folder);
        let (reply, replies) = ipc::channel::<String>().unwrap();
        let probe = Probe {
            log: folder.join("log"),
            reply,
            end_before_started: false,
            descriptors: None,
            say: None,
        };
        let mut process = Launcher::new()
            .program(Some(folder.join("child")))
            .start_timeout(Duration::from_secs(4))
            .spawn(ChildKind::Content, Confinement::Open, probe)
            .expect("a child that was held starts");
        replies.recv().expect("the child answers");
        process.wait();
        return;
    }

    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path();
    // A child that connects only a second after it is told to go on.
    std::fs::write(
        folder.join("child"),
        format!(
            "#!/bin/sh\n: > '{0}/waiting'\nwhile [ ! -e '{0}/go' ]; do sleep 0.05; done\n\
             sleep 1\nexec '{CHILD}' \"$@\"\n",
            folder.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(folder.join("child"), PermissionsExt::from_mode(0o700)).unwrap();

    let mut launcher = Command::new(std::env::current_exe().unwrap())
        .args([
            "a_start_that_was_held_is_not_given_up",
            "--exact",
            "--nocapture",
        ])
        .env(HELD_FOLDER, folder)
        // A group of its own, so that the launcher and its child can be stopped together.
        .process_group(0)
        .spawn()
        .unwrap();
    let signal = |name: &str, group: u32| {
        let status = Command::new("kill")
            .args([name, "--", &format!("-{group}")])
            .status()
            .unwrap();
        assert!(status.success(), "kill {name}: {status}");
    };

    let started = Instant::now();
    while !folder.join("waiting").exists() {
        assert!(started.elapsed() < Duration::from_secs(30), "no child");
        std::thread::sleep(Duration::from_millis(10));
    }
    signal("-STOP", launcher.id());
    std::thread::sleep(Duration::from_secs(6));
    signal("-CONT", launcher.id());
    std::fs::write(folder.join("go"), "").unwrap();

    let status = launcher.wait().unwrap();
    assert!(status.success(), "{status}");
}

/// Issue #1910: a child that is slow to connect while the launcher runs, as one on a busy
/// machine is, is not given up after 15 seconds. The launcher is as a program gets it.
#[cfg(target_os = "linux")]
#[test]
fn a_child_that_is_slow_to_connect_is_not_given_up() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let child = directory.path().join("child");
    std::fs::write(
        &child,
        format!("#!/bin/sh\nsleep 17\nexec '{CHILD}' \"$@\"\n"),
    )
    .unwrap();
    std::fs::set_permissions(&child, PermissionsExt::from_mode(0o700)).unwrap();
    let (reply, replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        log: directory.path().join("log"),
        reply,
        end_before_started: false,
        descriptors: None,
        say: None,
    };

    let mut process = Launcher::new()
        .program(Some(child))
        .spawn(ChildKind::Content, Confinement::Open, probe)
        .expect("a slow child starts");

    replies.recv().expect("the child answers");
    process.wait();
}

/// The log helper itself keeps what it is given in order.
#[test]
fn the_log_keeps_its_order() {
    let directory = tempfile::tempdir().unwrap();
    let log_path = directory.path().join("log");
    log(&log_path, "one");
    log(&log_path, "two");
    assert_eq!(read_log(&log_path), ["one", "two"]);
}

/// Issue #1990: what a compiler says after it has started is not read. A compiler that goes on
/// writing to the launcher, with a handle in its message, gets an error; its requester still has
/// its answer, and the launcher goes on to start others. (On Windows a child has no request by
/// which to put a handle into another process than itself: a handle in a message is all that it
/// can give away, and this message is not received.)
#[cfg(any(
    windows,
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
#[test]
fn what_a_compiler_writes_after_it_has_started_is_not_read() {
    let compilers = Launcher::new()
        .program(Some(PathBuf::from(CHILD)))
        .lockdown(Some(Arc::new(preck_process::CompilerLockdown::new())));
    for _ in 0..2 {
        let (reply, replies) = ipc::channel::<String>().unwrap();
        let probe = Probe {
            log: PathBuf::new(),
            reply,
            end_before_started: false,
            descriptors: None,
            say: Some(probe::WRITE_ON.to_owned()),
        };
        let mut process = compilers
            .spawn(ChildKind::Compiler, Confinement::LockedDown, probe)
            .expect("a compiler starts");
        let answer = replies.try_recv_timeout(Duration::from_secs(30));
        process.kill();
        assert_eq!(answer.expect("the compiler answers"), "refused");
    }
}

/// Issue #1990: a compiler runs on one thread. One that its module's bytes took over cannot make
/// more, which would take the kernel's memory and the user's count of processes. (On Windows no
/// locked-down child has a limit on its threads; the job's limit on memory holds their stacks.)
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn a_compiler_starts_no_thread() {
    let compilers = Launcher::new()
        .program(Some(PathBuf::from(CHILD)))
        .lockdown(Some(Arc::new(preck_process::CompilerLockdown::new())));
    let (reply, replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        log: PathBuf::new(),
        reply,
        end_before_started: false,
        descriptors: None,
        say: Some(probe::START_THREADS.to_owned()),
    };
    let mut process = compilers
        .spawn(ChildKind::Compiler, Confinement::LockedDown, probe)
        .expect("a compiler starts");
    let answer = replies.try_recv_timeout(Duration::from_secs(30));
    process.kill();
    assert_eq!(answer.expect("the compiler answers"), "0 threads started");
}
