// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The lockdown of content and worker processes on Linux (issues #92 and #937,
//! `docs/design/process-lockdown-linux.md`).
//!
//! A child that has entered it can make only the system calls of
//! [`allow_list::content_rules`], and says what else it asked for. `--sandbox` is off by default
//! and nothing may call it a sandbox yet: what stays open is listed in the design note.
//!
//! What it does, in the child, from [`Lockdown::enter`], besides the rule over paths below:
//!
//! 1. It installs a handler for `SIGSYS`.
//! 2. It installs a system call filter (seccomp, through the crate `seccompiler`) that lets the
//!    listed calls through and answers every other with `SECCOMP_RET_TRAP` (with `ENOSYS`, if
//!    its number is newer than the list).
//! 3. A refused call therefore does not run. The kernel sends the calling thread `SIGSYS`; the
//!    handler writes one line to standard error that names what was asked for (the path of an
//!    open, the family of a socket, the program of an exec), and makes the call return `-EPERM`.
//!    The program sees an ordinary error (`PermissionDenied` in Rust), and nothing is killed.
//!    The line is written **the first time a process asks for that thing**; when it asks again
//!    the call is refused as before and nothing is written (`first_time`; issue #456: the
//!    backtrace of a panic opens the program's own file once for each frame, hundreds of times).
//! 4. If it was asked to, it also bans new machine code (`PR_SET_MDWE`).
//!
//! The handler reads the name of the path from the process's own memory with `process_vm_readv`,
//! which answers `EFAULT` for a bad address and does not fault, and it builds its line in a buffer
//! on the stack: it allocates nothing and takes no lock, as a signal handler must.
//!
//! **Opening a file to read is let through** (issue #938), as in the media process's lockdown:
//! the guard is a kernel rule over paths (issue #621). Before the filter is applied, a mount
//! namespace, or Landlock where that is refused, leaves the process the short list of
//! [`readable_paths`]: files that tell a program about the machine, in code that Servo does not
//! own (issue #94, `docs/design/process-other-files.md`), and the process's own threads. Of the
//! files that it can name, it can open only those, and only to read. `/proc` of the first process
//! and of every other process is not on the list, and no descriptor of a directory is left in the
//! child. Where neither rule works the child is not started. A file that is not listed is not
//! there (or, under Landlock, is refused) and the handler does not see it: the mode that writes
//! the calls down does ([`crate::lockdown_log`]). An open that writes is still refused by the
//! filter, and so are the calls that change a file's mode, owner, size, times or attributes,
//! because Landlock does not hold them. From Linux 6.12,
//! Landlock also holds signals and abstract sockets, as a second guard beside the filter
//! (issue #939). What stays open (the two outputs, among others) is listed in `docs/design/process-lockdown-linux.md`, section 2.5.

use std::collections::BTreeMap;
#[cfg(all(debug_assertions, target_env = "gnu"))]
use std::fs::File;
use std::io;
#[cfg(all(debug_assertions, target_env = "gnu"))]
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::Command;
#[cfg(all(debug_assertions, target_env = "gnu"))]
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};

use libc::{c_int, c_long, c_void};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, TargetArch, apply_filter_all_threads,
};

use crate::compiler_lockdown::CompilerLockdown;
use crate::kind::ChildKind;
use crate::lockdown::Lockdown;
#[cfg(all(debug_assertions, target_env = "gnu"))]
use crate::lockdown_log::{self, LogCalls};
use crate::media_lockdown::{self, Held, MediaLockdown, PathRule};
use crate::{allow_list, call_names};

/// `prctl` options from `linux/prctl.h` (Linux 6.3). The `libc` crate does not have them.
const PR_SET_MDWE: c_int = 65;
const PR_MDWE_REFUSE_EXEC_GAIN: libc::c_ulong = 1;

/// The most refusals that the handler writes. A page that tries a refused call in a loop, with a
/// new path each time, must not fill the log.
const MAXIMUM_LINES: usize = 5_000;

/// How many different refused calls are remembered, so that each is written once ([`first_time`]).
/// In the web platform tests no process was refused more than three things (issue #456); when
/// the places are all taken, a call that is not among them is written every time, up to
/// [`MAXIMUM_LINES`].
const REMEMBERED_CALLS: usize = 256;

/// The refused calls that have been written: a number made from the text of each one's line (the
/// kind of the process, its number, the call and what it asked for), or 0 for a free place.
static WRITTEN_CALLS: [AtomicU64; REMEMBERED_CALLS] =
    [const { AtomicU64::new(0) }; REMEMBERED_CALLS];

/// The size of the line that the handler builds. A longer line is cut, and still ends in a newline.
const LINE_CAPACITY: usize = 1024;

/// The most bytes of a path that the handler reads.
const PATH_CAPACITY: usize = 512;

/// The kind of the child that is locked down, for the handler to name it. Set before the filter.
static CHILD_KIND: AtomicU8 = AtomicU8::new(0);

/// The files that a program reads to learn about the machine, which the rule over paths leaves
/// it to read (see the module documentation). Each was seen in the log of a run of the smoke
/// test: the number of cores and the cores that are on (`/sys/devices/system/cpu/...`,
/// `/proc/stat`) by SpiderMonkey, glibc's `malloc` and Servo's thread booster; the process's own
/// start time (`/proc/self/stat`) by SpiderMonkey's `mozglue`; from
/// Servo's own thread booster, the capacity of each core
/// (`/sys/devices/system/cpu/cpuN/cpu_capacity`, below); from the allocator, the kernel's setting
/// for overcommitting memory. The files of the time zone are apart, in [`TIME_ZONE_SETTING`] and
/// [`TIME_ZONE_DATABASES`]: not every engine needs them.
/// The limit of the control group and the table of mounts are not among them: the first process
/// tells a content process how many threads to use (issue #938). No directory of `/proc` is on
/// the rule: `/proc/self/task` holds each thread's table of mounts, control group and
/// environment.
/// The paths are written out in `docs/design/process-other-files.md`.
pub const MACHINE_INFORMATION: &[&str] = &[
    "/proc/sys/vm/overcommit_memory",
    "/proc/stat",
    "/proc/self/stat",
    "/sys/devices/system/cpu/online",
    "/sys/devices/system/cpu/possible",
];

/// The machine's setting of its time zone.
pub const TIME_ZONE_SETTING: &[&str] = &["/etc/localtime"];

