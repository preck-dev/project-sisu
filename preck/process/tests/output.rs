// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a child writes to, and what becomes of it (issue #936).
//!
//! Each test starts this test program once more as a first process, with standard streams that
//! the test chose: a pipe for standard input and a file for each output, which stand for the
//! terminal and the log of a browser. That first process starts real children.

#[path = "../test-support/probe.rs"]
mod probe;

use std::fs::File;
use std::io::{Read, Write};
#[cfg(target_os = "linux")]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ipc_channel::ipc::{self, IpcReceiver};
use preck_process::{
    ChildKind, ChildProcess, Confinement, Inherited, Launcher, Lockdown, lockdown_for_this_system,
};

use crate::probe::{PLAIN_VARIABLE, Probe};

const CHILD: &str = env!("CARGO_BIN_EXE_preck-process-test-child");

/// What the first process is to do; the program is a first process only if this is set.
const ROLE_VARIABLE: &str = "PRECK_PROCESS_TEST_FIRST_PROCESS";

/// The folder of the run, with the first process's `output` and `error`.
const FOLDER_VARIABLE: &str = "PRECK_PROCESS_TEST_FOLDER";

const PATIENCE: Duration = Duration::from_secs(60);

/// The lockdown of this system as far as it says how a child is made (on Windows, with what
/// token and handles), and nothing in the child: the test child enters no lockdown of its own.
struct AsTheSystemMakesIt(Arc<dyn Lockdown>);

impl Lockdown for AsTheSystemMakesIt {
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> std::io::Result<()> {
        command.env(PLAIN_VARIABLE, "1");
        // The Linux lockdown does everything in the child, so there is nothing to take from it.
        if cfg!(windows) {
            self.0.prepare(kind, command)?;
        }
        Ok(())
    }

    fn start(
        &self,
        kind: ChildKind,
        command: &mut Command,
        inherited: &Inherited,
    ) -> std::io::Result<ChildProcess> {
        self.0.start(kind, command, inherited)
    }

    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> std::io::Result<()> {
        self.0.adopt(kind, child)
    }
}

/// A child that does what `what` says, and its answer channel.
fn start(
    kind: ChildKind,
    confinement: Confinement,
    what: &str,
) -> (ChildProcess, IpcReceiver<String>) {
    let (reply, replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        // No log: on Windows a child that is locked down cannot write to a file.
        log: PathBuf::new(),
        reply,
        end_before_started: false,
        descriptors: None,
        say: Some(what.to_owned()),
    };
    let system = lockdown_for_this_system().expect("this system has a lockdown");
    let process = Launcher::new()
        .program(Some(PathBuf::from(CHILD)))
        .lockdown(Some(Arc::new(AsTheSystemMakesIt(system))))
        .spawn(kind, confinement, probe)
        .expect("a child starts");
    // For the test, which looks for the child's lines by its mark.
    say_from_the_first_process(&format!("child {what} {}", process.pid()));
    (process, replies)
}

fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os(FOLDER_VARIABLE).expect("the folder of the run"))
}

fn say_from_the_first_process(line: &str) {
    // Not `eprintln!`, which the test harness keeps for itself.
    writeln!(std::io::stderr(), "{line}").expect("the log can be written");
}

