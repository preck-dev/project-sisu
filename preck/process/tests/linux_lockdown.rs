// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of the Linux test lockdown (issue #92, `docs/design/process-lockdown-linux.md`) against a
//! real child: `preck-process-lockdown-child` enters the lockdown, tries to open a file, make
//! sockets, start a program and map executable memory, and reports what each call returned. The
//! test reads that report, the child's standard error (where the lockdown says what it refused)
//! and how the child ended.

#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

#[path = "../test-support/lockdown_probe.rs"]
mod lockdown_probe;

use std::fs::File;
use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use ipc_channel::ipc;
use preck_process::{ChildKind, Confinement, Launcher, Lockdown};

use crate::lockdown_probe::{
    FORBID_VARIABLE, Look, NO_LANDLOCK, RULE_VARIABLE, Reach, SOUND_VARIABLE, Tries, WITHOUT_FILTER,
};

const CHILD: &str = env!("CARGO_BIN_EXE_preck-process-lockdown-child");

/// The lockdown as the launcher has it in these tests: it adds nothing to what the build's own
/// lockdown does in the child (which is built there, from the variable below), but it says where
/// the child's standard error goes, so that the test can read what the lockdown logged.
struct ToFile {
    standard_error: PathBuf,
    forbid_new_machine_code: bool,
    stacks: bool,
    rule: String,
}

impl Lockdown for ToFile {
    fn prepare(&self, _kind: ChildKind, command: &mut Command) -> io::Result<()> {
        command.stderr(Stdio::from(File::create(&self.standard_error)?));
        command.env(RULE_VARIABLE, &self.rule);
        command.env(
            FORBID_VARIABLE,
            if self.forbid_new_machine_code {
                "1"
            } else {
                "0"
            },
        );
        if self.stacks {
            command.env("PRECK_LOCKDOWN_STACKS", "1");
        }
        Ok(())
    }
}

/// What a run of the child gave back.
struct Run {
    /// One line for each try, as the child reported it.
    report: Vec<String>,
    /// What the child wrote to its standard error.
    log: String,
    /// How the child ended.
    status: std::process::ExitStatus,
}

impl Run {
    fn line(&self, start: &str) -> &str {
        self.report
            .iter()
            .find(|line| line.starts_with(start))
            .unwrap_or_else(|| panic!("no line {start:?} in {:?}", self.report))
    }
}

fn run_child(directory: &Path, path: &str, forbid_new_machine_code: bool) -> Run {
    run_child_with_stacks(directory, path, forbid_new_machine_code, false)
}

#[expect(clippy::fn_params_excessive_bools)]
fn run_child_with_stacks(
    directory: &Path,
    path: &str,
    forbid_new_machine_code: bool,
    stacks: bool,
) -> Run {
    start(directory, path, forbid_new_machine_code, stacks, "", None)
}

#[expect(clippy::fn_params_excessive_bools)]
fn start(
    directory: &Path,
    path: &str,
    forbid_new_machine_code: bool,
    stacks: bool,
    rule: &'static str,
    look: Option<Look>,
) -> Run {
    start_with(
        directory,
        path,
        forbid_new_machine_code,
        stacks,
        rule,
        look,
        false,
    )
}

#[expect(clippy::fn_params_excessive_bools)]
fn start_with(
    directory: &Path,
    path: &str,
    forbid_new_machine_code: bool,
    stacks: bool,
    rule: &'static str,
    look: Option<Look>,
    allow_list: bool,
) -> Run {
    let standard_error = directory.join("standard-error");
    let (reply, replies) = ipc::channel::<Vec<String>>().unwrap();
    let tries = Tries {
        reply,
        path: path.to_owned(),
        program: "/bin/true".to_owned(),
        look,
        unlisted: false,
        signals_blocked: false,
        allow_list,
        reach: None,
    };
    let mut process = Launcher::new()
        .program(Some(PathBuf::from(CHILD)))
        .lockdown(Some(Arc::new(ToFile {
            standard_error: standard_error.clone(),
            forbid_new_machine_code,
            stacks,
            rule: rule.to_owned(),
        })))
        .spawn(ChildKind::Content, Confinement::LockedDown, tries)
        .expect("a child with the Linux lockdown starts");

    let report = replies
        .recv()
        .expect("the child reports: it was not killed by the lockdown");
    let status = process.wait().expect("the child's end can be read");
    let log = std::fs::read_to_string(&standard_error).unwrap_or_default();
    // Shown by the test runner when a test fails.
    eprintln!("the child reported {report:#?}\nits log:\n{log}");
    Run {
        report,
        log,
        status,
    }
}

/// The values of [`RULE_VARIABLE`] to try: the default rule over paths, and Landlock where the
/// kernel has it. With `PRECK_MEDIA_TESTS_NEED_BOTH` set, as in CI, Landlock is not left out.
fn rules() -> Vec<&'static str> {
    // SAFETY: with the flag `LANDLOCK_CREATE_RULESET_VERSION` (1) the call takes no structure.
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            1u32,
        )
    };
    if version > 0 || std::env::var_os("PRECK_MEDIA_TESTS_NEED_BOTH").is_some() {
        vec!["", "landlock"]
    } else {
        eprintln!("skipped: no Landlock here");
        vec![""]
    }
}