/// The directories of the time zone database, on the systems that `jiff` knows: the files in them
/// are read to work out the local time. They are public data of the system, and a path under one
/// of them is read as well as the directory itself (some of them do not exist on a given system,
/// and then the answer is "not found", not a refusal).
pub const TIME_ZONE_DATABASES: &[&str] = &[
    "/usr/share/zoneinfo",
    "/usr/share/lib/zoneinfo",
    "/etc/zoneinfo",
    "/system/usr/share/zoneinfo/tzdata",
    "/data/misc/zoneinfo/current/tzdata",
];

/// [`TIME_ZONE_SETTING`] and [`TIME_ZONE_DATABASES`] as a content or worker process has them.
/// SpiderMonkey reads the system's zone itself, for `Date`, and a build with it says so (the
/// feature `engine-reads-the-time-zone`). Else the zone comes with the options (issue #1976) and
/// these files are refused.
const CONTENT_TIME_ZONE_SETTING: &[&str] = if cfg!(feature = "engine-reads-the-time-zone") {
    TIME_ZONE_SETTING
} else {
    &[]
};
const CONTENT_TIME_ZONE_DATABASES: &[&str] = if cfg!(feature = "engine-reads-the-time-zone") {
    TIME_ZONE_DATABASES
} else {
    &[]
};

/// Whether `path` is one of [`MACHINE_INFORMATION`], or a file of the time zone where the engine
/// reads it;
/// or the capacity of one core
/// (`/sys/devices/system/cpu/cpu<number>/cpu_capacity`). A path with `..` or `//` in it is none of
/// them. The mode that writes the calls down names every other file that a child opens.
#[cfg(any(test, all(debug_assertions, target_env = "gnu")))]
pub(crate) fn is_machine_information(path: &[u8]) -> bool {
    if path.windows(3).any(|part| part == b"/..") || path.windows(2).any(|part| part == b"//") {
        return false;
    }
    if MACHINE_INFORMATION
        .iter()
        .chain(CONTENT_TIME_ZONE_SETTING)
        .any(|allowed| allowed.as_bytes() == path)
    {
        return true;
    }
    if CONTENT_TIME_ZONE_DATABASES.iter().any(|directory| {
        path.strip_prefix(directory.as_bytes())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
    }) {
        return true;
    }
    if let Some(rest) = path.strip_prefix(b"/sys/devices/system/cpu/cpu") &&
        let Some(core) = rest.strip_suffix(b"/cpu_capacity")
    {
        return !core.is_empty() && core.iter().all(u8::is_ascii_digit);
    }
    false
}

/// Whether `path` is the `stat` file of one of this process's threads
/// (`/proc/self/task/<number>/stat`). `mozglue` asks for it once, to work out the process's
/// start time. It is refused, `mozglue` then takes the time at which the program was started, and
/// the mode that writes the calls down says nothing about it.
#[cfg(any(test, all(debug_assertions, target_env = "gnu")))]
pub(crate) fn is_a_refused_thread_stat(path: &[u8]) -> bool {
    path.strip_prefix(b"/proc/self/task/")
        .and_then(|rest| rest.strip_suffix(b"/stat"))
        .is_some_and(|thread| !thread.is_empty() && thread.iter().all(u8::is_ascii_digit))
}

/// How many lines about refusals have been asked for: the refusals, less those that were asked
/// for before and are not written again.
static LINES: AtomicUsize = AtomicUsize::new(0);

/// Whether `text`, the line about a refused call up to what it asked for, is new in `written`:
/// the first call with a text is remembered and gives `true`, each later one gives `false`. It
/// runs in the handler, so it takes no lock and allocates nothing: a text is kept as a number
/// (FNV-1a, 64 bits) in the first free place after the one that the number points to, and a place
/// is taken with one compare-and-swap, so that of two threads that ask for the same thing at once
/// exactly one is told that it is new. Two different texts with the same number count as one,
/// and the second is never written; a program that wants to hide a refusal that way must first
/// be refused something that gives the same number, which is written. The text has the number of
/// the process in it: a child that a locked-down process makes with `fork` starts with a copy of
/// these places and still writes its own first refusal of each thing.
fn first_time(written: &[AtomicU64], text: &[u8]) -> bool {
    let mut number: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in text {
        number ^= u64::from(byte);
        number = number.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // 0 is a free place.
    let number = number.max(1);
    let first = (number % written.len() as u64) as usize;
    for step in 0..written.len() {
        let place = &written[(first + step) % written.len()];
        match place.compare_exchange(0, number, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(there) if there == number => return false,
            Err(_) => {},
        }
    }
    // Every place is taken by another call: written again rather than not at all.
    true
}

/// Whether the handler also writes the stack of each refused call. Set from the environment
/// variable below when the lockdown is entered.
static WRITE_STACKS: AtomicBool = AtomicBool::new(false);

/// If this is set in a child's environment (and is not `0`), the log also holds the stack of each
/// refused call, as the module and offset of each frame, for `addr2line`. It is how a refusal is
/// traced to the code that asked (see the work list in `docs/design/process-lockdown-linux.md`).
/// On glibc only. It is a debugging aid: it makes the handler call `backtrace`, which is not safe
/// in a signal handler if the thread was inside the allocator or the loader.
pub const STACKS_VARIABLE: &str = "PRECK_LOCKDOWN_STACKS";

#[cfg(target_arch = "x86_64")]
pub(crate) const ARCHITECTURE: TargetArch = TargetArch::x86_64;
#[cfg(target_arch = "aarch64")]
pub(crate) const ARCHITECTURE: TargetArch = TargetArch::aarch64;

/// The most threads of a content or worker process, where the kernel counts them by themselves
/// ([`counts_threads_per_namespace`]). The kernel does not apply the limit to the user `root`.
const MOST_THREADS: u64 = 512;

/// The most addresses of a content or worker process, in bytes, not memory in use. SpiderMonkey
/// reserves several GiB for each memory of a Wasm module.
const MOST_ADDRESS_SPACE: u64 = 1 << 40;

/// Whether the kernel of `release` (as `uname` gives it) counts the threads for `RLIMIT_NPROC`
/// in each user namespace by itself, which it does from Linux 5.14.
fn counts_threads_per_namespace(release: &str) -> bool {
    let mut numbers = release
        .split(|character: char| !character.is_ascii_digit())
        .map(str::parse::<u32>);
    matches!(
        (numbers.next(), numbers.next()),
        (Some(Ok(major)), Some(Ok(minor))) if (major, minor) >= (5, 14)
    )
}

/// The release of the running kernel, or nothing if it does not say.
fn kernel_release() -> String {
    // SAFETY: `uname` fills the structure that it is given, with NUL-terminated strings.
    unsafe {
        let mut system: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut system) != 0 {
            return String::new();
        }
        std::ffi::CStr::from_ptr(system.release.as_ptr())
            .to_string_lossy()
            .into_owned()
    }
}

