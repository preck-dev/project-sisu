// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The lockdown of the media process on Linux (issue #460,
//! `docs/design/process-broker/454-media-process.md`, sections 8.3 and 8.7).
//!
//! Unlike the test lockdown of a content process ([`LinuxLockdown`](crate::LinuxLockdown)), which
//! lists what to refuse, this one lists what to allow. The media process is there to run code on
//! hostile input, so what is not listed is refused.
//!
//! * **Paths** are held by a kernel rule. The child makes a new user, mount and network namespace,
//!   builds an empty root in memory, binds the listed files and directories into it read-only and
//!   makes it its root: a path that is not listed does not exist. Where the system refuses that,
//!   **Landlock** holds the list instead. Where neither works, the child is not started.
//! * **System calls** are an allow list (seccomp). A call that is not on it gets `EPERM` and a
//!   line in the log, and nothing is killed.
//! * **Sockets:** none can be made or connected. The sound server is no exception: a client of
//!   it can do far more than play, so decoded sound leaves this process through a pipe
//!   ([`MediaLockdown::sound`]).
//! * No new machine code, and no file mapped as code once the lockdown is on: whoever needs a
//!   library loads it before. A limit on the address space and, where the kernel counts them by
//!   themselves, on the number of threads, no
//!   capability in the new namespace, and no descriptor from before but the standard ones (not
//!   the input) and the channels to the launcher.
//!
//! The list is given by the first process ([`MediaLockdown`]) and reaches the child in its
//! environment, which the launcher's [`Lockdown::prepare`] writes: the child needs it before it
//! receives anything.

use std::collections::BTreeMap;
use std::ffi::{CString, OsStr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::{fs, io};

use libc::{c_int, c_long};
use seccompiler::{BpfProgram, apply_filter_all_threads};

use crate::error::NO_PATH_RULE;
use crate::kind::ChildKind;
use crate::lockdown::Lockdown;
use crate::{allow_list, linux};

const READ_VARIABLE: &str = "PRECK_MEDIA_READ";
const PATH_RULE_VARIABLE: &str = "PRECK_MEDIA_PATH_RULE";
const ADDRESS_SPACE_VARIABLE: &str = "PRECK_MEDIA_MAX_ADDRESS_SPACE";
const THREADS_VARIABLE: &str = "PRECK_MEDIA_MAX_THREADS";
/// The number of the writing end of the sound's pipe in the child.
const SOUND_VARIABLE: &str = "PRECK_MEDIA_SOUND";

/// The writing end of the sound's pipe, once the lockdown has kept it; -1 is none.
static SOUND: AtomicI32 = AtomicI32::new(-1);

/// In a media process that has locked itself down: the writing end of the pipe that its sound
/// goes through ([`MediaLockdown::sound`]). There is one, and it is given once.
pub fn media_sound_pipe() -> Option<OwnedFd> {
    let descriptor = SOUND.swap(-1, Ordering::SeqCst);
    // SAFETY: the number was kept open by `enter` for this caller, and is given out once.
    (descriptor >= 0).then(|| unsafe { OwnedFd::from_raw_fd(descriptor) })
}

/// Room for the engine, the library's plug-ins and the frames of a large video. The limit is on
/// addresses, not on memory in use.
const DEFAULT_ADDRESS_SPACE: u64 = 16 << 30;
const DEFAULT_THREADS: u64 = 256;

#[cfg(target_arch = "x86_64")]
const LIBRARIES: &str = "/usr/lib/x86_64-linux-gnu";
#[cfg(target_arch = "aarch64")]
const LIBRARIES: &str = "/usr/lib/aarch64-linux-gnu";

/// Which kernel rule holds the list of paths.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PathRule {
    /// A mount namespace, or Landlock where a namespace is refused.
    #[default]
    MountNamespaceElseLandlock,
    /// Landlock only, as where a namespace is refused.
    Landlock,
}

/// What a media process may reach. Give it to the launcher of a media child
/// ([`Launcher::lockdown`](crate::Launcher::lockdown)).
///
/// The default list holds the system's GStreamer plug-ins, glib's character set tables, the
/// loader's cache, the files that describe the machine and the time zone files. **It does not
/// hold the libraries that the plug-ins link:** those depend on the build's GStreamer, so whoever
/// starts the process names them with [`read`](MediaLockdown::read).
#[derive(Clone, Debug)]
pub struct MediaLockdown {
    read: Vec<PathBuf>,
    registry: Option<PathBuf>,
    /// Held until the launcher that has this lockdown is dropped.
    sound: Option<Arc<OwnedFd>>,
    path_rule: PathRule,
    max_address_space: u64,
    max_threads: u64,
}

impl Default for MediaLockdown {
    fn default() -> MediaLockdown {
        MediaLockdown::new()
    }
}