/// What a read of a file that is not listed gives, under the rule over paths that `log` names:
/// it is not there in a namespace, and Landlock refuses it (issue #938).
fn not_listed(log: &str) -> &'static str {
    if log.contains("held by a mount namespace") {
        "error NotFound (os error 2)"
    } else {
        assert!(log.contains("held by Landlock)"), "{log}");
        "error PermissionDenied (os error 13)"
    }
}

/// The acceptance criterion of issue #92: a content process that opens a file gets an error, the
/// log names the path, and nothing is killed. Since issue #938 an open to read is answered by the
/// rule over paths, without a line, and one to write by the filter.
#[test]
fn opening_a_file_is_an_error_the_log_names_the_path_and_nothing_is_killed() {
    let directory = tempfile::tempdir().unwrap();
    let run = run_child(directory.path(), "/etc/passwd", false);

    // The same file opens in this process, so the refusal is the lockdown's.
    assert!(File::open("/etc/passwd").is_ok());
    assert_eq!(run.line("read:"), format!("read: {}", not_listed(&run.log)));
    assert_eq!(run.line("holds a directory:"), "holds a directory: false");
    assert_eq!(
        run.line("open:"),
        "open: error PermissionDenied (os error 1)"
    );
    assert_eq!(
        run.line("open in a thread:"),
        "open in a thread: error PermissionDenied (os error 1)"
    );

    assert!(
        run.log.contains("content process") &&
            run.log
                .contains("openat(\"/etc/passwd\") was refused (EPERM)"),
        "the log names the path:\n{}",
        run.log
    );
    // The child went on after the refusals, reported, and ended by itself.
    assert!(run.status.success(), "the child ended with {}", run.status);
}

#[test]
fn making_sockets_and_starting_programs_are_errors_and_the_log_names_them() {
    let directory = tempfile::tempdir().unwrap();
    let run = run_child(directory.path(), "/etc/passwd", false);

    assert_eq!(
        run.line("socket AF_INET:"),
        "socket AF_INET: error PermissionDenied (os error 1)"
    );
    assert_eq!(
        run.line("socket AF_UNIX:"),
        "socket AF_UNIX: error PermissionDenied (os error 1)"
    );
    // A program is started in four ways, and each of them fails with an error (not a kill):
    // Rust's `Command`, which uses `posix_spawn`; `fork` and `exec`; `posix_spawn` itself;
    // and `execv`. The first three are refused the new process (issue #937).
    for line in ["exec:", "exec by fork:", "posix_spawn:", "execv:"] {
        let said = run.line(line);
        assert!(
            said.starts_with(&format!("{line} error PermissionDenied")),
            "{said}\nthe report: {:?}\nthe log:\n{}",
            run.report,
            run.log
        );
    }
    // A pair of connected sockets is not refused: the channels between processes are made so.
    assert_eq!(run.line("socketpair AF_UNIX:"), "socketpair AF_UNIX: ok");

    assert!(
        run.log
            .contains("socket(family AF_INET) was refused (EPERM)"),
        "the log names the family:\n{}",
        run.log
    );
    assert!(
        run.log
            .contains("socket(family AF_UNIX) was refused (EPERM)"),
        "{}",
        run.log
    );
    assert_eq!(
        run.log
            .matches("execve(\"/bin/true\") was refused (EPERM)")
            .count(),
        1,
        "the log names the program of the `execv`:\n{}",
        run.log
    );
    // The handler cannot be taken away by a call that sets `SIGSYS`, which a library does before
    // it starts a program; it stays, and the next refusal is an error and not a kill.
    assert_eq!(run.line("reset SIGSYS:"), "reset SIGSYS: ok");
    assert_eq!(
        run.line("open after SIGSYS was reset:"),
        "open after SIGSYS was reset: error PermissionDenied (os error 1)"
    );
    assert!(run.status.success(), "the child ended with {}", run.status);
}

/// The tries of `try_the_allow_list` in a child that was started with `rule` (`none` for no
/// lockdown).
fn try_the_allow_list(directory: &Path, rule: &'static str, forbid_new_machine_code: bool) -> Run {
    start_with(
        directory,
        "",
        forbid_new_machine_code,
        false,
        rule,
        None,
        true,
    )
}