/// Whether a limit on threads would count this process's threads alone: in a user namespace of
/// its own (which comes with the mount namespace), on a kernel of `release` that counts by it.
fn threads_are_counted_alone(held: Held, release: &str) -> bool {
    held == Held::MountNamespace && counts_threads_per_namespace(release)
}

/// Limit the threads of this process to `most`, where the kernel counts them by themselves.
/// Anywhere else it counts all of the user's for as long as the process lives, so that other
/// tabs and programs would use up the limit: none is set there. The lockdown of the media
/// process uses it too.
pub(crate) fn limit_threads(held: Held, most: u64) -> io::Result<()> {
    if threads_are_counted_alone(held, &kernel_release()) {
        media_lockdown::limit(libc::RLIMIT_NPROC, most)?;
    }
    Ok(())
}

/// The Linux test lockdown. See the [module documentation](self).
#[derive(Clone, Debug)]
pub struct LinuxLockdown {
    forbid_new_machine_code: bool,
    path_rule: PathRule,
    #[cfg(all(debug_assertions, target_env = "gnu"))]
    log_calls: Option<LogCalls>,
    #[cfg(all(debug_assertions, target_env = "gnu"))]
    log_file: Option<Arc<File>>,
}

impl LinuxLockdown {
    /// The lockdown that refuses opening files, making sockets and starting programs, and also
    /// bans new machine code.
    pub fn new() -> LinuxLockdown {
        LinuxLockdown {
            forbid_new_machine_code: true,
            path_rule: PathRule::default(),
            #[cfg(all(debug_assertions, target_env = "gnu"))]
            log_calls: None,
            #[cfg(all(debug_assertions, target_env = "gnu"))]
            log_file: None,
        }
    }

    /// Write down the calls of the child, instead of what `PRECK_LOCKDOWN_LOG` says
    /// ([`crate::lockdown_log`]; builds with debug assertions only).
    #[cfg(all(debug_assertions, target_env = "gnu"))]
    pub fn log_calls(mut self, calls: LogCalls) -> LinuxLockdown {
        self.log_calls = Some(calls);
        self
    }

    /// Where those lines go. Default: the standard error of the launcher.
    #[cfg(all(debug_assertions, target_env = "gnu"))]
    pub fn log_calls_to(mut self, file: File) -> LinuxLockdown {
        self.log_file = Some(Arc::new(file));
        self
    }

    /// Which kernel rule holds the paths. Default: a mount namespace, else Landlock.
    pub fn path_rule(mut self, rule: PathRule) -> LinuxLockdown {
        self.path_rule = rule;
        self
    }

    /// Whether the child also bans new machine code (`prctl(PR_SET_MDWE)`, Linux 6.3). The ban
    /// cannot be lifted, and an engine that makes machine code at run time (SpiderMonkey with its
    /// JIT) cannot run under it, so it is on only where the engine allows it. Default: on.
    pub fn forbid_new_machine_code(mut self, forbid: bool) -> LinuxLockdown {
        self.forbid_new_machine_code = forbid;
        self
    }
}

impl Default for LinuxLockdown {
    fn default() -> LinuxLockdown {
        LinuxLockdown::new()
    }
}

impl Lockdown for LinuxLockdown {
    /// A media process has a lockdown of its own ([`MediaLockdown`]), here with its default list.
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        match kind {
            ChildKind::Media => MediaLockdown::new().prepare(kind, command),
            ChildKind::Compiler => CompilerLockdown::new().prepare(kind, command),
            _ => {
                #[cfg(all(debug_assertions, target_env = "gnu"))]
                if let Some(calls) = match self.log_calls {
                    Some(calls) => Some(calls),
                    None => LogCalls::from_environment()?,
                } {
                    let output = match &self.log_file {
                        Some(file) => file.try_clone()?.into(),
                        None => io::stderr().as_fd().try_clone_to_owned()?,
                    };
                    lockdown_log::prepare(kind, calls, command, output)?;
                }
                Ok(())
            },
        }
    }

    fn thread_limit(&self, kind: ChildKind) -> Option<u64> {
        match kind {
            ChildKind::Media => MediaLockdown::new().thread_limit(kind),
            ChildKind::Compiler => CompilerLockdown::new().thread_limit(kind),
            _ => Some(MOST_THREADS),
        }
    }

    fn enter(&self, kind: ChildKind) -> io::Result<()> {
        if kind == ChildKind::Compiler {
            return CompilerLockdown::new().enter(kind);
        }
        if kind == ChildKind::Media {
            return MediaLockdown::new().enter(kind);
        }
        name_in_the_handler(kind);
        if std::env::var_os(STACKS_VARIABLE).is_some_and(|value| value != "0") {
            prepare_stacks();
            WRITE_STACKS.store(true, Ordering::Relaxed);
        }
        install_handler()?;

        let machine_code = if self.forbid_new_machine_code {
            match ban_new_machine_code() {
                Ok(()) => "banned",
                Err(error) => {
                    eprintln!(
                        "preck-lockdown: {} {}: new machine code is NOT banned, because the kernel \
                         refused PR_SET_MDWE ({error}); it needs Linux 6.3",
                        kind.label(),
                        std::process::id()
                    );
                    "not banned (the kernel refused)"
                },
            }
        } else {
            "not banned (this engine makes machine code)"
        };

        let (held, scopes) = media_lockdown::hold_paths(kind, &readable_paths(), self.path_rule)?;
        media_lockdown::limit(libc::RLIMIT_AS, MOST_ADDRESS_SPACE)?;
        limit_threads(held, MOST_THREADS)?;

        let makes_machine_code = !self.forbid_new_machine_code;
        #[cfg(all(debug_assertions, target_env = "gnu"))]
        let mut log = lockdown_log::Channel::from_environment()?;
        #[cfg(all(debug_assertions, target_env = "gnu"))]
        let enforced = log.as_ref().is_none_or(lockdown_log::Channel::enforces);
        #[cfg(not(all(debug_assertions, target_env = "gnu")))]
        let enforced = true;
        // The mode that writes down only the files has its filter put on before the list, which
        // lets no further filter be installed.
        #[cfg(all(debug_assertions, target_env = "gnu"))]
        if enforced && let Some(channel) = log.take() {
            channel.start(allow_list::content_rules(makes_machine_code)?)?;
        }
        // In the other modes the list is not enforced: the call goes on.
        for program in build_filters(enforced.then_some(makes_machine_code))? {
            apply_filter_all_threads(&program).map_err(|error| {
                io::Error::other(format!("the system call filter was refused: {error}"))
            })?;
        }
        // Last, so that the lockdown's own filters are on before the first call is asked about.
        #[cfg(all(debug_assertions, target_env = "gnu"))]
        if let Some(channel) = log {
            channel.start(allow_list::content_rules(makes_machine_code)?)?;
        }
        // One `write`, so that a line of another process cannot come in between its pieces:
        // `preck-headless smoke --sandbox` reads the process number from the start of this line
        // (`lockdown_started_in` in preck/headless/src/shell.rs) and requires it of every content
        // process, so that a run in which none was locked down cannot pass (issue #94). Change
        // the words "open, socket and exec are refused with EPERM and logged" in both places,
        // and in the test `the_child_says_that_it_is_locked_down`.
        let line = format!(
            "preck-lockdown: {} {}: open, socket and exec are refused with EPERM and logged (a few files \
             that describe the machine may be read, held by {}); {}; new \
             machine code is {machine_code}\n",
            kind.label(),
            std::process::id(),
            held.name(),
            scopes.words()
        );
        let _ = io::Write::write_all(&mut io::stderr(), line.as_bytes());
        Ok(())
    }
}