impl MediaLockdown {
    pub fn new() -> MediaLockdown {
        let mut read: Vec<PathBuf> = [
            "/etc/ld.so.cache",
            "/usr/lib/charset.alias",
            "/proc/self/cmdline",
            // Its test reads from the table that nothing is mounted to be written.
            "/proc/self/cgroup",
            "/proc/self/mountinfo",
            "/sys/devices/system/cpu",
        ]
        .iter()
        .chain(linux::MACHINE_INFORMATION)
        .chain(linux::TIME_ZONE_SETTING)
        .chain(linux::TIME_ZONE_DATABASES)
        .map(PathBuf::from)
        .collect();
        for directory in ["gstreamer-1.0", "gconv"] {
            read.push(Path::new(LIBRARIES).join(directory));
        }
        MediaLockdown {
            read,
            registry: None,
            sound: None,
            path_rule: PathRule::default(),
            max_address_space: DEFAULT_ADDRESS_SPACE,
            max_threads: DEFAULT_THREADS,
        }
    }

    /// Add a file or a directory that the process may read. A path that does not exist is left
    /// out. It must be absolute, with no `..`, and neither `/` nor a directory of `/proc`.
    pub fn read(mut self, path: impl Into<PathBuf>) -> MediaLockdown {
        self.read.push(path.into());
        self
    }

    /// The library's registry, which the first process has made. It is read and never written.
    pub fn registry(mut self, path: impl Into<PathBuf>) -> MediaLockdown {
        self.registry = Some(path.into());
        self
    }

    /// The writing end of the pipe that the sound goes through. The child is the only process
    /// that is given it: whoever starts the child drops the launcher after the start, and with it
    /// this copy.
    pub fn sound(mut self, pipe: OwnedFd) -> MediaLockdown {
        self.sound = Some(Arc::new(pipe));
        self
    }

    pub fn path_rule(mut self, rule: PathRule) -> MediaLockdown {
        self.path_rule = rule;
        self
    }

    /// The limit on the process's address space, in bytes.
    pub fn max_address_space(mut self, bytes: u64) -> MediaLockdown {
        self.max_address_space = bytes;
        self
    }

    /// The limit on the process's threads. The kernel holds the process to it only where it
    /// counts its threads by themselves: in a user namespace of its own, from Linux 5.14, and
    /// not for the user `root`. Everywhere the first process looks at the number from time to
    /// time and ends a process that is over it
    /// ([`ChildProcess::threads_over_limit`](crate::ChildProcess::threads_over_limit)).
    pub fn max_threads(mut self, threads: u64) -> MediaLockdown {
        self.max_threads = threads;
        self
    }

    /// What the child was told by [`Lockdown::prepare`].
    fn from_environment() -> io::Result<MediaLockdown> {
        let variable = |name: &str| {
            std::env::var_os(name).ok_or_else(|| {
                io::Error::other(format!(
                    "the launcher did not say what the media process may reach ({name})"
                ))
            })
        };
        let number = |name: &str| {
            variable(name)?
                .to_str()
                .and_then(|text| text.parse::<u64>().ok())
                .ok_or_else(|| io::Error::other(format!("{name} is not a number")))
        };
        Ok(MediaLockdown {
            read: std::env::split_paths(&variable(READ_VARIABLE)?).collect(),
            registry: None,
            sound: None,
            path_rule: match std::env::var_os(PATH_RULE_VARIABLE) {
                Some(rule) if rule == "landlock" => PathRule::Landlock,
                _ => PathRule::MountNamespaceElseLandlock,
            },
            max_address_space: number(ADDRESS_SPACE_VARIABLE)?,
            max_threads: number(THREADS_VARIABLE)?,
        })
    }

    /// Every listed path, checked.
    fn checked_list(&self) -> io::Result<Vec<PathBuf>> {
        let list: Vec<PathBuf> = self.read.iter().chain(&self.registry).cloned().collect();
        for path in &list {
            check_listed_path(path)?;
        }
        Ok(list)
    }
}

/// A list that named `/`, or a directory of `/proc`, would not be a list.
fn check_listed_path(path: &Path) -> io::Result<()> {
    let plain = path.is_absolute() &&
        path.components()
            .all(|part| matches!(part, Component::RootDir | Component::Normal(_)));
    let everything = path.parent().is_none() || (path.starts_with("/proc") && path.is_dir());
    if plain && !everything {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} cannot be on the media process's list", path.display()),
        ))
    }
}