/// Issue #937: what is not on the list is refused and named, and what the list gives works.
#[test]
fn only_what_is_on_the_list_is_let_through() {
    let directory = tempfile::tempdir().unwrap();
    let refused = [
        "kill",
        "tgkill another",
        "setns",
        "unshare",
        "fallocate",
        "map a file as code",
        "make memory writable and executable",
        "memfd_create without the seal",
        "ioctl TIOCSTI",
        "fcntl F_SETPIPE_SZ",
        "bind",
        "connect",
        "getpgid",
        "set another limit",
        "pin another",
        "clone mount",
        "clone cgroup",
        "clone uts",
        "clone ipc",
        "clone user",
        "clone pid",
        "clone net",
        "send MSG_OOB",
        "sendmsg MSG_OOB",
        "recvmsg MSG_OOB",
        "sendmmsg MSG_OOB",
        "recvfrom MSG_OOB",
        "recvmmsg MSG_OOB",
        "getsockopt SO_TYPE",
        "getsockopt at another level",
        "setsockopt SO_ATTACH_FILTER",
    ];
    let given = [
        "tgkill own",
        "memfd_create",
        "ftruncate",
        "map memory as code",
        "socketpair",
        "send",
        "getsockopt SO_SNDBUF",
        "ioctl FIONREAD",
        "set the limit on descriptors",
        "pin itself",
    ];

    // With no lockdown the kernel answers none of them with `EPERM` for what the list would
    // be asked about, so the answers below are the filter's.
    let open = try_the_allow_list(directory.path(), "none", false);
    for name in refused {
        // Signal 0 and the affinity of the test are the test's to give, a file may be written.
        assert!(
            !open.line(&format!("{name}:")).ends_with("(os error 1)"),
            "{:?}",
            open.report
        );
    }
    #[cfg(target_arch = "x86_64")]
    assert_eq!(open.line("arch_prctl:"), "arch_prctl: ok");
    assert_eq!(
        open.line("a call of the future:"),
        format!(
            "a call of the future: error Unsupported (os error {})",
            libc::ENOSYS
        )
    );

    for rule in rules() {
        let run = try_the_allow_list(directory.path(), rule, false);
        for name in refused {
            assert_eq!(
                run.line(&format!("{name}:")),
                format!("{name}: error PermissionDenied (os error 1)"),
                "{}",
                run.log
            );
        }
        for name in given {
            assert_eq!(
                run.line(&format!("{name}:")),
                format!("{name}: ok"),
                "{}",
                run.log
            );
        }
        // Only x86-64 has the call, and nothing makes it once the lockdown is on.
        #[cfg(target_arch = "x86_64")]
        {
            assert_eq!(
                run.line("arch_prctl:"),
                "arch_prctl: error PermissionDenied (os error 1)",
                "{}",
                run.log
            );
            assert!(
                run.log.contains(": arch_prctl() was refused (EPERM)"),
                "{}",
                run.log
            );
        }
        // Not `EPERM`: a newer C library is to fall back.
        assert_eq!(
            run.line("a call of the future:"),
            format!(
                "a call of the future: error Unsupported (os error {})",
                libc::ENOSYS
            )
        );
        assert_eq!(
            run.line("write a listed file:"),
            "write a listed file: error PermissionDenied (os error 1)"
        );
        // Not `EPERM`: the C library is to fall back to `openat`.
        assert_eq!(
            run.line("openat2:"),
            format!("openat2: error Unsupported (os error {})", libc::ENOSYS)
        );
        assert_eq!(run.line("most addresses:"), "most addresses: 1099511627776");
        // Under Landlock the kernel would count the user's other programs too, so the limit on
        // threads is not lowered there.
        if run.log.contains("held by a mount namespace") {
            assert_eq!(run.line("most threads:"), "most threads: 512");
        } else {
            assert_eq!(run.line("most threads:"), open.line("most threads:"));
        }
        for call in [
            "kill",
            "tgkill",
            "setns",
            "unshare",
            "fallocate",
            "mmap",
            "mprotect",
            "memfd_create",
            "ioctl",
            "fcntl",
            "bind",
            "connect",
            "getpgid",
            "prlimit64",
            "sched_setaffinity",
            "sendto",
            "sendmsg",
            "recvmsg",
            "sendmmsg",
            "recvfrom",
            "recvmmsg",
            "getsockopt",
            "setsockopt",
        ] {
            assert!(
                run.log.contains(&format!(": {call}() was refused (EPERM)")),
                "the log names {call}:\n{}",
                run.log
            );
        }
        assert!(run.status.success(), "the child ended with {}", run.status);
    }

    // Where the engine makes no machine code, no memory is mapped as code either.
    let banned = try_the_allow_list(directory.path(), "", true);
    assert_eq!(
        banned.line("map memory as code:"),
        "map memory as code: error PermissionDenied (os error 1)"
    );
}

/// A call that a process is refused again and again is in the log once (issue #456: the backtrace
/// of a panic opened the program's own file once for each frame, 5,130 lines of one suite's
/// log). Each of the calls is still refused.
#[test]
fn a_call_that_is_refused_again_is_in_the_log_once_for_the_process() {
    let directory = tempfile::tempdir().unwrap();
    let run = run_child(directory.path(), "/etc/passwd", false);

    // The child opens the same path four times, once of them in another thread.
    let opens = [
        "open:",
        "open in a thread:",
        "open after SIGSYS was reset:",
        "open after machine information:",
    ];
    for line in opens {
        assert_eq!(
            run.line(line),
            format!("{line} error PermissionDenied (os error 1)")
        );
    }
    let written = |log: &str| {
        log.matches("openat(\"/etc/passwd\") was refused (EPERM)")
            .count()
    };
    assert_eq!(
        written(&run.log),
        1,
        "one line for the four refusals:\n{}",
        run.log
    );
    assert!(run.status.success(), "the child ended with {}", run.status);

    // With the stacks asked for, every refusal is written: the stack says where each came from.
    let traced = run_child_with_stacks(directory.path(), "/etc/passwd", false, true);
    assert_eq!(written(&traced.log), opens.len(), "{}", traced.log);
}

