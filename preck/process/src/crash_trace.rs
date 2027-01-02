// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A pipe of its own for the crash trace of a child (issue #2797).
//!
//! A child's error output carries panic messages and, when it is on, the log, and both can hold
//! text of a page. So what a child's crash handler says for the first process does not go there:
//! a child that is started while a watch is set ([`watch_child_traces`]) is given one more pipe,
//! which nothing but that handler writes to. A child that a page has taken over can write
//! anything to it, so what comes out is still not to be trusted.
//!
//! On Linux and Windows. Elsewhere no trace is kept and no pipe is made.

use std::fs::File;
use std::io::{self, PipeReader, Read};
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(target_os = "linux")]
use std::thread;
#[cfg(target_os = "linux")]
use std::time::Duration;

use crate::kind::ChildKind;

/// The variable that tells a child the number of its end of the pipe.
pub(crate) const VARIABLE: &str = "PRECK_CRASH_TRACE";

/// In a child: the number of the pipe that [`take_trace_pipe`] took, and zero before.
static TAKEN: AtomicUsize = AtomicUsize::new(0);

/// The longest line that is handed to a watch. A longer one is left out whole: no part of it
/// is taken for a line.
const LONGEST_LINE: usize = 512;

/// How long a child that says that it is ending has to do so, before it is ended.
#[cfg(target_os = "linux")]
const END_LIMIT: Duration = Duration::from_millis(1500);

/// Sees each line that a child writes to the pipe for its crash trace, and `None` once the pipe
/// has ended. It answers `true` for a child that says that it is ending: on Linux, one that has
/// not done so 1.5 s later is ended (issue #2797). What a child writes is not to be trusted.
pub type TraceWatch = Box<dyn FnMut(Option<&[u8]>) -> bool + Send>;

static WATCH: OnceLock<fn(ChildKind) -> TraceWatch> = OnceLock::new();

/// Have `watch` make a [`TraceWatch`] for every child that is started from here on. Only the
/// first call counts.
pub fn watch_child_traces(watch: fn(ChildKind) -> TraceWatch) {
    let _ = WATCH.set(watch);
}

/// Whether [`watch_child_traces`] has been called: for the tests of who calls it.
#[doc(hidden)]
pub fn child_traces_watched() -> bool {
    WATCH.get().is_some()
}

/// A [`TraceWatch`] with the means to end the child that it watches.
pub(crate) struct Watched {
    watch: TraceWatch,
    /// Opened while the child's number is its own, and so never that of another process.
    #[cfg(target_os = "linux")]
    child: Option<OwnedFd>,
    ending: bool,
}

impl Watched {
    pub(crate) fn new(kind: ChildKind, pid: u32) -> Option<Watched> {
        let watch = WATCH.get()?(kind);
        #[cfg(not(target_os = "linux"))]
        let _ = pid;
        Some(Watched {
            watch,
            #[cfg(target_os = "linux")]
            child: pidfd(pid),
            ending: false,
        })
    }

    /// Hand each line of `pipe` to the watch, until the pipe ends.
    pub(crate) fn read(mut self, mut pipe: impl Read) {
        let mut buffer = [0; 4096];
        let mut line = Vec::new();
        let mut too_long = false;
        loop {
            let read = match pipe.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            for &byte in &buffer[..read] {
                if byte == b'\n' {
                    if !too_long {
                        self.see(Some(&line));
                    }
                    line.clear();
                    too_long = false;
                } else if line.len() < LONGEST_LINE {
                    line.push(byte);
                } else {
                    too_long = true;
                }
            }
        }
        self.see(None);
    }

    fn see(&mut self, line: Option<&[u8]>) {
        if !(self.watch)(line) || self.ending {
            return;
        }
        self.ending = true;
        #[cfg(target_os = "linux")]
        if let Some(child) = self.child.take() {
            // Without the thread the child ends by itself, as it does without this.
            let _ = thread::Builder::new()
                .name("ChildEndLimit".to_owned())
                .spawn(move || end_after(child, END_LIMIT));
        }
    }
}

#[cfg(target_os = "linux")]
fn pidfd(pid: u32) -> Option<OwnedFd> {
    // SAFETY: `pidfd_open` takes a number and flags and touches no memory of ours.
    let descriptor = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    // SAFETY: the call returned a new descriptor, which nothing else owns.
    (descriptor >= 0).then(|| unsafe { OwnedFd::from_raw_fd(descriptor as RawFd) })
}

