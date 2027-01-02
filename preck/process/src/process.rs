// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::io;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::process::{Child, Command, ExitStatus};

use log::warn;

use crate::kind::ChildKind;
#[cfg(windows)]
use crate::lockdown::Inherited;
use crate::output::{DRAIN, Output};

/// A child that has started. Every kind of child is looked at, ended and collected the same way.
/// Dropping it neither ends nor collects the child.
#[derive(Debug)]
pub struct ChildProcess {
    child: Started,
    kind: ChildKind,
    /// The readers of the child's pipes, if the launcher made any.
    output: Option<Output>,
    /// The most threads that the child's lockdown lets it have ([`Lockdown::thread_limit`]).
    ///
    /// [`Lockdown::thread_limit`]: crate::Lockdown::thread_limit
    thread_limit: Option<u64>,
}

/// How the child came to be.
#[derive(Debug)]
enum Started {
    /// By Rust's `Command::spawn`.
    ByRust(Child),
    /// By `windows_create`, which makes the process itself: for the Windows lockdown, and since
    /// issue #1066 also with no lockdown
    /// (`docs/design/process-lockdown-windows.md`).
    #[cfg(windows)]
    ByTheLockdown(crate::windows_create::MadeProcess),
}

impl ChildProcess {
    /// Start `command` as Rust's `Command::spawn` does. Outside Windows this is what
    /// [`Lockdown::start`](crate::Lockdown::start) does unless a lockdown starts the child itself.
    ///
    /// On Windows it does not: a child that is started here inherits every handle of this process
    /// that may be inherited, so a content process is not to be started with it (issue #1066).
    pub fn spawn(kind: ChildKind, command: &mut Command) -> io::Result<ChildProcess> {
        Ok(ChildProcess {
            child: Started::ByRust(command.spawn()?),
            kind,
            output: None,
            thread_limit: None,
        })
    }

    #[cfg(windows)]
    pub(crate) fn made(kind: ChildKind, process: crate::windows_create::MadeProcess) -> Self {
        ChildProcess {
            child: Started::ByTheLockdown(process),
            kind,
            output: None,
            thread_limit: None,
        }
    }

    /// The first thread of a child that the Windows lockdown made and has not let run yet.
    #[cfg(windows)]
    pub(crate) fn first_thread(&self) -> Option<std::os::windows::io::RawHandle> {
        match &self.child {
            Started::ByRust(_) => None,
            Started::ByTheLockdown(process) => Some(process.first_thread()),
        }
    }

    /// Make a child with no lockdown, suspended, with the written list of handles that it
    /// inherits: those in `inherited` and no other of this process (issue #1066). Rust's
    /// `Command` cannot pass such a list.
    #[cfg(windows)]
    pub(crate) fn listed_suspended(
        kind: ChildKind,
        command: &Command,
        inherited: &Inherited,
    ) -> io::Result<ChildProcess> {
        use crate::windows_create::{Creation, create};

        let creation =
            Creation::unconfined(inherited.handles(), inherited.output(), inherited.input());
        Ok(ChildProcess::made(kind, create(command, &creation)?))
    }

    /// Let the first thread of a child that was made suspended run. It must have been
    /// suspended once, which says that nothing has let it run before.
    #[cfg(windows)]
    pub(crate) fn resume(&self) -> io::Result<()> {
        let Some(first_thread) = self.first_thread() else {
            return Err(io::Error::other("the child was not made suspended"));
        };
        // SAFETY: the handle is the first thread's, which this value owns.
        #[allow(unsafe_code)]
        let before = unsafe { windows_sys::Win32::System::Threading::ResumeThread(first_thread) };
        match before {
            1 => Ok(()),
            u32::MAX => Err(io::Error::last_os_error()),
            _ => Err(io::Error::other(format!(
                "the first thread of process {} was suspended {before} times and not once",
                self.pid()
            ))),
        }
    }

    pub(crate) fn set_output(&mut self, output: Output) {
        self.output = Some(output);
    }

    /// For a child that has ended: wait, not for long, until what it wrote has been passed on.
    fn pass_on_the_rest(&self) {
        if let Some(output) = &self.output {
            output.wait(DRAIN);
        }
    }

    pub fn pid(&self) -> u32 {
        match &self.child {
            Started::ByRust(child) => child.id(),
            #[cfg(windows)]
            Started::ByTheLockdown(process) => process.pid(),
        }
    }