/// What a page controls (a path) cannot add a line or an escape sequence to the log.
#[test]
fn a_path_with_a_line_break_in_it_stays_on_one_line_of_the_log() {
    let directory = tempfile::tempdir().unwrap();
    let run = run_child(directory.path(), "/no/such\nline \"two\"\u{1b}[31m", false);

    assert!(
        run.log
            .contains("openat(\"/no/such\\x0aline \\\"two\\\"\\x1b[31m\") was refused (EPERM)"),
        "{}",
        run.log
    );
    assert!(
        !run.log.lines().any(|line| line.starts_with("line ")),
        "{}",
        run.log
    );
}

/// The child says that it is locked down, and what it refuses, before the page's data arrives.
#[test]
fn the_child_says_that_it_is_locked_down() {
    let directory = tempfile::tempdir().unwrap();
    let run = run_child(directory.path(), "/etc/passwd", false);
    assert!(
        run.log
            .contains("open, socket and exec are refused with EPERM and logged"),
        "{}",
        run.log
    );
    // The first line is what `preck-headless smoke --sandbox` looks for in the log of each
    // content process (`lockdown_started_in`, preck/headless/src/shell.rs): a line of its own,
    // `preck-lockdown: <kind> <process number>: open, socket and exec are ...`.
    let started = run.log.lines().find_map(|line| {
        let rest = line.strip_prefix("preck-lockdown: content process ")?;
        let (number, rest) = rest.split_once(": ")?;
        rest.starts_with("open, socket and exec are refused with EPERM and logged")
            .then(|| number.parse::<u32>().ok())
            .flatten()
    });
    assert!(
        started.is_some_and(|number| number > 0),
        "no start line with a process number:\n{}",
        run.log
    );
}

/// With `PRECK_LOCKDOWN_STACKS` set, each refusal is followed by the stack of the call, which is
/// how a refusal is traced to the code that asked.
#[test]
fn with_stacks_asked_for_each_refusal_is_followed_by_the_calling_code() {
    let directory = tempfile::tempdir().unwrap();
    let run = run_child_with_stacks(directory.path(), "/etc/passwd", false, true);

    let mut lines = run.log.lines();
    let refusal = lines
        .find(|line| line.contains("openat(\"/etc/passwd\") was refused"))
        .expect("the refusal is in the log");
    let after: Vec<&str> = lines
        .take_while(|line| !line.starts_with("preck-lockdown:"))
        .collect();
    let frame_of_the_child =
        |line: &&str| line.contains("preck-process-lockdown-child(") && line.contains("[0x");
    assert!(
        after.iter().any(frame_of_the_child),
        "no frame of the child after {refusal:?}:\n{}",
        run.log
    );
    // Without it the log has no frames.
    let plain = run_child(directory.path(), "/etc/passwd", false);
    assert!(!plain.log.contains("[0x"), "{}", plain.log);
}

/// The ban on new machine code, where the engine allows it: memory that is writable and
/// executable at once, and memory made executable afterwards, are refused. Skipped, with a
/// message, on a kernel older than 6.3 that has no such ban.
#[test]
fn new_machine_code_is_banned_when_the_build_asks_for_it() {
    let directory = tempfile::tempdir().unwrap();
    let run = run_child(directory.path(), "/etc/passwd", true);
    if run.log.contains("new machine code is NOT banned") {
        eprintln!(
            "skipped: this kernel has no PR_SET_MDWE (it needs Linux 6.3):\n{}",
            run.log
        );
        return;
    }
    assert!(
        run.log.contains("new machine code is banned"),
        "{}",
        run.log
    );
    // The kernel answers a refused `mmap` with `EACCES`, so the error is `PermissionDenied` with
    // either number.
    let mapped = run.line("map writable and executable:");
    assert!(
        mapped.starts_with("map writable and executable: error PermissionDenied"),
        "{mapped}"
    );
    let changed = run.line("make executable:");
    assert!(
        changed.starts_with("make executable: error PermissionDenied"),
        "{changed}"
    );
    assert!(run.status.success(), "the child ended with {}", run.status);
}

/// Where the engine makes machine code at run time, the ban is off, and the child can.
#[test]
fn new_machine_code_is_not_banned_when_the_engine_makes_it() {
    let directory = tempfile::tempdir().unwrap();
    let run = run_child(directory.path(), "/etc/passwd", false);
    assert!(
        run.log
            .contains("new machine code is not banned (this engine makes machine code)"),
        "{}",
        run.log
    );
    // Writable memory can be made executable, which is how the engine's JIT writes its code.
    // Memory that is both at once is not on the list (issue #937), ban or no ban.
    assert_eq!(
        run.line("map writable and executable:"),
        "map writable and executable: error PermissionDenied (os error 1)"
    );
    assert_eq!(run.line("make executable:"), "make executable: ok");
}

