// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One first-run screen for a profile (issue #1799, rule FR12 of `docs/design/first-run.md`).
//!
//! The lock of the profile folder cannot say this: nothing is written before the screen is
//! finished, not even the folder (rule FR2). So the screen holds a name that the system keeps in
//! memory and gives up when the program ends, however it ends: on Linux a socket in the abstract
//! namespace, on Windows a named pipe of the person's session. A second start calls that name,
//! and the screen that holds it comes to the front. The address of that start goes with the
//! call, through the socket or the pipe, in memory too.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

/// The name of the screen for this folder, which need not exist. It names the folder by a hash,
/// since a name has a length that a path may pass.
fn name(folder: &Path) -> String {
    let full = std::path::absolute(folder).unwrap_or_else(|_| folder.to_owned());
    let mut hasher = DefaultHasher::new();
    // Windows does not tell capitals apart in a path.
    if cfg!(windows) {
        full.to_string_lossy().to_lowercase().hash(&mut hasher);
    } else {
        full.hash(&mut hasher);
    }
    format!("web-browser-first-run-{:016x}", hasher.finish())
}

/// Takes the screen of this folder for this program; it is held as long as the value. `None`:
/// another program holds it, has been asked to come to the front and given `address` (which may
/// be empty), and this one is to end.
///
/// Where the system gives no name, the screen is shown all the same.
pub fn claim(folder: &Path, address: &str) -> Option<Claim> {
    system::claim(&name(folder), address).map(Claim)
}

/// The screen of a folder, held by this program.
#[derive(Debug)]
pub struct Claim(system::Claim);