fn standard_error_so_far() -> String {
    std::fs::read_to_string(folder().join("error")).unwrap_or_default()
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "still not: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The part of each test that runs in the first process. As a test of its own it does nothing.
#[test]
fn the_first_process() {
    let Ok(role) = std::env::var(ROLE_VARIABLE) else {
        return;
    };
    match role.as_str() {
        "lines" => {
            let (mut child, replies) = start(ChildKind::Content, Confinement::Open, "lines");
            replies.recv().expect("the child answers");
            child.wait().expect("the child's end can be read");
            // All of it, as soon as the child has been collected.
            assert!(
                standard_error_so_far().contains("] the last to standard error\n"),
                "the child was collected before its output was passed on"
            );
        },
        "stalls and floods" => {
            let (mut half, half_replies) = start(ChildKind::Content, Confinement::Open, "half");
            half_replies.recv().expect("the child answers");
            let (mut flood, flood_replies) =
                start(ChildKind::Worker, Confinement::LockedDown, "flood");
            // With one child in the middle of a line and another writing all it can, a third
            // child's line and the first process's own come through.
            let (mut third, third_replies) =
                start(ChildKind::Content, Confinement::Open, "one line");
            third_replies.recv().expect("the third child answers");
            say_from_the_first_process("the first process still writes");
            wait_until("the third child's line", || {
                standard_error_so_far().contains("] one line\n")
            });
            assert!(!standard_error_so_far().contains("half a line"));
            // The child that floods gets to the end of what it writes: nothing holds it up.
            flood_replies
                .recv()
                .expect("the flooding child is not held up");
            third.kill();
            flood.kill();
            half.kill();
        },
        "collects" => collects(),
        "holds" => holds(),
        // As on a kernel before 5.11, where the descriptors are marked one by one.
        #[cfg(target_os = "linux")]
        "holds on an old kernel" => {
            preck_process::close_descriptors_one_by_one();
            holds();
        },
        other => panic!("no role {other:?}"),
    }
}

/// Run this program as a first process in the role `role`, and return its standard output and
/// standard error.
fn run(role: &str) -> (String, String) {
    let directory = tempfile::tempdir().unwrap();
    let file = |name: &str| File::create(directory.path().join(name)).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "the_first_process", "--nocapture"])
        .env(ROLE_VARIABLE, role)
        .env(FOLDER_VARIABLE, directory.path())
        .stdin(Stdio::piped())
        .stdout(file("output"))
        .stderr(file("error"));
    #[cfg(target_os = "linux")]
    leave_a_log_open(&mut command, &directory.path().join("left-open"));
    let status = command.status().expect("the first process runs");
    let read = |name: &str| std::fs::read_to_string(directory.path().join(name)).unwrap();
    let (output, error) = (read("output"), read("error"));
    let end: String = error.chars().rev().take(4000).collect();
    let end: String = end.chars().rev().collect();
    assert!(
        status.success(),
        "the first process ended with {status}; its standard error ends:\n{end}\n{output}"
    );
    (output, error)
}