/// Issue #94: the few files that tell a program about the machine (the number of cores, the time
/// the process started) can be read, because the C library, the JavaScript engine and the Rust
/// standard library read them and no change of Servo's can stop that. Files next to them, the
/// table of mounts and the files of the control group among them (issue #938), cannot, and no
/// descriptor of a directory is in the child. Every open that writes is refused and logged.
#[test]
fn the_files_that_describe_the_machine_can_be_read_and_nothing_next_to_them() {
    // Under either rule over paths (issue #621).
    for rule in rules() {
        let directory = tempfile::tempdir().unwrap();
        let run = start(directory.path(), "/etc/passwd", false, false, rule, None);

        let read = run
            .report
            .iter()
            .filter(|line| line.starts_with("machine information "))
            .count();
        assert_eq!(read, 4, "{:?}", run.report);
        assert_eq!(run.line("holds a directory:"), "holds a directory: false");
        for line in run
            .report
            .iter()
            .filter(|line| line.starts_with("machine information "))
        {
            assert!(line.ends_with(": ok"), "{line}\nthe log:\n{}", run.log);
        }
        // The capacity of a core is read where the machine has it (not on x86) and is not found
        // where it has not; either way it is not a refusal.
        let capacity = run.line("cpu capacity:");
        assert!(
            capacity == "cpu capacity: ok" ||
                capacity == "cpu capacity: error NotFound (os error 2)",
            "{capacity}\nthe log:\n{}",
            run.log
        );
        assert!(!run.log.contains("cpu_capacity"), "{}", run.log);
        // The time zone files, and the allocator's look at the memory setting: opened where the machine
        // has them, not found where it has not, never refused.
        for line in run
            .report
            .iter()
            .filter(|line| line.starts_with("time zone or allocator "))
        {
            // The zone's files are refused unless the engine reads them (issue #1976).
            let refused = !cfg!(feature = "engine-reads-the-time-zone") &&
                !line.contains("/proc/sys/vm/overcommit_memory");
            assert!(
                if refused {
                    line.ends_with(not_listed(&run.log)) ||
                        line.ends_with(": error NotFound (os error 2)")
                } else {
                    line.ends_with(": ok") || line.ends_with(": error NotFound (os error 2)")
                },
                "{line}\nthe log:\n{}",
                run.log
            );
        }
        // The same files open here, so what the child is answered below is the lockdown's.
        assert!(File::open("/proc/self/status").is_ok());
        assert!(File::open("/proc/self/mountinfo").is_ok());
        for path in [
            "/proc/self/status",
            "/proc/self/environ",
            "/proc/1/stat",
            "/proc/self/cgroup",
            "/proc/self/mountinfo",
            "/sys/fs/cgroup/cgroup.controllers",
            "/sys/fs/cgroup/cpu.max",
            "/sys/devices/system/cpu/cpu0/online",
            "/proc/self/task/<thread>/stat",
            "/proc/self/task/<thread>/mountinfo",
            "/proc/self/task/<thread>/mounts",
            "/proc/self/task/<thread>/cgroup",
            "/proc/self/task/<thread>/environ",
            "/proc/thread-self/mountinfo",
        ] {
            let line = run.line(&format!("not machine information {path}:"));
            let there =
                Path::new(&path.replace("/proc/self/task/<thread>", "/proc/thread-self")).exists();
            assert!(
                line.ends_with(not_listed(&run.log)) ||
                    (!there && line.ends_with("error NotFound (os error 2)")),
                "{line}\nthe log:\n{}",
                run.log
            );
        }
        // An open to write is refused, and logged, though the same file can be read.
        assert_eq!(
            run.line("write machine information:"),
            "write machine information: error PermissionDenied (os error 1)"
        );
        assert!(
            run.log
                .contains("openat(\"/proc/stat\") was refused (EPERM)"),
            "{}",
            run.log
        );
        // No open to read left a line.
        assert!(
            !run.log.contains("/sys/devices/system/cpu/") && !run.log.contains("/proc/self/"),
            "{}",
            run.log
        );
        assert_eq!(
            run.line("open after machine information:"),
            "open after machine information: error PermissionDenied (os error 1)"
        );
        assert!(run.status.success(), "the child ended with {}", run.status);
    }
}

/// Set in the environment of the copy of this program that plays the first process.
const SECRET_VARIABLE: &str = "PRECK_TEST_MADE_UP_SECRET";

/// The calls that change a file, by the name that the child and the log give each, and whether
/// it takes a path (the others take a descriptor).
fn calls() -> Vec<(&'static str, bool)> {
    let mut calls = vec![
        ("removexattr", true),
        ("lremovexattr", true),
        ("removexattrat", true),
        ("fremovexattr", false),
        ("setxattr", true),
        ("lsetxattr", true),
        ("setxattrat", true),
        ("fsetxattr", false),
        ("fchmod", false),
        ("fchmodat", true),
        ("fchmodat2", true),
        ("fchown", false),
        ("fchownat", true),
        ("file_setattr", true),
        ("utimensat", true),
        ("truncate", true),
        ("open_tree_attr", true),
    ];
    if cfg!(target_arch = "x86_64") {
        calls.extend(
            ["chmod", "chown", "lchown", "utime", "utimes", "futimesat"].map(|call| (call, true)),
        );
    }
    calls
}

/// The calls that the child makes by their x32 numbers, with the number that the log gives.
fn x32_calls() -> Vec<(&'static str, libc::c_long)> {
    #[cfg(target_arch = "x86_64")]
    return [
        ("x32 chmod", libc::SYS_chmod),
        ("x32 socket", libc::SYS_socket),
    ]
    .map(|(name, call)| (name, 0x4000_0000 | call))
    .into();
    #[cfg(not(target_arch = "x86_64"))]
    Vec::new()
}

