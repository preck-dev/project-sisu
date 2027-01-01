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
//! namespace, on Windows an event of the person's session. A second start calls that name, and
//! the screen that holds it comes to the front. The address of that start goes with the call, in
//! memory too: on Linux through the socket, on Windows through a named pipe of the session,
//! which is the name there.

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
    use std::io::{Read, Write};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{
        ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE,
    };
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerSessionId,
        PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::core::HSTRING;

    use crate::data_folder::MOST_OF_A_REQUEST;

    /// How long a second start waits for the screen to take the address of one before it.
    const BUSY_WAIT: Duration = Duration::from_secs(10);

    #[derive(Debug)]
    pub struct Claim(Option<OwnedHandle>);

    pub fn claim(name: &str, address: &str) -> Option<Claim> {
        let mut session = 0;
        // SAFETY: the number is this process's, and `session` is where the answer goes.
        if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }.is_err() {
            return Some(Claim(None));
        }
        // The names of pipes are the computer's: the session is part of this one.
        let path = format!(r"\\.\pipe\{name}-{session}");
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
            match File::options().write(true).open(&path) {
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
            let mut text = String::new();
            let read = pipe.try_clone().and_then(|copy| {
                File::from(copy)
                    .take(MOST_OF_A_REQUEST)
                    .read_to_string(&mut text)
            });
            // SAFETY: the handle is open as long as `self`.
            let _ = unsafe { DisconnectNamedPipe(handle) };
            Some(read.map_or_else(|_| String::new(), |_| text))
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
        for address in ["https://example.org/a?b#c", "two words"] {
            // A start ends once it has written, whether or not it was heard yet.
            let second = {
                let folder = folder.clone();
                std::thread::spawn(move || claim(&folder, address).is_none())
            };
            assert_eq!(first.wait_for_call().as_deref(), Some(address));
            assert!(second.join().expect("ended"));
        }
        assert!(claim(&folder, "https://example.net/").is_none());
        assert_eq!(
            first.wait_for_call().as_deref(),
            Some("https://example.net/")
        );
        assert!(!folder.exists());
    }
}