impl Lockdown for MediaLockdown {
    fn thread_limit(&self, _: ChildKind) -> Option<u64> {
        Some(self.max_threads)
    }

    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        only_media(kind)?;
        let list = self.checked_list()?;
        let list = std::env::join_paths(list)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error.to_string()))?;
        // What the user's environment says does not widen the list, nor name a display.
        for name in [
            PATH_RULE_VARIABLE,
            SOUND_VARIABLE,
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "XAUTHORITY",
            "DBUS_SESSION_BUS_ADDRESS",
            "PULSE_SERVER",
            "PIPEWIRE_REMOTE",
        ] {
            command.env_remove(name);
        }
        command
            .env(READ_VARIABLE, list)
            .env(ADDRESS_SPACE_VARIABLE, self.max_address_space.to_string())
            .env(THREADS_VARIABLE, self.max_threads.to_string())
            // The library makes no registry, starts no scanner and writes no machine code.
            .env("GST_REGISTRY_UPDATE", "no")
            .env("GST_REGISTRY_FORK", "no")
            .env("ORC_CODE", "backup")
            // Each arena of the C library reserves 64 MiB of the address space.
            .env("MALLOC_ARENA_MAX", "4")
            .stdin(Stdio::null());
        if let Some(registry) = &self.registry {
            command.env("GST_REGISTRY", registry);
        }
        if self.path_rule == PathRule::Landlock {
            command.env(PATH_RULE_VARIABLE, "landlock");
        }
        // Nothing that is open in this process is left open in the child's program, but the
        // sound's pipe.
        let sound: Option<RawFd> = self.sound.as_ref().map(|pipe| pipe.as_raw_fd());
        if let Some(sound) = sound {
            command.env(SOUND_VARIABLE, sound.to_string());
        }
        // SAFETY: the closure runs between `fork` and `exec` and makes two system calls.
        unsafe {
            command.pre_exec(move || {
                let marked = libc::syscall(
                    libc::SYS_close_range,
                    3 as libc::c_uint,
                    libc::c_uint::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                );
                if marked != 0 {
                    return Err(io::Error::last_os_error());
                }
                if let Some(sound) = sound &&
                    libc::fcntl(sound, libc::F_SETFD, 0) != 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Ok(())
    }

    fn enter(&self, kind: ChildKind) -> io::Result<()> {
        only_media(kind)?;
        let told = MediaLockdown::from_environment()?;
        let (held, scopes) = told.hold_listed_paths()?;
        limit(libc::RLIMIT_AS, told.max_address_space)?;
        linux::limit_threads(held, told.max_threads)?;
        // Unlike in a content process, a kernel that has no such ban stops the start.
        linux::ban_new_machine_code().map_err(|error| {
            context(
                error,
                "new machine code cannot be banned (PR_SET_MDWE, Linux 6.3)",
            )
        })?;
        linux::name_in_the_handler(kind);
        linux::install_handler()?;
        for program in build_filters()? {
            apply_filter_all_threads(&program).map_err(|error| {
                io::Error::other(format!("the system call filter was refused: {error}"))
            })?;
        }
        let line = format!(
            "preck-lockdown: media process {}: the listed files can be read ({}), nothing can be \
             written; {}; other system calls are refused with EPERM and logged\n",
            std::process::id(),
            held.name(),
            scopes.words()
        );
        let _ = io::Write::write_all(&mut io::stderr(), line.as_bytes());
        Ok(())
    }
}

fn only_media(kind: ChildKind) -> io::Result<()> {
    if kind == ChildKind::Media {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "the lockdown of the media process is not one of a {}",
            kind.label()
        )))
    }
}

/// Which of the two holds the paths.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Held {
    MountNamespace,
    Landlock,
}

impl Held {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Held::MountNamespace => "a mount namespace",
            Held::Landlock => "Landlock",
        }
    }
}

/// Whether Landlock keeps the process's signals and abstract sockets inside its lockdown, and why
/// not where it does not. The start line of the lockdown says it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Scopes {
    Held,
    LandlockTooOld,
    NoLandlock,
}

impl Scopes {
    /// `version` is the kernel's version of Landlock, `None` where it has none to give.
    fn of(version: Option<c_long>) -> Scopes {
        match version.map(landlock_scopes) {
            None => Scopes::NoLandlock,
            Some(0) => Scopes::LandlockTooOld,
            Some(_) => Scopes::Held,
        }
    }

    pub(crate) fn words(self) -> &'static str {
        match self {
            Scopes::Held => "signals and abstract sockets are held by Landlock",
            Scopes::LandlockTooOld => {
                "signals and abstract sockets are NOT held by Landlock (the kernel's is older \
                 than version 6, Linux 6.12)"
            },
            Scopes::NoLandlock => {
                "signals and abstract sockets are NOT held by Landlock (there is no Landlock)"
            },
        }
    }
}

/// The first half of the lockdown, without the system call filter: for the tests only, to show
/// that the kernel rule over paths holds by itself.
#[doc(hidden)]
pub fn hold_media_paths_only() -> io::Result<()> {
    MediaLockdown::from_environment()?
        .hold_listed_paths()
        .map(|_| ())
}