/// What the file system says of a file that the child is to leave alone.
#[derive(Debug, Eq, PartialEq)]
struct Metadata {
    mode: u32,
    length: u64,
    accessed: (i64, i64),
    modified: (i64, i64),
    changed: (i64, i64),
    attribute: Option<Vec<u8>>,
}

fn set_attribute(path: &Path, value: &std::ffi::CStr) {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let value = value.to_bytes();
    // SAFETY: two NUL-terminated strings and a value of the length given.
    let result = unsafe {
        libc::setxattr(
            path.as_ptr(),
            c"user.preck".as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    assert_eq!(result, 0, "{}", io::Error::last_os_error());
}

fn metadata(path: &Path) -> Metadata {
    let found = std::fs::metadata(path).unwrap();
    let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let mut value = [0u8; 16];
    // SAFETY: two NUL-terminated strings and a buffer of the length given.
    let length = unsafe {
        libc::getxattr(
            name.as_ptr(),
            c"user.preck".as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
        )
    };
    Metadata {
        mode: found.mode(),
        length: found.len(),
        accessed: (found.atime(), found.atime_nsec()),
        modified: (found.mtime(), found.mtime_nsec()),
        changed: (found.ctime(), found.ctime_nsec()),
        attribute: usize::try_from(length)
            .ok()
            .map(|length| value[..length].to_vec()),
    }
}

/// Issue #621: a content process finds nothing of the first process in `/proc`, under each rule
/// over paths, which is all that guards an open to read (issue #938). Without the lockdown it finds
/// all of it.
///
/// A process's `environ` and `cmdline` are those it was started with, so the test starts this
/// program again, with the secret in both, and that copy starts the children.
#[test]
fn a_content_process_cannot_read_the_first_process_through_proc() {
    if let Ok(secret) = std::env::var(SECRET_VARIABLE) {
        return be_the_first_process(&secret);
    }
    let secret = format!("made-up-secret-{}", std::process::id());
    let directory = tempfile::tempdir().unwrap();
    let working = directory.path().join(&secret);
    std::fs::create_dir(&working).unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_content_process_cannot_read_the_first_process_through_proc",
            "--nocapture",
        ])
        // A second name to run, which no test has: it is there for `cmdline`.
        .arg(&secret)
        .env(SECRET_VARIABLE, &secret)
        .current_dir(&working)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout).into_owned() +
        &String::from_utf8_lossy(&output.stderr);
    eprintln!("{said}");
    assert!(output.status.success(), "the first process failed");
    assert!(
        said.contains("the first process has looked"),
        "it did not run"
    );
}