/// Give the first process one more descriptor, on a log of whoever started it, that is passed on
/// to every program that it starts unless something sees to it.
#[cfg(target_os = "linux")]
fn leave_a_log_open(command: &mut Command, path: &Path) {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    let log = File::create(path).unwrap();
    // SAFETY: the closure makes one system call, on a descriptor that it keeps open.
    #[allow(unsafe_code)]
    unsafe {
        command.pre_exec(move || match libc::dup2(log.as_raw_fd(), LEFT_OPEN) {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
}

#[cfg(target_os = "linux")]
const LEFT_OPEN: i32 = 200;

fn pid_of(error: &str, what: &str) -> u32 {
    let start = format!("child {what} ");
    error
        .lines()
        .find_map(|line| line.strip_prefix(&start))
        .unwrap_or_else(|| panic!("no child {what:?}"))
        .parse()
        .expect("a process number")
}

/// Each line is passed on to the same stream, marked with the process that wrote it, and all of
/// it is there when the child has been collected.
#[test]
fn what_a_child_writes_is_passed_on_with_its_process() {
    let (output, error) = run("lines");
    let pid = pid_of(&error, "lines");
    let mark = format!("[content {pid}] ");
    assert!(
        output
            .lines()
            .any(|line| line == format!("{mark}to standard output")),
        "{output}"
    );
    assert!(!error.contains("to standard output"));
    let line = format!("{mark}{}", "x".repeat(1023));
    assert_eq!(error.lines().filter(|found| **found == line).count(), 4096);
    assert!(
        error.contains(&format!("\n{mark}the last to standard error\n")),
        "the last line is missing"
    );
}

/// A child that stops in the middle of a line, and one that writes more than is passed on, hold
/// up neither another child nor the first process (the first process's part asserts that).
#[test]
fn a_child_that_stalls_or_floods_holds_up_nobody() {
    let (_, error) = run("stalls and floods");
    let half = pid_of(&error, "half");
    assert!(
        error.contains(&format!("[content {half}] half a line\n")),
        "what a child wrote of its last line is passed on when it has ended"
    );
    let flood = pid_of(&error, "flood");
    let mark = format!("[worker {flood}] ");
    let passed = error.lines().filter(|line| line.starts_with(&mark)).count();
    // The child wrote 20 MiB; about 8 MiB, and a little for the time, is passed on.
    assert!(
        (7_000..18_000).contains(&passed),
        "{passed} lines of the flood were passed on"
    );
    assert!(
        error.contains(&format!("{mark}preck-process: ")) &&
            error.contains(" lines of this process's output were left out"),
        "nothing says that lines were left out"
    );
}

/// How long standard output of the first process is held in the test of collecting a child:
/// much more than a child takes to end, and less than the launcher waits for its output.
const HELD: Duration = Duration::from_millis(500);

/// The first process's part: collect a child while its output cannot yet be passed on.
fn collects() {
    for kill in [false, true] {
        let (locked, is_locked) = std::sync::mpsc::channel();
        let (collecting, is_collecting) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            let lock = std::io::stdout().lock();
            locked.send(()).unwrap();
            is_collecting.recv().unwrap();
            std::thread::sleep(HELD);
            drop(lock);
        });
        is_locked.recv().unwrap();
        let (mut child, replies) = start(ChildKind::Content, Confinement::Open, "last words");
        replies.recv().expect("the child answers");
        collecting.send(()).unwrap();
        if kill {
            child.kill();
        } else {
            child.wait().expect("the child's end can be read");
        }
        let output = std::fs::read_to_string(folder().join("output")).unwrap();
        let line = format!("[content {}] last words\n", child.pid());
        assert!(
            output.contains(&line),
            "the child was collected before its output was passed on (kill: {kill})"
        );
        holder.join().unwrap();
    }
}

#[test]
fn a_child_is_collected_only_when_its_output_is_passed_on() {
    run("collects");
}

#[test]
fn no_child_holds_the_terminal_a_log_or_the_pipe_of_another() {
    run("holds");
}

#[cfg(target_os = "linux")]
#[test]
fn a_kernel_without_close_range_leaves_nothing_open_either() {
    run("holds on an old kernel");
}

/// What each of the descriptors of process `pid` is open on.
#[cfg(target_os = "linux")]
fn descriptors(pid: &str) -> std::collections::BTreeMap<i32, PathBuf> {
    std::fs::read_dir(format!("/proc/{pid}/fd"))
        .expect("the descriptors can be listed")
        .filter_map(|entry| {
            let entry = entry.unwrap();
            let number = entry.file_name().to_str()?.parse().ok()?;
            Some((number, std::fs::read_link(entry.path()).ok()?))
        })
        .collect()
}

/// The first process's part: start three children and look at what each holds.
#[cfg(target_os = "linux")]
fn holds() {
    let mut children: Vec<_> = [
        (ChildKind::Content, Confinement::Open),
        (ChildKind::Worker, Confinement::Open),
        (ChildKind::Content, Confinement::LockedDown),
    ]
    .into_iter()
    .map(|(kind, confinement)| {
        let (child, replies) = start(kind, confinement, "hold");
        replies.recv().expect("the child answers");
        child
    })
    .collect();

    let own = descriptors("self");
    // The terminal (standard input), the two logs, and the log that was left open.
    let not_for_children: Vec<&PathBuf> = [0, 1, 2, LEFT_OPEN]
        .iter()
        .map(|number| &own[number])
        .collect();
    let held: Vec<_> = children
        .iter()
        .map(|child| descriptors(&child.pid().to_string()))
        .collect();
    for (index, child) in held.iter().enumerate() {
        assert_eq!(child[&0], Path::new("/dev/null"), "{child:?}");
        for number in [1, 2] {
            let pipe = child[&number].to_str().unwrap();
            assert!(pipe.starts_with("pipe:["), "{child:?}");
        }
        assert_ne!(child[&1], child[&2], "{child:?}");
        for open in child.values() {
            assert!(!not_for_children.contains(&open), "{open:?} in {child:?}");
        }
        for (_, other) in held.iter().enumerate().filter(|(other, _)| *other != index) {
            for number in [1, 2] {
                assert!(
                    !child.values().any(|open| *open == other[&number]),
                    "a pipe of another child: {child:?} and {other:?}"
                );
            }
        }
    }
    children.iter_mut().for_each(ChildProcess::kill);
}

/// The first process's part: start three children and look at what each holds.
#[cfg(windows)]
fn holds() {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};

    use windows_sys::Win32::Foundation::{
        CompareObjectHandles, DUPLICATE_SAME_ACCESS, DuplicateHandle,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    /// A copy in this process of the handle with number `number` of `process`, if there is one.
    fn copy_of(process: RawHandle, number: usize) -> Option<OwnedHandle> {
        let mut copy = std::ptr::null_mut();
        // SAFETY: a plain call; a number that is no handle of the process is an error.
        #[allow(unsafe_code)]
        unsafe {
            (DuplicateHandle(
                process,
                number as RawHandle,
                GetCurrentProcess(),
                &mut copy,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            ) != 0)
                .then(|| OwnedHandle::from_raw_handle(copy))
        }
    }

    fn same(one: RawHandle, other: RawHandle) -> bool {
        // SAFETY: both are handles of this process.
        #[allow(unsafe_code)]
        unsafe {
            CompareObjectHandles(one, other) != 0
        }
    }

    let mut children = Vec::new();
    let mut outputs = Vec::new();
    for (kind, confinement) in [
        (ChildKind::Content, Confinement::Open),
        (ChildKind::Worker, Confinement::Open),
        // Made by the Windows lockdown, and not by Rust's `Command`.
        (ChildKind::Content, Confinement::LockedDown),
    ] {
        let (child, replies) = start(kind, confinement, "hold");
        let answer = replies.recv().expect("the child answers");
        let report = answer.split_once('|').expect("a report").1;
        let numbers: Vec<usize> = report
            .split(' ')
            .map(|number| number.parse().expect("a number"))
            .collect();
        assert_eq!(numbers[0], 0, "the child has a console: {report}");
        let own: Vec<OwnedHandle> = numbers[2..]
            .iter()
            .map(|&number| {
                copy_of(child.as_raw_handle(), number).expect("the child has its outputs")
            })
            .collect();
        outputs.push(own);
        children.push(child);
    }

    let own = [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ];
    // The comparison can tell: a copy of a handle is the same object as the handle.
    // SAFETY: `GetCurrentProcess` returns a number that always means this process.
    #[allow(unsafe_code)]
    let this_process = unsafe { GetCurrentProcess() };
    let control = copy_of(this_process, own[2] as usize).expect("a copy of standard error");
    assert!(same(control.as_raw_handle(), own[2]));

    for (index, child) in children.iter().enumerate() {
        // Handles are multiples of 4; a process of a test has far fewer than these.
        for number in (4..0x8000).step_by(4) {
            let Some(held) = copy_of(child.as_raw_handle(), number) else {
                continue;
            };
            for handle in own {
                assert!(
                    !same(held.as_raw_handle(), handle),
                    "child {index} holds a standard stream of the first process"
                );
            }
            for (other, pipes) in outputs.iter().enumerate() {
                assert!(
                    other == index ||
                        !pipes
                            .iter()
                            .any(|pipe| same(held.as_raw_handle(), pipe.as_raw_handle())),
                    "child {index} holds a pipe of child {other}"
                );
            }
        }
    }
    children.iter_mut().for_each(ChildProcess::kill);
}

/// Elsewhere there is no way here to look at what a child holds.
#[cfg(not(any(windows, target_os = "linux")))]
fn holds() {}

/// The pipe of a child's sound (`docs/design/media-rust.md`) is the child's to write, and no
/// other process keeps its end: it ends with the child.
#[test]
fn a_child_writes_into_the_pipe_of_its_sound() {
    for confinement in [Confinement::Open, Confinement::LockedDown] {
        let (mut reader, writer) = std::io::pipe().expect("a pipe");
        let (reply, replies) = ipc::channel::<String>().unwrap();
        let probe = Probe {
            log: PathBuf::new(),
            reply,
            end_before_started: false,
            descriptors: None,
            say: Some("sound".to_owned()),
        };
        let system = lockdown_for_this_system().expect("this system has a lockdown");
        let mut child = Launcher::new()
            .program(Some(PathBuf::from(CHILD)))
            .lockdown(Some(Arc::new(AsTheSystemMakesIt(system))))
            .sound(writer)
            .spawn(ChildKind::Content, confinement, probe)
            .expect("a child starts");
        replies.recv().expect("the child answers");
        let (heard, sound) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).expect("the pipe is read");
            let _ = heard.send(bytes);
        });
        assert_eq!(
            sound.recv_timeout(PATIENCE).expect("the pipe ends"),
            b"the sound of the child",
            "{confinement:?}"
        );
        child.wait().expect("the child's end can be read");
    }
}