/// End the process of `child` after `limit`, if it is still there.
#[cfg(target_os = "linux")]
fn end_after(child: OwnedFd, limit: Duration) {
    thread::sleep(limit);
    // SAFETY: the call takes numbers and a null pointer. It fails for a process that has ended.
    unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            child.as_raw_fd(),
            libc::SIGKILL,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
}

/// The first process's side of the pipe for one child, from before the child is started.
#[doc(hidden)]
pub struct TracePipe {
    reader: PipeReader,
    /// The child's end, which the making of a process on Windows is told about. It is closed
    /// when this is taken apart, after the child has been made.
    #[cfg(windows)]
    for_child: std::os::windows::io::OwnedHandle,
}

impl TracePipe {
    /// A pipe whose writing end the child that `command` starts gets. To be called after
    /// whatever else says which descriptors the child keeps. On Linux `command` holds the
    /// child's end, so it is to be dropped once the child is there.
    #[cfg(target_os = "linux")]
    pub fn new(command: &mut Command) -> io::Result<TracePipe> {
        use std::os::unix::process::CommandExt;

        let (reader, writer) = io::pipe()?;
        // Not one of the numbers of the standard streams, which the child's start writes over.
        // SAFETY: the call takes numbers.
        #[allow(unsafe_code)]
        let copy = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
        if copy < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call returned a new descriptor, which nothing else owns.
        #[allow(unsafe_code)]
        let writer = unsafe { OwnedFd::from_raw_fd(copy) };
        command.env(VARIABLE, copy.to_string());
        // SAFETY: the closure runs between `fork` and `exec` and makes one system call.
        #[allow(unsafe_code)]
        unsafe {
            command.pre_exec(
                move || match libc::fcntl(writer.as_raw_fd(), libc::F_SETFD, 0) {
                    0 => Ok(()),
                    _ => Err(io::Error::last_os_error()),
                },
            );
        }
        Ok(TracePipe { reader })
    }

    /// As above. The handle is inheritable for as long as this value lives.
    #[cfg(windows)]
    pub fn new(command: &mut Command) -> io::Result<TracePipe> {
        use std::os::windows::io::{AsRawHandle, OwnedHandle};

        let (reader, writer) = io::pipe()?;
        let writer = OwnedHandle::from(writer);
        let for_child = crate::windows_create::inheritable_copy(writer.as_raw_handle())?;
        command.env(VARIABLE, (for_child.as_raw_handle() as usize).to_string());
        Ok(TracePipe { reader, for_child })
    }

    /// No pipe is made on this system.
    #[cfg(not(any(target_os = "linux", windows)))]
    pub fn new(_command: &mut Command) -> io::Result<TracePipe> {
        Err(io::ErrorKind::Unsupported.into())
    }

    #[cfg(windows)]
    pub(crate) fn for_child(&self) -> std::os::windows::io::RawHandle {
        use std::os::windows::io::AsRawHandle;

        self.for_child.as_raw_handle()
    }

    /// The end to read from. The child's end that this holds is closed.
    pub fn into_reader(self) -> PipeReader {
        self.reader
    }
}

/// A pipe for the next child, if anyone watches.
pub(crate) fn pipe_if_watched(command: &mut Command) -> io::Result<Option<TracePipe>> {
    if cfg!(any(target_os = "linux", windows)) && WATCH.get().is_some() {
        TracePipe::new(command).map(Some)
    } else {
        Ok(None)
    }
}

/// In a child: the pipe for its crash trace, if it was given one. Only the first call gets it:
/// the variable that names it is taken out of the environment, and no program that the child
/// starts is given the pipe (issue #2946).
///
/// # Safety
///
/// This changes the environment: to be called while no other thread reads or writes it, at the
/// start of the child and before it locks itself down.
#[allow(unsafe_code)]
pub unsafe fn take_trace_pipe() -> Option<File> {
    let said = std::env::var_os(VARIABLE)?;
    // SAFETY: the caller's promise.
    unsafe { std::env::remove_var(VARIABLE) };
    let number: usize = said.to_str()?.parse().ok()?;
    let pipe = pipe_of(number)?;
    // A pipe that cannot be kept to this process is closed: no trace rather than a pipe that
    // others can write to.
    if !keep_to_this_process(&pipe) {
        return None;
    }
    TAKEN.store(number, Ordering::SeqCst);
    Some(pipe)
}