fn be_the_first_process(secret: &str) {
    // An open file and a mapping of it, for `fd` and `maps`.
    let path = std::env::current_dir()
        .unwrap()
        .join(format!("{secret}-file"));
    std::fs::write(&path, secret).unwrap();
    let file = File::open(&path).unwrap();
    // SAFETY: a new private mapping of a file that is open, which lives as long as the process.
    let mapped = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            4096,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            std::os::fd::AsRawFd::as_raw_fd(&file),
            0,
        )
    };
    assert_ne!(mapped, libc::MAP_FAILED);
    let directory = tempfile::tempdir().unwrap();

    // Next to the listed files: the processes of the control groups, what the cores are doing
    // and which faults of the processor are left open. The second is not on every machine.
    let mut beside = vec![
        "sys/fs/cgroup/cgroup.procs".to_owned(),
        "sys/devices/system/cpu/cpu0/cpuidle".to_owned(),
        "sys/devices/system/cpu/vulnerabilities".to_owned(),
    ];
    if let Some(group) = lockdown_probe::group_of_this_process() {
        beside.push(group.join("cgroup.procs").display().to_string());
    }
    let there = |path: &str| Path::new("/").join(path).exists();
    assert!(there(&beside[0]) && there(&beside[2]));

    // A run against a file of its own, which is not on the list; `before` and `after` are
    // what the file system says of it.
    let target = std::env::current_dir().unwrap().join("not-on-the-list");
    let look = |rule| {
        let _ = std::fs::remove_file(&target);
        std::fs::write(&target, "unchanged").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        set_attribute(&target, c"before");
        // An old time: the clock that stamps files is coarse, so a change that follows the
        // write at once could leave the same time.
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000);
        File::options()
            .write(true)
            .open(&target)
            .and_then(|file| file.set_modified(old))
            .unwrap();
        let before = metadata(&target);
        let look = Look {
            first: std::process::id(),
            secret: secret.to_owned(),
            beside: beside.clone(),
            target: target.clone(),
        };
        let run = start(directory.path(), "", false, false, rule, Some(look));
        assert!(run.status.success(), "the child ended with {}", run.status);
        (run, before, metadata(&target))
    };
    const PLACES: [&str; 5] = ["environ", "maps", "cmdline", "fd", "cwd"];

    // With no lockdown it is all there to be found, and the file can be changed.
    let (open, before, after) = look("none");
    for path in &beside {
        if there(path) {
            assert_eq!(
                open.line(&format!("beside {path}:")),
                format!("beside {path}: ok")
            );
        }
    }
    for call in calls() {
        let line = open.line(&format!("call {}:", call.0));
        assert!(!line.ends_with("os error 1"), "{line}");
    }
    // CI's kernels have no x32, so without the filter there is no such call.
    for (call, _) in x32_calls() {
        assert_eq!(
            open.line(&format!("call {call}:")),
            format!("call {call}: os error {}", libc::ENOSYS)
        );
    }
    for call in ["setxattr", "fchmodat", "utimensat", "truncate"] {
        assert_eq!(
            open.line(&format!("call {call}:")),
            format!("call {call}: ok")
        );
    }
    assert_ne!(before.mode, after.mode);
    assert_ne!(before.length, after.length);
    assert_ne!(before.modified, after.modified);
    assert_ne!(before.attribute, after.attribute);
    for place in PLACES {
        assert_eq!(
            open.line(&format!("{place}:")),
            format!("{place}: found"),
            "{:?}",
            open.report
        );
    }

    let mut held_by = Vec::new();
    for rule in rules() {
        let (run, before, after) = look(rule);
        assert_eq!(run.line("holds a directory:"), "holds a directory: false");
        // A path that is not there in a namespace, and one that Landlock refuses.
        let (name, error) = if run.log.contains("held by a mount namespace") {
            ("a mount namespace", libc::ENOENT)
        } else {
            assert!(run.log.contains("held by Landlock)"), "{}", run.log);
            ("Landlock", libc::EACCES)
        };
        for place in PLACES {
            assert_eq!(
                run.line(&format!("{place}:")),
                format!("{place}: os error {error}"),
                "under {name}: {:?}\n{}",
                run.report,
                run.log
            );
        }
        for path in &beside {
            let error = if there(path) { error } else { libc::ENOENT };
            assert_eq!(
                run.line(&format!("beside {path}:")),
                format!(
                    "beside {path}: error {:?} (os error {error})",
                    io::Error::from_raw_os_error(error).kind()
                ),
                "under {name}"
            );
        }
        // Refused by the filter under either rule, and logged; the file is as it was.
        for (call, takes_a_path) in calls() {
            assert_eq!(
                run.line(&format!("call {call}:")),
                format!("call {call}: os error {}", libc::EPERM),
                "under {name}\n{}",
                run.log
            );
            let asked = if takes_a_path {
                format!("{call}(\"{}\")", target.display())
            } else {
                format!("{call}()")
            };
            assert!(
                run.log.contains(&format!("{asked} was refused (EPERM)")),
                "the log names {asked}:\n{}",
                run.log
            );
        }
        for (call, number) in x32_calls() {
            assert_eq!(
                run.line(&format!("call {call}:")),
                format!("call {call}: os error {}", libc::EPERM),
                "under {name}\n{}",
                run.log
            );
            assert!(
                run.log
                    .contains(&format!("system call {number} was refused (EPERM)")),
                "the log names {call}:\n{}",
                run.log
            );
        }
        assert_eq!(before, after, "under {name}");
        held_by.push(name);
    }
    // As CI sets it for the media process's tests: this machine is to have both rules.
    if std::env::var_os("PRECK_MEDIA_TESTS_NEED_BOTH").is_some() {
        assert_eq!(held_by, ["a mount namespace", "Landlock"]);
    }
    println!("the first process has looked, under {held_by:?}");
}

/// The start line says whether Landlock holds signals and abstract sockets (issue #939).
#[test]
fn the_start_line_of_a_content_process_says_whether_signals_are_held() {
    // SAFETY: with the flag `LANDLOCK_CREATE_RULESET_VERSION` (1) the call takes no structure.
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            1u32,
        )
    };
    let need_both = std::env::var_os("PRECK_MEDIA_TESTS_NEED_BOTH").is_some();
    if need_both {
        assert!(version >= 6, "Landlock version {version}");
    }
    let directory = tempfile::tempdir().unwrap();
    let mut namespace_works = false;
    for rule in rules() {
        let run = start(directory.path(), "/etc/passwd", false, false, rule, None);
        namespace_works |= run.log.contains("held by a mount namespace");
        let words = if version >= 6 {
            "signals and abstract sockets are held by Landlock"
        } else {
            "signals and abstract sockets are NOT held by Landlock"
        };
        assert!(run.log.contains(words), "{rule:?}\n{}", run.log);
    }
    if need_both {
        assert!(namespace_works, "this machine is to have a mount namespace");
    }
    // Without Landlock only a mount namespace starts the process.
    if namespace_works {
        let run = start(
            directory.path(),
            "/etc/passwd",
            false,
            false,
            NO_LANDLOCK,
            None,
        );
        assert!(
            run.log.contains(
                "signals and abstract sockets are NOT held by Landlock (there is no Landlock)"
            ),
            "{}",
            run.log
        );
    }
}