/// The lockdown of a content process up to its kernel rules, without the system call filter: for
/// the tests only, to show what those rules hold by themselves.
#[doc(hidden)]
pub fn hold_content_paths_only(rule: PathRule) -> io::Result<()> {
    media_lockdown::hold_paths(ChildKind::Content, &readable_paths(), rule).map(|_| ())
}

/// What the kernel rule over paths leaves a content or worker process to read (issue #621), and
/// nothing of another process. The files that have the number of a core in their name are worked
/// out here, before the rule is set, so that the list holds no directory of `/sys`. The time zone
/// databases, where the engine reads them, are the only directories on it.
fn readable_paths() -> Vec<PathBuf> {
    let cores: Vec<String> = std::fs::read_dir("/sys/devices/system/cpu")
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    paths_for(&cores)
}

/// [`readable_paths`] on a machine whose `/sys/devices/system/cpu` holds `cores` (and other names,
/// which are left out). A file that is not there is left out when the rule is set.
fn paths_for(cores: &[String]) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = MACHINE_INFORMATION
        .iter()
        .chain(CONTENT_TIME_ZONE_SETTING)
        .chain(CONTENT_TIME_ZONE_DATABASES)
        .map(PathBuf::from)
        .collect();
    for core in cores {
        let number = core.strip_prefix("cpu").unwrap_or("");
        if !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()) {
            paths.push(format!("/sys/devices/system/cpu/{core}/cpu_capacity").into());
        }
    }
    paths
}

/// The system calls that change a file's mode, owner, size, times or attributes. Landlock holds
/// none of them (`truncate` only since its third version), so the filter refuses them all, as the
/// media process's allow list does. Each has its name and the argument that holds its path, for
/// the log; `None` for one that works on a descriptor.
const METADATA_CALLS: &[(c_long, &str, Option<u8>)] = &[
    #[cfg(target_arch = "x86_64")]
    (libc::SYS_chmod, "chmod", Some(0)),
    (libc::SYS_fchmod, "fchmod", None),
    (libc::SYS_fchmodat, "fchmodat", Some(1)),
    (SYS_FCHMODAT2, "fchmodat2", Some(1)),
    #[cfg(target_arch = "x86_64")]
    (libc::SYS_chown, "chown", Some(0)),
    #[cfg(target_arch = "x86_64")]
    (libc::SYS_lchown, "lchown", Some(0)),
    (libc::SYS_fchown, "fchown", None),
    (libc::SYS_fchownat, "fchownat", Some(1)),
    (libc::SYS_truncate, "truncate", Some(0)),
    (libc::SYS_setxattr, "setxattr", Some(0)),
    (libc::SYS_lsetxattr, "lsetxattr", Some(0)),
    (libc::SYS_fsetxattr, "fsetxattr", None),
    (libc::SYS_removexattr, "removexattr", Some(0)),
    (libc::SYS_lremovexattr, "lremovexattr", Some(0)),
    (libc::SYS_fremovexattr, "fremovexattr", None),
    (SYS_SETXATTRAT, "setxattrat", Some(1)),
    (SYS_REMOVEXATTRAT, "removexattrat", Some(1)),
    (SYS_FILE_SETATTR, "file_setattr", Some(1)),
    (libc::SYS_utimensat, "utimensat", Some(1)),
    #[cfg(target_arch = "x86_64")]
    (libc::SYS_utime, "utime", Some(0)),
    #[cfg(target_arch = "x86_64")]
    (libc::SYS_utimes, "utimes", Some(0)),
    #[cfg(target_arch = "x86_64")]
    (libc::SYS_futimesat, "futimesat", Some(1)),
];

/// Calls of Linux 6.6, 6.13, 6.15 and 6.17 that the `libc` crate does not have, on every
/// architecture or on aarch64; the numbers are the same on every architecture.
const SYS_FCHMODAT2: c_long = 452;
const SYS_SETXATTRAT: c_long = 463;
const SYS_REMOVEXATTRAT: c_long = 466;
const SYS_FILE_SETATTR: c_long = 469;
const SYS_OPEN_TREE_ATTR: c_long = 467;

/// The bit that a system call number of the x32 interface has. Such a call has the architecture
/// of x86-64, so that a filter that compares exact numbers lets it through.
#[cfg(target_arch = "x86_64")]
const X32_SYSCALL_BIT: u32 = 0x4000_0000;

fn kind_code(kind: ChildKind) -> u8 {
    match kind {
        ChildKind::Worker => 1,
        ChildKind::Media => 2,
        ChildKind::Compiler => 3,
        _ => 0,
    }
}

/// Tell the handler which kind of process it writes about.
pub(crate) fn name_in_the_handler(kind: ChildKind) {
    CHILD_KIND.store(kind_code(kind), Ordering::Relaxed);
}

/// The system calls that the lockdown refuses whatever their arguments. Of `open` and `openat` it
/// refuses those that write ([`refuses_writing_opens`]).
fn refused_calls() -> Vec<c_long> {
    let mut calls = vec![
        libc::SYS_open_by_handle_at,
        libc::SYS_open_tree,
        SYS_OPEN_TREE_ATTR,
        libc::SYS_io_uring_setup,
        libc::SYS_socket,
        libc::SYS_execve,
        libc::SYS_execveat,
    ];
    // The older calls that x86-64 still has and aarch64 never had.
    #[cfg(target_arch = "x86_64")]
    calls.push(libc::SYS_creat);
    calls.extend(METADATA_CALLS.iter().map(|&(call, ..)| call));
    calls
}