/// Hold this process to `list`, to read only, with a mount namespace or with Landlock. It must
/// have one thread. The lockdown of a content process uses it too ([`crate::linux`]).
///
/// Where the kernel's Landlock can, the process also gets no signal to, and no connection to an
/// abstract socket of, a process outside its own lockdown (issue #939), whichever of the two
/// holds the paths.
pub(crate) fn hold_paths(
    kind: ChildKind,
    list: &[PathBuf],
    path_rule: PathRule,
) -> io::Result<(Held, Scopes)> {
    // A namespace and Landlock hold the thread that asks, and those it starts afterwards.
    let threads = fs::read_dir("/proc/self/task")?.count();
    if threads != 1 {
        return Err(io::Error::other(format!(
            "the {} has {threads} threads; it must lock itself down before it starts any",
            kind.label()
        )));
    }
    // SAFETY: `prctl` with these arguments reads nothing from memory.
    check(unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) })?;
    drop_descriptors()?;

    let refused = match path_rule {
        PathRule::MountNamespaceElseLandlock => try_a_namespace().err(),
        PathRule::Landlock => Some(io::Error::other("it was not asked for")),
    };
    let Some(refused) = refused else {
        enter_namespace(list)
            .map_err(|error| context(error, "the mount namespace could not be made"))?;
        // After the namespace, so that its mounts are made before anything of Landlock is on.
        let scopes = scope_with_landlock().map_err(|error| {
            context(
                error,
                "Landlock could not hold signals and abstract sockets",
            )
        })?;
        return Ok((Held::MountNamespace, scopes));
    };
    let without = format!("there is no mount namespace ({refused}), and Landlock does not work");
    // Asked first and by itself: only a kernel that has no Landlock at all is "neither".
    let version = landlock_version()
        .map_err(|error| context(error, &format!("{NO_PATH_RULE}: {without}")))?;
    let scopes = restrict_with_landlock(version, list).map_err(|error| context(error, &without))?;
    std::env::set_current_dir("/")?;
    Ok((Held::Landlock, scopes))
}

impl MediaLockdown {
    fn hold_listed_paths(&self) -> io::Result<(Held, Scopes)> {
        let list = self.checked_list()?;
        hold_paths(ChildKind::Media, &list, self.path_rule)
    }
}

fn context(error: io::Error, what: &str) -> io::Error {
    io::Error::new(error.kind(), format!("{what} ({error})"))
}

fn check(result: c_int) -> io::Result<c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

fn c_string(text: &OsStr) -> io::Result<CString> {
    CString::new(text.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a path with a NUL in it"))
}

/// Lower a limit to `value`; one that is lower already stays.
pub(crate) fn limit(resource: libc::__rlimit_resource_t, value: u64) -> io::Result<()> {
    let mut old = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `old` is a valid place for the answer.
    check(unsafe { libc::getrlimit(resource, &mut old) })?;
    let value = (value as libc::rlim_t).min(old.rlim_max);
    let new = libc::rlimit {
        rlim_cur: value,
        rlim_max: value,
    };
    // SAFETY: `new` is a valid structure.
    check(unsafe { libc::setrlimit(resource, &new) })?;
    Ok(())
}

/// Put `/dev/null` in the place of every descriptor that is not one of the two outputs or one of
/// the channels to the launcher (`ipc-channel` makes those as `SOCK_SEQPACKET` sockets). The
/// numbers stay taken, so that whoever holds one does not come to hold something else. The pipe
/// for the crash trace stays too, and the writing end of a sound's pipe: a media process has its
/// number in the environment, and a content process has it as standard input
/// ([`Launcher::sound`](crate::Launcher::sound)).
pub(crate) fn drop_descriptors() -> io::Result<()> {
    let sound: Option<c_int> = std::env::var(SOUND_VARIABLE)
        .ok()
        .and_then(|number| number.parse().ok());
    let trace: Option<c_int> = std::env::var(crate::crash_trace::VARIABLE)
        .ok()
        .and_then(|number| number.parse().ok());
    let null = fs::File::open("/dev/null")?;
    let open: Vec<c_int> = fs::read_dir("/proc/self/fd")?
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    for descriptor in open {
        // SAFETY: both are places of the size that the calls are told; a number that is no
        // longer open (that of the directory just read) is an error and is left alone.
        unsafe {
            let mut status: libc::stat = std::mem::zeroed();
            if descriptor == null.as_raw_fd() || libc::fstat(descriptor, &mut status) != 0 {
                continue;
            }
            let mut socket_type: c_int = 0;
            let mut length = size_of::<c_int>() as libc::socklen_t;
            let channel = libc::getsockopt(
                descriptor,
                libc::SOL_SOCKET,
                libc::SO_TYPE,
                (&raw mut socket_type).cast(),
                &mut length,
            ) == 0 &&
                socket_type == libc::SOCK_SEQPACKET;
            let directory = status.st_mode & libc::S_IFMT == libc::S_IFDIR;
            let pipe = status.st_mode & libc::S_IFMT == libc::S_IFIFO;
            let kept = match descriptor {
                // Only a pipe that is written: there is nothing to read from it.
                0 => pipe && libc::fcntl(0, libc::F_GETFL) & libc::O_ACCMODE == libc::O_WRONLY,
                1 | 2 => !directory,
                _ if Some(descriptor) == trace => pipe,
                _ if Some(descriptor) == sound => {
                    if pipe {
                        SOUND.store(descriptor, Ordering::SeqCst);
                    }
                    pipe
                },
                _ => channel,
            };
            if !kept {
                check(libc::dup3(null.as_raw_fd(), descriptor, 0))?;
            }
        }
    }
    Ok(())
}

/// Make the namespaces in this process, with the user and group mapped to themselves.
fn unshare() -> io::Result<()> {
    // SAFETY: these take no arguments.
    let (user, group) = unsafe { (libc::geteuid(), libc::getegid()) };
    // SAFETY: `unshare` takes only flags.
    check(unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS | libc::CLONE_NEWNET) })?;
    fs::write("/proc/self/setgroups", "deny")?;
    fs::write("/proc/self/uid_map", format!("{user} {user} 1"))?;
    fs::write("/proc/self/gid_map", format!("{group} {group} 1"))
}