/// The acceptance criterion of issue #939: with the system call filter left out, a signal to the
/// first process fails under Landlock, whichever rule holds the paths. So does a connection to an
/// abstract socket of the first process; in a namespace there is no such socket to begin with.
#[test]
fn without_the_filter_landlock_holds_signals_and_abstract_sockets() {
    // SAFETY: with the flag `LANDLOCK_CREATE_RULESET_VERSION` (1) the call takes no structure.
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            1u32,
        )
    };
    // As CI sets it for the media process's tests: this machine is to have all of it.
    if std::env::var_os("PRECK_MEDIA_TESTS_NEED_BOTH").is_some() {
        assert!(version >= 6, "Landlock version {version}");
    }
    let reached = |rule: &str| {
        let directory = tempfile::tempdir().unwrap();
        let standard_error = directory.path().join("standard-error");
        let socket = format!("preck-lockdown-test-{}-{rule}", std::process::id());
        let address = SocketAddr::from_abstract_name(&socket).unwrap();
        // It listens until the child has reported.
        let _listener = UnixListener::bind_addr(&address).unwrap();
        let (reply, replies) = ipc::channel::<Vec<String>>().unwrap();
        let tries = Tries {
            reply,
            path: String::new(),
            program: String::new(),
            look: None,
            unlisted: false,
            signals_blocked: false,
            allow_list: false,
            reach: Some(Reach {
                first: std::process::id(),
                socket,
            }),
        };
        let mut process = Launcher::new()
            .program(Some(PathBuf::from(CHILD)))
            .lockdown(Some(Arc::new(ToFile {
                standard_error: standard_error.clone(),
                forbid_new_machine_code: false,
                stacks: false,
                rule: rule.to_owned(),
            })))
            .spawn(ChildKind::Content, Confinement::LockedDown, tries)
            .expect("a child with the Linux lockdown starts");
        let report = replies.recv().unwrap_or_else(|_| {
            panic!(
                "no report: {}",
                std::fs::read_to_string(&standard_error).unwrap_or_default()
            )
        });
        assert!(process.wait().unwrap().success());
        report
    };
    let refused = |what: &str| format!("{what}: error PermissionDenied (os error 1)");

    // The control: with nothing taken from the child, all of it works.
    assert_eq!(
        reached("none"),
        ["kill: ok", "tgkill: ok", "kill itself: ok", "connect: ok"]
    );
    for rule in rules() {
        let landlock = rule == "landlock";
        let without_filter = format!("{WITHOUT_FILTER}{rule}");
        let report = reached(&without_filter);
        // A namespace may be refused here; then Landlock holds the paths under either name.
        if version >= 6 {
            assert_eq!(report[0], refused("kill"), "{rule:?} {report:?}");
            assert_eq!(report[1], refused("tgkill"), "{rule:?} {report:?}");
        } else {
            assert_eq!(report[..2], ["kill: ok", "tgkill: ok"], "{rule:?}");
        }
        assert_eq!(report[2], "kill itself: ok", "{rule:?}");
        if landlock {
            let expected = if version >= 6 {
                refused("connect")
            } else {
                "connect: ok".to_owned()
            };
            assert_eq!(report[3], expected, "{rule:?}");
        } else {
            // In another network namespace the name is not there. Where a namespace is refused,
            // Landlock holds the paths, and the socket too.
            assert!(
                report[3].starts_with("connect: error ConnectionRefused") ||
                    report[3] == refused("connect") ||
                    version < 6,
                "{report:?}"
            );
        }
    }
}

/// [`ToFile`], for a child that tries the pipe of its sound.
struct ForTheSound {
    file: ToFile,
    /// Standard input is a pipe that is read, which the child is not to keep.
    read_end: bool,
}

impl Lockdown for ForTheSound {
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        self.file.prepare(kind, command)?;
        command.env(SOUND_VARIABLE, "1");
        if self.read_end {
            command.stdin(Stdio::piped());
        }
        Ok(())
    }
}

/// What the lockdown takes away at standard input is not the pipe of the child's sound
/// (`docs/design/media-rust.md`), and is a pipe that is read.
#[test]
fn the_pipe_of_its_sound_stays_with_a_locked_down_content_process() {
    for rule in rules() {
        for read_end in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let standard_error = directory.path().join("standard-error");
            let (mut sound, writer) = io::pipe().unwrap();
            let (reply, replies) = ipc::channel::<Vec<String>>().unwrap();
            let tries = Tries {
                reply,
                path: String::new(),
                program: String::new(),
                look: None,
                unlisted: false,
                signals_blocked: false,
                allow_list: false,
                reach: None,
            };
            let mut launcher = Launcher::new()
                .program(Some(PathBuf::from(CHILD)))
                .lockdown(Some(Arc::new(ForTheSound {
                    file: ToFile {
                        standard_error: standard_error.clone(),
                        forbid_new_machine_code: false,
                        stacks: false,
                        rule: rule.to_owned(),
                    },
                    read_end,
                })));
            if !read_end {
                launcher = launcher.sound(writer);
            }
            let mut process = launcher
                .spawn(ChildKind::Content, Confinement::LockedDown, tries)
                .expect("a child with the Linux lockdown starts");
            let report = replies.recv().unwrap_or_else(|_| {
                panic!(
                    "no report: {}",
                    std::fs::read_to_string(&standard_error).unwrap_or_default()
                )
            });
            assert!(process.wait().unwrap().success());
            if read_end {
                assert_eq!(report[0], "a pipe: false", "{rule:?} {report:?}");
            } else {
                assert_eq!(report, ["a pipe: true", "write: ok"], "{rule:?}");
                // It holds this process's copy of the writing end.
                drop(launcher);
                let mut heard = Vec::new();
                io::Read::read_to_end(&mut sound, &mut heard).unwrap();
                assert_eq!(heard, b"the sound of the child", "{rule:?}");
            }
        }
    }
}