/// Rules that match an open whose flags, argument `argument`, write, create or truncate: one for
/// each bit of [`allow_list::WRITING_FLAGS`], because a condition cannot ask for "not zero".
fn writes(argument: u8) -> io::Result<Vec<SeccompRule>> {
    (0..u64::BITS)
        .map(|bit| 1u64 << bit)
        .filter(|bit| allow_list::WRITING_FLAGS & bit != 0)
        .map(|bit| allow_list::rule(vec![allow_list::masked(argument, bit, bit)?]))
        .collect()
}

/// The filters, which are applied one after the other. Where two give different answers to one
/// call, the kernel takes the stricter.
///
/// With `enforced` (whether the engine makes machine code) only what is on the list of
/// [`allow_list::content_rules`] is let through. Without it, which is the mode that writes the
/// calls down, only the calls of [`refused_calls`] and the opens that write are refused.
fn build_filters(enforced: Option<bool>) -> io::Result<Vec<BpfProgram>> {
    let mut programs = Vec::new();
    if enforced.is_some() {
        programs.push(allow_list::threads_only()?);
    } else {
        // The refused calls, which trap, so that the handler can say what was asked for.
        let mut rules: BTreeMap<i64, Vec<SeccompRule>> = refused_calls()
            .into_iter()
            // An empty list of rules matches every call to it.
            .map(|call| (call, Vec::new()))
            .collect();
        rules.insert(libc::SYS_openat, writes(2)?);
        #[cfg(target_arch = "x86_64")]
        rules.insert(libc::SYS_open, writes(1)?);
        let refusing = SeccompFilter::new(
            rules,
            SeccompAction::Allow,
            SeccompAction::Trap,
            ARCHITECTURE,
        )
        .map_err(invalid)?;
        programs.push(BpfProgram::try_from(refusing).map_err(invalid)?);
    }
    #[cfg(target_arch = "x86_64")]
    programs.push(trap_x32_calls());
    programs.extend(keep_the_handler_and_hide_clone3()?);
    // Last: once the list is on, no further filter can be installed, because neither the call
    // that does it nor the `prctl` before it is on the list.
    if let Some(makes_machine_code) = enforced {
        programs.push(allow_list::filter(allow_list::content_rules(
            makes_machine_code,
        )?)?);
    }
    Ok(programs)
}

/// Trap every call of the x32 interface, also on a kernel that has none: seccomp sees the number
/// before the kernel says so. Written by hand, because `seccompiler` compares exact numbers. The
/// architecture is checked by the other filters.
#[cfg(target_arch = "x86_64")]
fn trap_x32_calls() -> BpfProgram {
    let step = |code: u32, jt, jf, k| seccompiler::sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    };
    vec![
        // The number is the first field of what the filter is given (`struct seccomp_data`).
        step(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        step(
            libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K,
            0,
            1,
            X32_SYSCALL_BIT,
        ),
        step(libc::BPF_RET | libc::BPF_K, 0, 0, libc::SECCOMP_RET_TRAP),
        step(libc::BPF_RET | libc::BPF_K, 0, 0, libc::SECCOMP_RET_ALLOW),
    ]
}

/// The filters that every lockdown here has beside its own.
pub(crate) fn keep_the_handler_and_hide_clone3() -> io::Result<Vec<BpfProgram>> {
    let arch = ARCHITECTURE;

    // `SIGSYS` keeps its handler. A library may reset the handlers of a process before it starts a
    // program: glibc's `posix_spawn`, which Rust's `Command` uses, does so in the child, and a
    // refused `execve` would then end that child with `SIGSYS` instead of an error and a line in
    // the log. A call that sets the action for `SIGSYS` is therefore answered with success and
    // does nothing. Asking what the action is (a null new action) works as before.
    let sets_sigsys = SeccompRule::new(vec![
        SeccompCondition::new(
            0,
            SeccompCmpArgLen::Dword,
            SeccompCmpOp::Eq,
            libc::SIGSYS as u64,
        )
        .map_err(invalid)?,
        // A new action, and no place for the old one: the call that glibc makes.
        SeccompCondition::new(1, SeccompCmpArgLen::Qword, SeccompCmpOp::Ne, 0).map_err(invalid)?,
        SeccompCondition::new(2, SeccompCmpArgLen::Qword, SeccompCmpOp::Eq, 0).map_err(invalid)?,
    ])
    .map_err(invalid)?;
    let keeping = SeccompFilter::new(
        BTreeMap::from([(libc::SYS_rt_sigaction, vec![sets_sigsys])]),
        SeccompAction::Allow,
        SeccompAction::Errno(0),
        arch,
    )
    .map_err(invalid)?;

    // `clone3` is answered with "not implemented", so that the C library starts its children
    // with `clone`, which it does when the kernel is older than `clone3`. A child that glibc
    // 2.41's `posix_spawn` starts with `clone3` was ended by `SIGSYS` at its first refused call
    // (`execve`) without running the handler, whatever the filter above did, which is what the
    // tests of this crate saw; started with `clone`, it gets the handler and an error. A thread
    // is started the same way, and glibc falls back to `clone` for it as well.
    let without_clone3 = SeccompFilter::new(
        BTreeMap::from([(libc::SYS_clone3, Vec::new())]),
        SeccompAction::Allow,
        SeccompAction::Errno(libc::ENOSYS as u32),
        arch,
    )
    .map_err(invalid)?;

    // `openat2` takes its flags in memory, which a filter cannot read. It is answered with "not
    // implemented", so that the C library falls back to `openat`.
    let without_openat2 = SeccompFilter::new(
        BTreeMap::from([(libc::SYS_openat2, Vec::new())]),
        SeccompAction::Allow,
        SeccompAction::Errno(libc::ENOSYS as u32),
        arch,
    )
    .map_err(invalid)?;

    let mut programs = Vec::new();
    for filter in [keeping, without_clone3, without_openat2] {
        let program: BpfProgram = filter.try_into().map_err(invalid)?;
        programs.push(program);
    }
    Ok(programs)
}

/// An error of the filter's making, as an `io::Error`.
pub(crate) fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("the system call filter could not be made: {error}"))
}