/// Whether the system lets this program have the namespaces and mount in them, tried in a copy of
/// this process: some systems let the namespace be made and refuse what is done in it, and there
/// is no way back out of one.
fn try_a_namespace() -> io::Result<()> {
    // SAFETY: the process has one thread (checked by the caller), so the copy may go on as a
    // program does; it leaves with `_exit`.
    let child = check(unsafe { libc::fork() })?;
    if child == 0 {
        let tried = unshare().and_then(|()| {
            let root = new_root()?;
            make_read_only(&root)
        });
        let code = tried.map_or_else(|error| error.raw_os_error().unwrap_or(255), |()| 0);
        // SAFETY: ends the copy without running what the parent is to run.
        unsafe { libc::_exit(code) };
    }
    let mut status = 0;
    // SAFETY: `child` was just made here.
    check(unsafe { libc::waitpid(child, &mut status, 0) })?;
    if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(libc::WEXITSTATUS(status)))
    }
}

fn mount(source: Option<&OsStr>, target: &Path, kind: Option<&str>, flags: u64) -> io::Result<()> {
    let source = source.map(c_string).transpose()?;
    let target = c_string(target.as_os_str())?;
    let kind = kind.map(|kind| c_string(OsStr::new(kind))).transpose()?;
    let pointer =
        |text: &Option<CString>| text.as_ref().map_or(std::ptr::null(), |text| text.as_ptr());
    // SAFETY: every string is NUL-terminated or null, and outlives the call.
    check(unsafe {
        libc::mount(
            pointer(&source),
            target.as_ptr(),
            pointer(&kind),
            flags as libc::c_ulong,
            std::ptr::null(),
        )
    })?;
    Ok(())
}

/// Where the new root is put together. What is there outside is hidden in this namespace only,
/// after the listed paths have been taken hold of.
const NEW_ROOT: &str = "/tmp";

fn new_root() -> io::Result<PathBuf> {
    // Nothing that happens here is to reach the system's mounts.
    mount(None, Path::new("/"), None, libc::MS_REC | libc::MS_PRIVATE)?;
    let root = PathBuf::from(NEW_ROOT);
    mount(
        Some(OsStr::new("tmpfs")),
        &root,
        Some("tmpfs"),
        libc::MS_NOSUID | libc::MS_NODEV,
    )?;
    Ok(root)
}

/// `struct mount_attr` of `linux/mount.h`.
#[repr(C)]
struct MountAttributes {
    set: u64,
    clear: u64,
    propagation: u64,
    user_namespace: u64,
}

/// Make the mount at `target`, and every mount under it, read-only (Linux 5.12).
fn make_read_only(target: &Path) -> io::Result<()> {
    const READ_ONLY: u64 = 0x1;
    const NO_SETUID: u64 = 0x2;
    const NO_DEVICES: u64 = 0x4;
    let attributes = MountAttributes {
        set: READ_ONLY | NO_SETUID | NO_DEVICES,
        clear: 0,
        propagation: 0,
        user_namespace: 0,
    };
    let target = c_string(target.as_os_str())?;
    // SAFETY: the path and the structure, of the size given, outlive the call.
    let result = unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::AT_RECURSIVE,
            &raw const attributes,
            size_of::<MountAttributes>(),
        )
    };
    check(result as c_int)?;
    Ok(())
}