    pub fn kind(&self) -> ChildKind {
        self.kind
    }

    /// How the child ended, if it is known to have ended. This does not wait.
    pub fn exit_status(&mut self) -> Option<ExitStatus> {
        match &mut self.child {
            Started::ByRust(child) => child.try_wait().ok().flatten(),
            #[cfg(windows)]
            Started::ByTheLockdown(process) => process.try_wait().ok().flatten(),
        }
    }

    /// Whether the child has ended, **without collecting it**: its number stays its own until
    /// [`wait`](Self::wait) or [`kill`](Self::kill), and on Windows until this is dropped.
    pub fn has_ended(&mut self) -> bool {
        #[cfg(target_os = "linux")]
        {
            // SAFETY: a `siginfo_t` of zeros is a valid value.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: `waitid` writes only into `info`, which lives through the call.
            let returned = unsafe {
                libc::waitid(
                    libc::P_PID,
                    self.pid(),
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            // An error: there is no child of this number to wait for. Otherwise the number in
            // `info` stays zero while the child runs.
            // SAFETY: `waitid` filled `info` in, or it is still all zeros.
            returned != 0 || unsafe { info.si_pid() } != 0
        }
        // On Windows the handle keeps the number, whether or not the end has been read.
        #[cfg(not(target_os = "linux"))]
        {
            self.exit_status().is_some()
        }
    }

    /// Something to wait on until the child ends, which needs nothing from the child and does
    /// not collect it. Take it before the child is collected, while its number is its own. Linux
    /// (a pidfd) and Windows (a handle of its own) have it; elsewhere this is an error.
    pub fn end_watch(&self) -> io::Result<EndWatch> {
        #[cfg(target_os = "linux")]
        {
            // SAFETY: `pidfd_open` takes a number and flags and touches no memory of ours.
            let descriptor = unsafe { libc::syscall(libc::SYS_pidfd_open, self.pid(), 0) };
            if descriptor < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: the call returned a new descriptor, which nothing else owns.
            let pidfd = unsafe { OwnedFd::from_raw_fd(descriptor as RawFd) };
            Ok(EndWatch { pidfd })
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsHandle;

            Ok(EndWatch {
                process: self.as_handle().try_clone_to_owned()?,
            })
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            Err(io::ErrorKind::Unsupported.into())
        }
    }

    pub(crate) fn set_thread_limit(&mut self, limit: Option<u64>) {
        self.thread_limit = limit;
    }

    /// The most threads that the child's lockdown lets it have, if it says one.
    pub fn thread_limit(&self) -> Option<u64> {
        self.thread_limit
    }

    /// The number of the child's threads, as the system counts them. Nothing where it cannot be
    /// read and on a system other than Linux and Windows. To be asked only of a child that has
    /// not been collected, while its number is its own.
    pub fn threads(&self) -> Option<u64> {
        threads_of(self.pid())
    }

    /// The number of the child's threads and its limit, if it has more than that: what the
    /// system does not hold for one process, the first process looks at itself (issues #1236
    /// and #2124). Nothing where there is no limit or the number cannot be read
    /// ([`threads`](Self::threads)).
    pub fn threads_over_limit(&self) -> Option<(u64, u64)> {
        let limit = self.thread_limit?;
        let threads = self.threads()?;
        (threads > limit).then_some((threads, limit))
    }

    /// End a child that was started and did not come up, and collect it.
    pub fn kill(&mut self) {
        // An error here means that the child has ended already.
        match &mut self.child {
            Started::ByRust(child) => {
                let _ = child.kill();
                let _ = child.wait();
            },
            #[cfg(windows)]
            Started::ByTheLockdown(process) => {
                let _ = process.kill();
                let _ = process.wait();
            },
        }
        self.pass_on_the_rest();
    }

    /// Wait for the child to end, and collect it. Returns how it ended, if that could be read.
    pub fn wait(&mut self) -> Option<ExitStatus> {
        let waited = match &mut self.child {
            Started::ByRust(child) => child.wait(),
            #[cfg(windows)]
            Started::ByTheLockdown(process) => process.wait(),
        };
        self.pass_on_the_rest();
        match waited {
            Ok(status) => Some(status),
            Err(error) => {
                warn!("Could not wait for process {}: {error}", self.pid());
                None
            },
        }
    }
}

#[cfg(target_os = "linux")]
fn threads_of(pid: u32) -> Option<u64> {
    // As bytes: the `Name:` line holds what the process calls itself, which need not be UTF-8.
    let status = std::fs::read(format!("/proc/{pid}/status")).ok()?;
    let threads = status
        .split(|&byte| byte == b'\n')
        .find_map(|line| line.strip_prefix(b"Threads:"))?;
    std::str::from_utf8(threads).ok()?.trim().parse().ok()
}

#[cfg(windows)]
fn threads_of(pid: u32) -> Option<u64> {
    listed(pid).flatten()
}

/// Whether no process of this number runs. Where Windows does not say, one does. It is asked
/// without opening a process, which nothing that a content process is built from does.
#[cfg(windows)]
pub(crate) fn is_not_running(pid: u32) -> bool {
    matches!(listed(pid), Some(None))
}

/// From a snapshot of the system's processes, which holds the number of threads of each: the
/// number of those of `pid`, or `Some(None)` if it is not in the snapshot. `None` if there is
/// no snapshot, or if it could not be read to its end: a walk that fails gives 0 as the end of
/// the list does, and only the last error tells them apart.
#[cfg(windows)]
fn listed(pid: u32) -> Option<Option<u64>> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    // SAFETY: a plain call that takes numbers only.
    #[allow(unsafe_code)]
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: the call returned a new handle, which nothing else owns.
    #[allow(unsafe_code)]
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    // SAFETY: the structure is numbers and an array of numbers, and all zero is a valid value.
    #[allow(unsafe_code)]
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: the handle is a snapshot's, and `entry` is writable and says its size.
    #[allow(unsafe_code)]
    let mut there = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while there != 0 {
        if entry.th32ProcessID == pid {
            return Some(Some(entry.cntThreads.into()));
        }
        // SAFETY: as above.
        #[allow(unsafe_code)]
        let next = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
        there = next;
    }
    // Asked before the snapshot's handle is closed, which may set another error.
    // SAFETY: a plain call that takes nothing.
    #[allow(unsafe_code)]
    let ended_with = unsafe { GetLastError() };
    (ended_with == ERROR_NO_MORE_FILES).then_some(None)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn threads_of(_: u32) -> Option<u64> {
    None
}

/// The end of one child, to wait for on any thread ([`ChildProcess::end_watch`]).
#[derive(Debug)]
pub struct EndWatch {
    #[cfg(target_os = "linux")]
    pidfd: OwnedFd,
    #[cfg(windows)]
    process: std::os::windows::io::OwnedHandle,
    /// There is none to make on this system.
    #[cfg(not(any(target_os = "linux", windows)))]
    never: std::convert::Infallible,
}

impl EndWatch {
    /// Wait until the child has ended. It also returns if the wait itself fails, so that the
    /// caller ends a child that it can no longer watch.
    pub fn wait(self) {
        #[cfg(target_os = "linux")]
        {
            let mut waited = libc::pollfd {
                fd: self.pidfd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `poll` writes only into the one entry, which lives through the call.
            while unsafe { libc::poll(&mut waited, 1, -1) } < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    warn!("Could not wait for a child to end: {error}");
                    return;
                }
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;

            use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
            use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};

            // SAFETY: the handle is `self`'s own and lives through the call.
            #[allow(unsafe_code)]
            let waited = unsafe { WaitForSingleObject(self.process.as_raw_handle(), INFINITE) };
            if waited != WAIT_OBJECT_0 {
                warn!(
                    "Could not wait for a child to end: {}",
                    io::Error::last_os_error()
                );
            }
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        match self.never {}
    }
}

#[cfg(windows)]
mod handles {
    use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, RawHandle};

    use super::{ChildProcess, Started};

    impl AsRawHandle for ChildProcess {
        /// The handle of the process, with every right over it: the one that starting the child
        /// returned.
        fn as_raw_handle(&self) -> RawHandle {
            match &self.child {
                Started::ByRust(child) => child.as_raw_handle(),
                Started::ByTheLockdown(process) => process.as_raw_handle(),
            }
        }
    }

    impl AsHandle for ChildProcess {
        fn as_handle(&self) -> BorrowedHandle<'_> {
            match &self.child {
                Started::ByRust(child) => child.as_handle(),
                Started::ByTheLockdown(process) => process.as_handle(),
            }
        }
    }
}