pub(crate) fn ban_new_machine_code() -> io::Result<()> {
    // SAFETY: `prctl` with these arguments reads nothing from memory.
    let result = unsafe { libc::prctl(PR_SET_MDWE, PR_MDWE_REFUSE_EXEC_GAIN, 0, 0, 0) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(crate) fn install_handler() -> io::Result<()> {
    // SAFETY: `sigaction` is given a fully initialised structure, and the handler is an
    // `extern "C"` function with the signature that `SA_SIGINFO` asks for.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_refused as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO;
        libc::sigemptyset(&mut action.sa_mask);
        if libc::sigaction(libc::SIGSYS, &action, std::ptr::null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// The handler of `SIGSYS`: it runs on the thread that made a refused call, instead of the call.
///
/// Everything it does is safe in a signal handler: it reads registers, builds a line in a buffer
/// on the stack, and calls `write`, `getpid` and `process_vm_readv`, which the filter lets
/// through. It then sets the return value of the refused call to `-EPERM`.
extern "C" fn on_refused(_signal: c_int, _info: *mut libc::siginfo_t, context: *mut c_void) {
    // SAFETY: `context` is the `ucontext_t` that the kernel gave this handler, for a thread that
    // was stopped at a system call; its registers are those of that call.
    unsafe {
        let saved_errno = *libc::__errno_location();
        let call = Registers::read(context);
        if write_line(&call) && WRITE_STACKS.load(Ordering::Relaxed) {
            write_stack();
        }
        Registers::set_result(context, -i64::from(libc::EPERM));
        *libc::__errno_location() = saved_errno;
    }
}

/// What the refused call was, as its registers say.
struct Registers {
    number: c_long,
    first: u64,
    second: u64,
}

impl Registers {
    #[cfg(target_arch = "x86_64")]
    unsafe fn read(context: *mut c_void) -> Registers {
        // SAFETY: the caller's.
        let registers = unsafe { &(*(context as *mut libc::ucontext_t)).uc_mcontext.gregs };
        Registers {
            // The kernel restores `rax` to the call's number before it signals.
            number: registers[libc::REG_RAX as usize] as c_long,
            first: registers[libc::REG_RDI as usize] as u64,
            second: registers[libc::REG_RSI as usize] as u64,
        }
    }

    #[cfg(target_arch = "aarch64")]
    unsafe fn read(context: *mut c_void) -> Registers {
        // SAFETY: the caller's.
        let registers = unsafe { &(*(context as *mut libc::ucontext_t)).uc_mcontext.regs };
        Registers {
            number: registers[8] as c_long,
            first: registers[0],
            second: registers[1],
        }
    }

    /// Make the refused call return `result` (`-EPERM`)
    /// when the handler returns.
    #[cfg(target_arch = "x86_64")]
    unsafe fn set_result(context: *mut c_void, result: i64) {
        // SAFETY: the caller's.
        unsafe {
            (*(context as *mut libc::ucontext_t)).uc_mcontext.gregs[libc::REG_RAX as usize] =
                result;
        }
    }

    #[cfg(target_arch = "aarch64")]
    unsafe fn set_result(context: *mut c_void, result: i64) {
        // SAFETY: the caller's.
        unsafe {
            (*(context as *mut libc::ucontext_t)).uc_mcontext.regs[0] = result as u64;
        }
    }
}

/// A line that is built in a buffer of fixed size, with no allocation.
pub(crate) struct Line {
    bytes: [u8; LINE_CAPACITY],
    length: usize,
}

impl Line {
    pub(crate) fn new() -> Line {
        Line {
            bytes: [0; LINE_CAPACITY],
            length: 0,
        }
    }

    /// Add text. What does not fit is dropped; the last byte is kept for the newline.
    pub(crate) fn text(&mut self, text: &[u8]) {
        for &byte in text {
            if self.length < LINE_CAPACITY - 1 {
                self.bytes[self.length] = byte;
                self.length += 1;
            }
        }
    }

    fn number(&mut self, mut number: u64) {
        let mut digits = [0u8; 20];
        let mut start = digits.len();
        loop {
            start -= 1;
            digits[start] = b'0' + (number % 10) as u8;
            number /= 10;
            if number == 0 {
                break;
            }
        }
        self.text(&digits[start..]);
    }

    /// Add text that came from the child, so that it cannot add a line or an escape sequence to
    /// the log: anything that is not printable ASCII is written as `\xNN`, and `"` and `\` get a
    /// backslash before them.
    pub(crate) fn escaped(&mut self, text: &[u8]) {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for &byte in text {
            match byte {
                b'"' | b'\\' => self.text(&[b'\\', byte]),
                0x20..=0x7e => self.text(&[byte]),
                _ => self.text(&[
                    b'\\',
                    b'x',
                    HEX[(byte >> 4) as usize],
                    HEX[(byte & 15) as usize],
                ]),
            }
        }
    }

    pub(crate) fn finish(&mut self) -> &[u8] {
        self.bytes[self.length] = b'\n';
        &self.bytes[..=self.length]
    }
}

/// Write the line about one refused call to standard error, if the process has not been refused
/// the same thing before. Returns whether a line was written.
///
/// With the stacks asked for ([`STACKS_VARIABLE`]) every refusal is written, also one that was
/// asked for before: the same file may be asked for from two places in the code, and the stack
/// is how they are told apart.
///
/// # Safety
///
/// Called only from the handler.
unsafe fn write_line(call: &Registers) -> bool {
    let mut line = Line::new();
    line.text(b"preck-lockdown: ");
    line.text(match CHILD_KIND.load(Ordering::Relaxed) {
        1 => b"worker process ",
        2 => b"media process ",
        3 => b"compiler process ",
        _ => b"content process ",
    });
    // SAFETY: `getpid` takes no arguments.
    line.number(unsafe { libc::getpid() } as u64);
    line.text(b": ");
    let start = line.length;
    describe(&mut line, call);
    if !WRITE_STACKS.load(Ordering::Relaxed) &&
        !first_time(&WRITTEN_CALLS, &line.bytes[..line.length])
    {
        return false;
    }

    let count = LINES.fetch_add(1, Ordering::Relaxed);
    if count > MAXIMUM_LINES {
        return false;
    }
    if count == MAXIMUM_LINES {
        line.length = start;
        line.text(b"that is enough: further refusals are counted but not written");
    } else {
        line.text(b" was refused (EPERM)");
    }

    let bytes = line.finish();
    // One write, so that lines of several threads do not mix. If it fails there is nowhere else
    // to say so.
    // SAFETY: `bytes` is a valid buffer of the length given.
    let _ = unsafe { libc::write(libc::STDERR_FILENO, bytes.as_ptr().cast(), bytes.len()) };
    count < MAXIMUM_LINES
}

/// The stack of the refused call, one frame to a line (`module(symbol+offset) [address]`),
/// written by glibc without allocating.
#[cfg(target_env = "gnu")]
fn write_stack() {
    let mut frames = [std::ptr::null_mut::<c_void>(); 40];
    // SAFETY: `frames` has room for the number of addresses asked for.
    unsafe {
        let count = libc::backtrace(frames.as_mut_ptr(), frames.len() as c_int);
        libc::backtrace_symbols_fd(frames.as_ptr(), count, libc::STDERR_FILENO);
    }
}

#[cfg(not(target_env = "gnu"))]
fn write_stack() {}

/// Make the first call of `backtrace` now, because it loads a library (`libgcc_s`), which opens a
/// file, which the lockdown refuses.
#[cfg(target_env = "gnu")]
fn prepare_stacks() {
    let mut frames = [std::ptr::null_mut::<c_void>(); 4];
    // SAFETY: as in `write_stack`.
    unsafe {
        libc::backtrace(frames.as_mut_ptr(), frames.len() as c_int);
    }
}

#[cfg(not(target_env = "gnu"))]
fn prepare_stacks() {}

/// Say what the call was: `openat("/etc/hosts")`, `socket(family AF_INET)`, `execve("/bin/ls")`.
fn describe(line: &mut Line, call: &Registers) {
    let number = call.number;
    if let Some(&(_, name, argument)) = METADATA_CALLS.iter().find(|known| known.0 == number) {
        match argument {
            Some(0) => describe_path(line, name, call.first),
            Some(_) => describe_path(line, name, call.second),
            None => {
                line.text(name.as_bytes());
                line.text(b"()");
            },
        }
        return;
    }
    let (name, path) = match number {
        n if n == libc::SYS_openat => ("openat", Some(call.second)),
        n if n == libc::SYS_execve => ("execve", Some(call.first)),
        n if n == libc::SYS_execveat => ("execveat", Some(call.second)),
        n if n == libc::SYS_open_tree => ("open_tree", Some(call.second)),
        n if n == SYS_OPEN_TREE_ATTR => ("open_tree_attr", Some(call.second)),
        _ => {
            #[cfg(target_arch = "x86_64")]
            if number == libc::SYS_open {
                return describe_path(line, "open", call.first);
            } else if number == libc::SYS_creat {
                return describe_path(line, "creat", call.first);
            }
            if number == libc::SYS_socket {
                line.text(b"socket(family ");
                describe_family(line, call.first as c_int);
                line.text(b")");
            } else if number == libc::SYS_open_by_handle_at {
                line.text(b"open_by_handle_at()");
            } else if number == libc::SYS_io_uring_setup {
                line.text(b"io_uring_setup()");
            } else if let Some(&(_, name)) =
                call_names::NAMES.iter().find(|known| known.0 == number)
            {
                line.text(name.as_bytes());
                line.text(b"()");
            } else {
                line.text(b"system call ");
                line.number(number as u64);
            }
            return;
        },
    };
    if let Some(address) = path {
        describe_path(line, name, address);
    }
}

fn describe_path(line: &mut Line, name: &str, address: u64) {
    line.text(name.as_bytes());
    line.text(b"(");
    let mut path = [0u8; PATH_CAPACITY];
    match read_own_memory(address, &mut path) {
        Some(read) => {
            line.text(b"\"");
            match path[..read].iter().position(|&byte| byte == 0) {
                Some(end) => line.escaped(&path[..end]),
                None => {
                    line.escaped(&path[..read]);
                    line.text(b"...");
                },
            }
            line.text(b"\"");
        },
        None => line.text(b"an unreadable path"),
    }
    line.text(b")");
}

/// Read up to `buffer.len()` bytes at `address` of this process, and say how many were read, or
/// `None` if none could be. A bad address is `EFAULT` here and not a fault in the handler.
fn read_own_memory(address: u64, buffer: &mut [u8]) -> Option<usize> {
    let local = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    let remote = libc::iovec {
        iov_base: address as usize as *mut c_void,
        iov_len: buffer.len(),
    };
    // SAFETY: both vectors are valid structures; the kernel checks the remote address.
    let read = unsafe { libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) };
    (read > 0).then_some(read as usize)
}

/// The name of an address family, or its number if it is not one of the common ones.
fn describe_family(line: &mut Line, family: c_int) {
    let name: &[u8] = match family {
        libc::AF_UNIX => b"AF_UNIX",
        libc::AF_INET => b"AF_INET",
        libc::AF_INET6 => b"AF_INET6",
        libc::AF_NETLINK => b"AF_NETLINK",
        libc::AF_PACKET => b"AF_PACKET",
        libc::AF_VSOCK => b"AF_VSOCK",
        other => {
            line.number(u64::from(other as u32));
            return;
        },
    };
    line.text(name);
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_kind_has_the_limit_on_threads_that_its_lockdown_sets() {
        use super::{ChildKind, LinuxLockdown, Lockdown};

        let lockdown = LinuxLockdown::new();
        assert_eq!(lockdown.thread_limit(ChildKind::Content), Some(512));
        assert_eq!(lockdown.thread_limit(ChildKind::Worker), Some(512));
        assert_eq!(lockdown.thread_limit(ChildKind::Media), Some(256));
    }

    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicU64;

    use super::{
        CONTENT_TIME_ZONE_DATABASES, CONTENT_TIME_ZONE_SETTING, Held, MACHINE_INFORMATION,
        counts_threads_per_namespace, first_time, is_a_refused_thread_stat, is_machine_information,
        paths_for, readable_paths, threads_are_counted_alone,
    };

    #[test]
    fn threads_are_counted_in_each_user_namespace_from_linux_5_14() {
        for release in [
            "5.14.0",
            "5.14.0-70.el9.x86_64",
            "5.15.0-1-generic",
            "6.1",
            "10.0",
        ] {
            assert!(counts_threads_per_namespace(release), "{release}");
        }
        for release in ["5.13.19", "5.4.0-150-generic", "4.19.0", "5", "", "linux"] {
            assert!(!counts_threads_per_namespace(release), "{release}");
        }
    }

    #[test]
    fn threads_are_limited_only_in_a_user_namespace_that_counts_them() {
        assert!(threads_are_counted_alone(Held::MountNamespace, "5.14.0"));
        assert!(!threads_are_counted_alone(Held::MountNamespace, "5.13.19"));
        assert!(!threads_are_counted_alone(Held::Landlock, "6.8.0"));
    }

    /// Issue #621: the list holds no directory but the time zone databases, and nothing of a
    /// thread (issue #938).
    #[test]
    fn everything_on_the_rule_over_paths_is_machine_information() {
        let listed = readable_paths();
        for path in listed {
            assert!(!path.starts_with("/proc/self/task"), "{}", path.display());
            assert!(
                is_machine_information(path.as_os_str().as_encoded_bytes()),
                "{}",
                path.display()
            );
        }
    }

    #[test]
    fn only_the_stat_file_of_a_thread_is_refused_without_a_line() {
        assert!(is_a_refused_thread_stat(b"/proc/self/task/12345/stat"));
        for path in [
            "/proc/self/task//stat",
            "/proc/self/task/12a/stat",
            "/proc/self/task/1/status",
            "/proc/self/task/1/mountinfo",
            "/proc/self/task/1/../../environ/stat",
            "/proc/1/task/1/stat",
        ] {
            assert!(!is_a_refused_thread_stat(path.as_bytes()), "{path}");
        }
    }

    #[test]
    fn the_files_of_the_cores_are_listed_one_by_one() {
        let cores = ["cpu0", "cpu12", "cpu", "cpufreq", "cpuidle", "online"].map(String::from);
        let fixed = paths_for(&[]);
        let added: Vec<PathBuf> = paths_for(&cores)
            .into_iter()
            .filter(|path| !fixed.contains(path))
            .collect();
        assert_eq!(
            added,
            [
                "/sys/devices/system/cpu/cpu0/cpu_capacity",
                "/sys/devices/system/cpu/cpu12/cpu_capacity",
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    fn a_refused_call_is_new_once() {
        let written = [const { AtomicU64::new(0) }; 8];
        let maps = b"content process 7: openat(\"/proc/self/maps\")";
        assert!(first_time(&written, maps));
        assert!(!first_time(&written, maps));
        assert!(!first_time(&written, maps));
        // Another path, another call and another process are each new once.
        for other in [
            &b"content process 7: openat(\"/proc/self/map\")"[..],
            b"content process 7: openat2(\"/proc/self/maps\")",
            b"content process 8: openat(\"/proc/self/maps\")",
            b"worker process 7: openat(\"/proc/self/maps\")",
            b"",
        ] {
            assert!(first_time(&written, other), "{other:?}");
            assert!(!first_time(&written, other), "{other:?}");
        }
        assert!(!first_time(&written, maps));
    }

    #[test]
    fn with_every_place_taken_a_new_call_is_written_each_time() {
        let written = [const { AtomicU64::new(0) }; 4];
        let texts: Vec<String> = (0..4)
            .map(|number| format!("openat(\"/{number}\")"))
            .collect();
        for text in &texts {
            assert!(first_time(&written, text.as_bytes()));
        }
        // The four that have a place are still known, wherever their place is.
        for text in &texts {
            assert!(!first_time(&written, text.as_bytes()), "{text}");
        }
        // A fifth has none, and is not mistaken for one of the four.
        assert!(first_time(&written, b"openat(\"/4\")"));
        assert!(first_time(&written, b"openat(\"/4\")"));
    }

    #[test]
    fn of_many_threads_that_ask_for_one_thing_one_is_told_it_is_new() {
        let written = [const { AtomicU64::new(0) }; 8];
        let new = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| first_time(&written, b"socket(family AF_INET)")))
                .collect();
            threads
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .filter(|new| *new)
                .count()
        });
        assert_eq!(new, 1);
    }

    /// What the mode that writes the calls down takes for listed, the rule over paths lets
    /// through. A core's capacity is not on every machine, so the test with a real child cannot
    /// say this of it.
    #[test]
    fn the_rule_over_paths_holds_what_counts_as_listed() {
        let listed = paths_for(&["cpu3".to_owned()]);
        for path in MACHINE_INFORMATION
            .iter()
            .chain(CONTENT_TIME_ZONE_SETTING)
            .chain(CONTENT_TIME_ZONE_DATABASES)
            .chain(&["/sys/devices/system/cpu/cpu3/cpu_capacity"])
        {
            assert!(is_machine_information(path.as_bytes()), "{path}");
            assert!(
                listed
                    .iter()
                    .any(|allowed| Path::new(path).starts_with(allowed)),
                "{path}"
            );
        }
    }

    #[test]
    fn the_files_on_the_list_are_machine_information() {
        for path in [
            "/proc/stat",
            "/proc/self/stat",
            "/sys/devices/system/cpu/online",
            "/sys/devices/system/cpu/possible",
            "/sys/devices/system/cpu/cpu0/cpu_capacity",
            "/sys/devices/system/cpu/cpu127/cpu_capacity",
            "/proc/sys/vm/overcommit_memory",
        ] {
            assert!(is_machine_information(path.as_bytes()), "{path}");
        }
    }

    #[test]
    fn the_time_zone_files_are_on_the_list_only_for_an_engine_that_reads_them() {
        for path in [
            "/etc/localtime",
            "/usr/share/zoneinfo",
            "/usr/share/zoneinfo/Europe/Berlin",
            "/usr/share/lib/zoneinfo/UTC",
            "/etc/zoneinfo",
            "/system/usr/share/zoneinfo/tzdata",
            "/data/misc/zoneinfo/current/tzdata",
        ] {
            assert_eq!(
                is_machine_information(path.as_bytes()),
                cfg!(feature = "engine-reads-the-time-zone"),
                "{path}"
            );
        }
    }

    #[test]
    fn nothing_else_is() {
        for path in [
            "",
            "/",
            "/proc",
            "/proc/self/status",
            "/proc/self/environ",
            "/proc/self/maps",
            "/proc/1/stat",
            "/proc/self/task//stat",
            "/proc/self/task/12a/stat",
            "/proc/self/task/1/stat",
            "/proc/self/task/1/status",
            "/proc/self/task/1/mountinfo",
            "/proc/self/task/../../../etc/passwd/../stat",
            "/proc/stat/",
            "/proc/self/../stat",
            "/proc//stat",
            "/etc/passwd",
            "proc/stat",
            "/proc/self/cgroup",
            "/proc/self/mountinfo",
            "/sys/fs/cgroup/cpu.max",
            "/sys/fs/cgroup/cgroup.controllers",
            "/sys/fs/cgroup/cpu/cpu.cfs_quota_us",
            "/sys/devices/system/cpu/cpu0/online",
            "/sys/devices/system/cpu/cpu/cpu_capacity",
            "/sys/devices/system/cpu/cpux/cpu_capacity",
            "/sys/devices/system/cpu/cpu0/cpu_capacity/x",
            "/sys/devices/system/cpu/cpu0/../cpu_capacity",
            "/sys/fs/cgroup/memory.max",
            "/etc/localtime/x",
            "/etc/localtimes",
            "/etc/passwd",
            "/proc/sys/vm/overcommit_ratio",
            "/proc/sys/kernel/random/uuid",
            "/usr/share/zoneinfox",
            "/usr/share/zoneinfo../shadow",
            "/usr/share/zoneinfo/../../../etc/shadow",
            "/usr/share",
            "/etc/zoneinfo2/UTC",
        ] {
            assert!(!is_machine_information(path.as_bytes()), "{path:?}");
        }
    }
}