/// A descriptor that names `path` and opens nothing (`O_PATH`).
fn hold(path: &Path) -> io::Result<OwnedFd> {
    let path = c_string(path.as_os_str())?;
    // SAFETY: a NUL-terminated path; the descriptor is new and has no other owner.
    let descriptor = check(unsafe { libc::open(path.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) })?;
    // SAFETY: as above.
    Ok(unsafe { OwnedFd::from_raw_fd(descriptor) })
}

/// What is to be found in the new root: the links on the way to each listed path as they are
/// outside, and at their ends what is to be bound there.
#[derive(Debug, Default, Eq, PartialEq)]
struct Layout {
    links: BTreeMap<PathBuf, PathBuf>,
    binds: Vec<PathBuf>,
}

/// Follow `path`, a component at a time, and note every link on the way. A path that does not
/// exist is left out.
fn lay_out(path: &Path, layout: &mut Layout) -> io::Result<()> {
    let mut rest: Vec<_> = path
        .components()
        .rev()
        .map(|part| part.as_os_str().to_owned())
        .collect();
    let mut here = PathBuf::from("/");
    let mut links = 0;
    while let Some(part) = rest.pop() {
        if part == "/" {
            here = PathBuf::from("/");
            continue;
        }
        if part == "." {
            continue;
        }
        if part == ".." {
            here.pop();
            continue;
        }
        let next = here.join(&part);
        let Ok(found) = fs::symlink_metadata(&next) else {
            return Ok(());
        };
        if found.is_symlink() {
            links += 1;
            if links > 40 {
                return Err(io::Error::other(format!(
                    "{} has too many links",
                    path.display()
                )));
            }
            let target = fs::read_link(&next)?;
            rest.extend(
                target
                    .components()
                    .rev()
                    .map(|part| part.as_os_str().to_owned()),
            );
            layout.links.insert(next, target);
        } else {
            here = next;
        }
    }
    // A link that leads to `/` or to a directory of `/proc` must not widen the list.
    check_listed_path(&here)?;
    layout.binds.push(here);
    Ok(())
}

fn enter_namespace(list: &[PathBuf]) -> io::Result<()> {
    // What ties this process's life to the launcher's is cleared by some changes of credentials.
    let mut parent_death_signal: c_int = 0;
    // SAFETY: a valid place for the answer.
    check(unsafe { libc::prctl(libc::PR_GET_PDEATHSIG, &mut parent_death_signal) })?;

    unshare()?;

    let mut layout = Layout::default();
    for path in list {
        lay_out(path, &mut layout)?;
    }
    // A directory before what is in it.
    layout.binds.sort();
    layout.binds.dedup();
    // Taken hold of before the new root hides what is under `NEW_ROOT`, and after the namespace
    // was made, because a bind takes only a mount of this namespace.
    let held = layout
        .binds
        .iter()
        .map(|path| Ok((path, fs::metadata(path)?.is_dir(), hold(path)?)))
        .collect::<io::Result<Vec<_>>>()?;

    let root = new_root()?;
    let inside = |path: &Path| root.join(path.strip_prefix("/").unwrap_or(path));
    let mut bound_directories: Vec<&Path> = Vec::new();
    for (path, is_directory, descriptor) in &held {
        // A directory that is bound already holds it.
        if bound_directories
            .iter()
            .any(|directory| path.starts_with(directory))
        {
            continue;
        }
        let target = inside(path);
        if *is_directory {
            fs::create_dir_all(&target)?;
            bound_directories.push(path);
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::File::create(&target)?;
        }
        let source = format!("/proc/self/fd/{}", descriptor.as_raw_fd());
        mount(
            Some(OsStr::new(&source)),
            &target,
            None,
            libc::MS_BIND | libc::MS_REC,
        )
        .map_err(|error| context(error, &format!("{} could not be bound", path.display())))?;
    }
    for (link, to) in &layout.links {
        // A link inside a bound directory is there already.
        if bound_directories
            .iter()
            .any(|directory| link.starts_with(directory))
        {
            continue;
        }
        let at = inside(link);
        if let Some(parent) = at.parent() {
            fs::create_dir_all(parent)?;
        }
        std::os::unix::fs::symlink(to, at)?;
    }
    drop(held);
    make_read_only(&root)?;

    // `pivot_root(".", ".")` puts the old root over the new one, from where it is taken off.
    std::env::set_current_dir(&root)?;
    // SAFETY: two NUL-terminated paths.
    check(unsafe { libc::syscall(libc::SYS_pivot_root, c".".as_ptr(), c".".as_ptr()) } as c_int)?;
    // SAFETY: a NUL-terminated path.
    check(unsafe { libc::umount2(c".".as_ptr(), libc::MNT_DETACH) })?;
    std::env::set_current_dir("/")?;
    // A new user namespace gives every capability in it, and with them the root could be made
    // writable again.
    drop_capabilities()?;

    // SAFETY: `prctl` reads nothing from memory.
    unsafe {
        check(libc::prctl(
            libc::PR_SET_PDEATHSIG,
            parent_death_signal as libc::c_ulong,
        ))?;
    }
    Ok(())
}