impl Claim {
    /// Waits until another start asks for the screen, and gives the address that it brought,
    /// which may be empty. The calls come in the order in which they were made. `None`: no
    /// start can ask any more.
    ///
    /// The holder must go on calling this: on Windows no later start is heard between two
    /// calls, and one that waits too long shows a screen of its own.
    pub fn wait_for_call(&self) -> Option<String> {
        self.0.wait_for_call()
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::io::{self, Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
    use std::time::Duration;

    use crate::data_folder::MOST_OF_A_REQUEST;

    #[derive(Debug)]
    pub struct Claim(Option<UnixListener>);

    pub fn claim(name: &str, address_given: &str) -> Option<Claim> {
        // Any account of the computer can take or call an abstract name: the account is part of
        // the name, and the other end is asked whose it is.
        // SAFETY: the call takes nothing and cannot fail.
        let account = unsafe { libc::geteuid() };
        let Ok(address) = SocketAddr::from_abstract_name(format!("{name}-{account}")) else {
            return Some(Claim(None));
        };
        match UnixListener::bind_addr(&address) {
            Ok(listener) => Some(Claim(Some(listener))),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                // To connect is to call, and what is written is the address.
                match UnixStream::connect_addr(&address) {
                    Ok(mut stream) if is_ours(&stream) => {
                        // A screen that ends just now takes nothing any more.
                        let _ = stream.write_all(address_given.as_bytes());
                        None
                    },
                    _ => Some(Claim(None)),
                }
            },
            Err(_) => Some(Claim(None)),
        }
    }

    /// Whether the program at the other end runs for the same account.
    fn is_ours(stream: &UnixStream) -> bool {
        let mut other = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut length = size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: the socket is open, and `other` and `length` are as the option takes them.
        let asked = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&raw mut other).cast(),
                &mut length,
            )
        };
        // SAFETY: the call takes nothing and cannot fail.
        asked == 0 && other.uid == unsafe { libc::geteuid() }
    }

    impl Claim {
        pub fn wait_for_call(&self) -> Option<String> {
            let listener = self.0.as_ref()?;
            loop {
                match listener.accept() {
                    Ok((stream, _)) if is_ours(&stream) => {
                        // The other end closes when it has written; one that does not is not
                        // waited for long.
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut text = String::new();
                        let read = stream.take(MOST_OF_A_REQUEST).read_to_string(&mut text);
                        return Some(read.map_or_else(|_| String::new(), |_| text));
                    },
                    Ok(_) => {},
                    Err(_) => return None,
                }
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{
        ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE,
    };
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, SECURITY_IDENTIFICATION,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerSessionId,
        PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe,
    };
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::core::HSTRING;

    use crate::data_folder::MOST_OF_A_REQUEST;

    /// How long a second start waits for the screen to take the address of one before it.
    const BUSY_WAIT: Duration = Duration::from_secs(10);
    /// How long the screen waits for a start that has called to write its address and close.
    const CALL_WAIT: Duration = Duration::from_secs(2);

    #[derive(Debug)]
    pub struct Claim(Option<OwnedHandle>);

    /// The session of this program and the pipe of `name` in it.
    fn pipe_of(name: &str) -> Option<(u32, String)> {
        let mut session = 0;
        // SAFETY: the number is this process's, and `session` is where the answer goes.
        unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }.ok()?;
        // The names of pipes are the computer's: the session is part of this one.
        Some((session, format!(r"\\.\pipe\{name}-{session}")))
    }

    pub fn claim(name: &str, address: &str) -> Option<Claim> {
        let Some((session, path)) = pipe_of(name) else {
            return Some(Claim(None));
        };
        // SAFETY: the name lives for the whole call. With no security given, only this account,
        // the system and an administrator can write to the pipe.
        let pipe = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(&path),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                MOST_OF_A_REQUEST as u32,
                0,
                None,
            )
        };
        if !pipe.is_invalid() {
            // SAFETY: the handle is new, and this is its one owner.
            let pipe = unsafe { OwnedHandle::from_raw_handle(pipe.0) };
            return Some(Claim(Some(pipe)));
        }
        // The name is taken: to connect is to call, and what is written is the address.
        let end = Instant::now() + BUSY_WAIT;
        loop {
            // The pipe's owner is asked about only once the pipe is open: until then, and
            // after, it may learn who this program runs for and not act as that account.
            match File::options()
                .write(true)
                .security_qos_flags(SECURITY_IDENTIFICATION.0)
                .open(&path)
            {
                Ok(mut other) => {
                    let mut theirs = 0;
                    // SAFETY: the handle is open, and `theirs` is where the answer goes.
                    let asked = unsafe {
                        GetNamedPipeServerSessionId(HANDLE(other.as_raw_handle()), &mut theirs)
                    };
                    if asked.is_err() || theirs != session {
                        return Some(Claim(None));
                    }
                    crate::first_run_window::allow_the_next_window_to_the_front();
                    // A screen that ends just now takes nothing any more.
                    let _ = other.write_all(address.as_bytes());
                    return None;
                },
                // Another start is being heard.
                Err(error)
                    if error.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) &&
                        Instant::now() < end =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                },
                Err(_) => return Some(Claim(None)),
            }
        }
    }

    impl Claim {
        pub fn wait_for_call(&self) -> Option<String> {
            let pipe = self.0.as_ref()?;
            let handle = HANDLE(pipe.as_raw_handle());
            // SAFETY: the handle is open as long as `self`.
            if let Err(error) = unsafe { ConnectNamedPipe(handle, None) } {
                // The other start came before this call, or has gone again: what it wrote is
                // still there to be read.
                if error.code() != ERROR_PIPE_CONNECTED.to_hresult() &&
                    error.code() != ERROR_NO_DATA.to_hresult()
                {
                    return None;
                }
            }
            let text = heard(pipe);
            // SAFETY: the handle is open as long as `self`.
            let _ = unsafe { DisconnectNamedPipe(handle) };
            Some(text.unwrap_or_default())
        }
    }

    /// Reads what the start at the other end wrote. It has [`CALL_WAIT`] to write and close:
    /// one that does not must not keep later starts from being heard. Only what is there
    /// already is read, so that no read waits.
    fn heard(pipe: &OwnedHandle) -> io::Result<String> {
        let mut file = File::from(pipe.try_clone()?);
        let end = Instant::now() + CALL_WAIT;
        let mut bytes = Vec::new();
        let mut part = [0; 4096];
        while (bytes.len() as u64) < MOST_OF_A_REQUEST {
            let mut there = 0;
            let handle = HANDLE(file.as_raw_handle());
            // SAFETY: the handle is open as long as `file`, and `there` is where the answer
            // goes.
            let asked = unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut there), None) };
            // The other end has closed, and all that it wrote is read.
            if asked.is_err() {
                break;
            }
            if Instant::now() >= end {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if there == 0 {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            let room = (MOST_OF_A_REQUEST - bytes.len() as u64)
                .min(u64::from(there))
                .min(part.len() as u64) as usize;
            let read = file.read(&mut part[..room])?;
            bytes.extend_from_slice(&part[..read]);
        }
        String::from_utf8(bytes).map_err(io::Error::other)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_start_that_says_nothing_and_stays_is_not_waited_for_long() {
            let name = format!("web-browser-first-run-silent-{}", std::process::id());
            let first = claim(&name, "").expect("free");
            let (_, path) = pipe_of(&name).expect("a session");
            let _silent = File::options()
                .write(true)
                .open(path)
                .expect("the pipe is open to this account");
            let (sender, receiver) = std::sync::mpsc::channel();
            std::thread::spawn(move || sender.send(first.wait_for_call()));
            let call = receiver.recv_timeout(CALL_WAIT * 10);
            assert_eq!(call, Ok(Some(String::new())));
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod system {
    #[derive(Debug)]
    pub struct Claim;

    pub fn claim(_name: &str, _address: &str) -> Option<Claim> {
        Some(Claim)
    }

    impl Claim {
        pub fn wait_for_call(&self) -> Option<String> {
            None
        }
    }
}

#[cfg(all(test, any(target_os = "linux", windows)))]
mod tests {
    use super::*;

    #[test]
    fn a_second_claim_calls_the_first_and_another_folder_is_its_own() {
        let directory = tempfile::tempdir().expect("a folder");
        let folder = directory.path().join("data");
        let first = claim(&folder, "").expect("free");
        let _other = claim(&directory.path().join("other"), "").expect("another folder");
        assert!(claim(&folder, "").is_none());
        assert_eq!(first.wait_for_call().as_deref(), Some(""));
        // Nothing was written (rule FR2).
        assert!(!folder.exists());
        drop(first);
        assert!(claim(&folder, "").is_some(), "free again");
    }

    #[test]
    fn the_addresses_of_second_starts_come_in_their_order() {
        let directory = tempfile::tempdir().expect("a folder");
        let folder = directory.path().join("data");
        let first = claim(&folder, "").expect("free");
        for address in [
            "https://example.org/a?b#c",
            "two words",
            "https://example.net/",
        ] {
            // The start is made beside the wait: on Windows a later one is heard only while
            // somebody waits for a call.
            let second = {
                let folder = folder.clone();
                std::thread::spawn(move || claim(&folder, address).is_none())
            };
            assert_eq!(first.wait_for_call().as_deref(), Some(address));
            assert!(second.join().expect("ended"));
        }
        assert!(!folder.exists());
    }
}