/// The number of the pipe for the crash trace, taken or still to be taken: for a lockdown that
/// drops every descriptor that it does not know.
#[cfg(target_os = "linux")]
pub(crate) fn number() -> Option<RawFd> {
    match TAKEN.load(Ordering::SeqCst) {
        0 => std::env::var(VARIABLE).ok()?.parse().ok(),
        taken => RawFd::try_from(taken).ok(),
    }
}

/// Have no program that this process starts be given `pipe`.
#[cfg(target_os = "linux")]
fn keep_to_this_process(pipe: &File) -> bool {
    // SAFETY: the call takes numbers.
    #[allow(unsafe_code)]
    let set = unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    set == 0
}

#[cfg(windows)]
fn keep_to_this_process(pipe: &File) -> bool {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};

    // SAFETY: a handle that `pipe` holds.
    #[allow(unsafe_code)]
    let set = unsafe { SetHandleInformation(pipe.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) };
    set != 0
}

#[cfg(not(any(target_os = "linux", windows)))]
fn keep_to_this_process(_pipe: &File) -> bool {
    false
}

/// The descriptor `number`, if it is a pipe and none of the standard streams.
#[cfg(target_os = "linux")]
fn pipe_of(number: usize) -> Option<File> {
    let descriptor = RawFd::try_from(number).ok().filter(|&number| number > 2)?;
    // SAFETY: `status` is a valid place for the answer.
    #[allow(unsafe_code)]
    let pipe = unsafe {
        let mut status: libc::stat = std::mem::zeroed();
        libc::fstat(descriptor, &mut status) == 0 && status.st_mode & libc::S_IFMT == libc::S_IFIFO
    };
    // SAFETY: the number that the process that started this one gave for this, and that
    // nothing else in this process owns.
    #[allow(unsafe_code)]
    pipe.then(|| unsafe { File::from_raw_fd(descriptor) })
}

#[cfg(windows)]
fn pipe_of(number: usize) -> Option<File> {
    use std::os::windows::io::{FromRawHandle, RawHandle};

    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};

    let handle: RawHandle = std::ptr::without_provenance_mut(number);
    // SAFETY: the call only asks about a number, which need not be a handle.
    #[allow(unsafe_code)]
    let pipe = number != 0 && unsafe { GetFileType(handle) } == FILE_TYPE_PIPE;
    // SAFETY: the handle that the process that started this one gave for this, and that
    // nothing else in this process owns.
    #[allow(unsafe_code)]
    pipe.then(|| unsafe { File::from_raw_handle(handle) })
}

#[cfg(not(any(target_os = "linux", windows)))]
fn pipe_of(_number: usize) -> Option<File> {
    None
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    #[cfg(target_os = "linux")]
    use std::time::Instant;

    use super::*;

    #[test]
    fn the_watch_sees_every_whole_line_and_then_the_end() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let watched = Watched {
            watch: Box::new(move |line| {
                record.lock().unwrap().push(line.map(<[u8]>::to_vec));
                false
            }),
            #[cfg(target_os = "linux")]
            child: None,
            ending: false,
        };
        // No part of a line that is too long is taken for a line.
        let input = [b"one\n", &[b'x'; 5000][..], b"two\nthree\nhalf"].concat();
        watched.read(&input[..]);
        assert_eq!(
            *seen.lock().unwrap(),
            [Some(b"one".to_vec()), Some(b"three".to_vec()), None]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_child_that_says_it_is_ending_and_does_not_is_ended() {
        use std::os::unix::process::ExitStatusExt;

        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .expect("a child");
        let mut watched = Watched {
            watch: Box::new(|_| true),
            child: pidfd(child.id()),
            ending: false,
        };
        let started = Instant::now();
        watched.see(Some(b"ending"));
        let status = child.wait().expect("its end");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
        let took = started.elapsed();
        assert!(
            took >= END_LIMIT && took < Duration::from_secs(30),
            "{took:?}"
        );
    }
}