/// Give up every capability of this process (`capset`, which the `libc` crate does not wrap).
fn drop_capabilities() -> io::Result<()> {
    // `_LINUX_CAPABILITY_VERSION_3` and this process.
    let header: [u32; 2] = [0x2008_0522, 0];
    // Effective, permitted and inheritable, twice for the 64 capabilities.
    let none = [0u32; 6];
    // SAFETY: the two structures of `linux/capability.h`, which outlive the call.
    check(unsafe { libc::syscall(libc::SYS_capset, header.as_ptr(), none.as_ptr()) } as c_int)?;
    Ok(())
}

const LANDLOCK_EXECUTE: u64 = 1 << 0;
const LANDLOCK_WRITE_FILE: u64 = 1 << 1;
const LANDLOCK_READ_FILE: u64 = 1 << 2;
const LANDLOCK_READ_DIRECTORY: u64 = 1 << 3;
const LANDLOCK_SCOPE_ABSTRACT_UNIX_SOCKET: u64 = 1 << 0;
const LANDLOCK_SCOPE_SIGNAL: u64 = 1 << 1;

/// Every right over files that a kernel of this version of Landlock knows. What is in no rule is
/// refused.
fn landlock_rights(version: c_long) -> u64 {
    let bits = match version {
        ..=1 => 13,
        // `REFER`, then `TRUNCATE`.
        2 => 14,
        3 | 4 => 15,
        // `IOCTL_DEV`.
        _ => 16,
    };
    (1 << bits) - 1
}

/// What a kernel of this version of Landlock can keep a process from reaching outside its own
/// lockdown. Version 6 is Linux 6.12; an older kernel holds none of it.
fn landlock_scopes(version: c_long) -> u64 {
    match version {
        ..=5 => 0,
        _ => LANDLOCK_SCOPE_ABSTRACT_UNIX_SOCKET | LANDLOCK_SCOPE_SIGNAL,
    }
}

/// An older kernel takes the longer structure too, as long as what it does not know is 0.
#[repr(C)]
struct LandlockRuleset {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct LandlockPathBeneath {
    allowed_access: u64,
    parent: c_int,
}

/// The version of Landlock that the kernel has, or an error where it has none to give.
fn landlock_version() -> io::Result<c_long> {
    // SAFETY: with the flag `LANDLOCK_CREATE_RULESET_VERSION` (1) the call takes no structure.
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<LandlockRuleset>(),
            0usize,
            1u32,
        )
    };
    check(version as c_int)?;
    Ok(version)
}

fn new_landlock_ruleset(handled_access_fs: u64, scoped: u64) -> io::Result<OwnedFd> {
    let ruleset = LandlockRuleset {
        handled_access_fs,
        handled_access_net: 0,
        scoped,
    };
    // SAFETY: the structure, of the size given, outlives the call.
    let descriptor = check(unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const ruleset,
            size_of::<LandlockRuleset>(),
            0u32,
        )
    } as c_int)?;
    // SAFETY: the descriptor is new and has no other owner.
    Ok(unsafe { OwnedFd::from_raw_fd(descriptor) })
}

fn restrict_to(ruleset: &OwnedFd) -> io::Result<()> {
    // SAFETY: a descriptor of a rule set, and no flags.
    check(
        unsafe { libc::syscall(libc::SYS_landlock_restrict_self, ruleset.as_raw_fd(), 0u32) }
            as c_int,
    )?;
    Ok(())
}

/// Only the scopes, with no rule over files: for a process whose paths a mount namespace holds.
/// Where the kernel has no Landlock, or one that is too old, nothing is done.
fn scope_with_landlock() -> io::Result<Scopes> {
    let version = landlock_version().ok();
    let scoped = version.map_or(0, landlock_scopes);
    if scoped != 0 {
        restrict_to(&new_landlock_ruleset(0, scoped)?)?;
    }
    Ok(Scopes::of(version))
}

fn restrict_with_landlock(version: c_long, list: &[PathBuf]) -> io::Result<Scopes> {
    let handled = landlock_rights(version);
    let descriptor = new_landlock_ruleset(handled, landlock_scopes(version))?;

    for path in list {
        let mut layout = Layout::default();
        lay_out(path, &mut layout)?;
        let Some(end) = layout.binds.first() else {
            continue;
        };
        let held = hold(end)?;
        let rights = if fs::metadata(end)?.is_dir() {
            LANDLOCK_READ_FILE | LANDLOCK_READ_DIRECTORY
        } else {
            LANDLOCK_READ_FILE
        };
        debug_assert_eq!(rights & (LANDLOCK_EXECUTE | LANDLOCK_WRITE_FILE), 0);
        let rule = LandlockPathBeneath {
            allowed_access: rights,
            parent: held.as_raw_fd(),
        };
        // SAFETY: the structure outlives the call; 1 is `LANDLOCK_RULE_PATH_BENEATH`.
        check(unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                descriptor.as_raw_fd(),
                1u32,
                &raw const rule,
                0u32,
            )
        } as c_int)?;
    }
    restrict_to(&descriptor)?;
    Ok(Scopes::of(Some(version)))
}

fn build_filters() -> io::Result<Vec<BpfProgram>> {
    let mut programs = linux::keep_the_handler_and_hide_clone3()?;
    programs.push(allow_list::threads_only()?);
    programs.push(allow_list::filter(allow_list::media_rules()?)?);
    Ok(programs)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use super::{
        Layout, MediaLockdown, Scopes, check_listed_path, landlock_rights, landlock_scopes, lay_out,
    };
    use crate::{ChildKind, Lockdown};

    #[test]
    fn it_is_the_lockdown_of_no_other_kind_of_child() {
        let mut command = std::process::Command::new("unused");
        for kind in [ChildKind::Content, ChildKind::Worker] {
            assert!(MediaLockdown::new().prepare(kind, &mut command).is_err());
            assert!(MediaLockdown::new().enter(kind).is_err());
        }
        assert!(
            MediaLockdown::new()
                .prepare(ChildKind::Media, &mut command)
                .is_ok()
        );
    }

    #[test]
    fn the_root_and_directories_of_proc_cannot_be_listed() {
        for path in ["/", "/proc", "/proc/self", "relative", "/usr/../etc", ""] {
            assert!(check_listed_path(Path::new(path)).is_err(), "{path:?}");
        }
        for path in ["/usr", "/proc/self/stat", "/nothing/is/here"] {
            assert!(check_listed_path(Path::new(path)).is_ok(), "{path:?}");
        }
    }

    #[test]
    fn the_links_on_the_way_to_a_listed_path_are_laid_out() {
        let directory = tempfile::tempdir().unwrap();
        let base = directory.path().canonicalize().unwrap();
        std::fs::create_dir(base.join("real")).unwrap();
        std::fs::write(base.join("real/file.1"), "x").unwrap();
        symlink("file.1", base.join("real/file")).unwrap();
        symlink(base.join("real"), base.join("way")).unwrap();

        let mut layout = Layout::default();
        lay_out(&base.join("way/file"), &mut layout).unwrap();
        assert_eq!(layout.binds, [base.join("real/file.1")]);
        assert_eq!(layout.links.len(), 2);
        assert_eq!(layout.links[&base.join("way")], base.join("real"));
        assert_eq!(layout.links[&base.join("real/file")], Path::new("file.1"));

        // What is not there is left out, and a link to the root is refused.
        let mut layout = Layout::default();
        lay_out(&base.join("missing"), &mut layout).unwrap();
        assert!(layout.binds.is_empty());
        symlink("/", base.join("all")).unwrap();
        assert!(lay_out(&base.join("all"), &mut Layout::default()).is_err());
    }

    #[test]
    fn signals_and_abstract_sockets_are_held_from_version_6_of_landlock() {
        for version in 1..=5 {
            assert_eq!(landlock_scopes(version), 0, "{version}");
        }
        assert_eq!(landlock_scopes(6), 3);
        assert_eq!(landlock_scopes(9), 3);
    }

    #[test]
    fn the_start_line_says_whether_signals_and_abstract_sockets_are_held() {
        assert_eq!(
            Scopes::of(Some(6)).words(),
            "signals and abstract sockets are held by Landlock"
        );
        assert_eq!(
            Scopes::of(Some(5)).words(),
            "signals and abstract sockets are NOT held by Landlock (the kernel's is older than \
             version 6, Linux 6.12)"
        );
        assert_eq!(
            Scopes::of(None).words(),
            "signals and abstract sockets are NOT held by Landlock (there is no Landlock)"
        );
    }

    #[test]
    fn each_version_of_landlock_is_asked_for_the_rights_that_it_knows() {
        assert_eq!(landlock_rights(1), 0x1fff);
        assert_eq!(landlock_rights(2), 0x3fff);
        assert_eq!(landlock_rights(3), 0x7fff);
        assert_eq!(landlock_rights(4), 0x7fff);
        assert_eq!(landlock_rights(5), 0xffff);
        assert_eq!(landlock_rights(9), 0xffff);
    }
}
