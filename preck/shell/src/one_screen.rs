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
//! the screen that holds it comes to the front.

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
/// another program holds it, has been asked to come to the front, and this one is to end.
///
/// Where the system gives no name, the screen is shown all the same.
pub fn claim(folder: &Path) -> Option<Claim> {
    system::claim(&name(folder)).map(Claim)
}

/// The screen of a folder, held by this program.
#[derive(Debug)]
pub struct Claim(system::Claim);

impl Claim {
    /// Waits until another start asks for the screen. `false`: no start can ask any more.
    pub fn wait_for_call(&self) -> bool {
        self.0.wait_for_call()
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};

    #[derive(Debug)]
    pub struct Claim(Option<UnixListener>);

    pub fn claim(name: &str) -> Option<Claim> {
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
                // To connect is to call.
                match UnixStream::connect_addr(&address) {
                    Ok(stream) if is_ours(&stream) => None,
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
        pub fn wait_for_call(&self) -> bool {
            let Some(listener) = &self.0 else {
                return false;
            };
            loop {
                match listener.accept() {
                    Ok((stream, _)) if is_ours(&stream) => return true,
                    Ok(_) => {},
                    Err(_) => return false,
                }
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        CreateEventW, INFINITE, SetEvent, WaitForSingleObject,
    };
    use windows::core::HSTRING;

    #[derive(Debug)]
    pub struct Claim(Option<OwnedHandle>);

    pub fn claim(name: &str) -> Option<Claim> {
        // `Local\`: a name of this session, which no other person's session sees.
        let name = HSTRING::from(format!("Local\\{name}"));
        // An event that resets itself when a wait for it ends.
        // SAFETY: the name lives for the whole call.
        let Ok(event) = (unsafe { CreateEventW(None, false, false, &name) }) else {
            return Some(Claim(None));
        };
        // SAFETY: nothing has been called since the event was made.
        let there = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        // SAFETY: the handle is new, and this is its one owner.
        let event = unsafe { OwnedHandle::from_raw_handle(event.0) };
        if !there {
            return Some(Claim(Some(event)));
        }
        crate::first_run_window::allow_the_next_window_to_the_front();
        // SAFETY: the handle is open.
        match unsafe { SetEvent(HANDLE(event.as_raw_handle())) } {
            Ok(()) => None,
            Err(_) => Some(Claim(None)),
        }
    }

    impl Claim {
        pub fn wait_for_call(&self) -> bool {
            let Some(event) = &self.0 else {
                return false;
            };
            // SAFETY: the handle is open as long as `self`.
            unsafe { WaitForSingleObject(HANDLE(event.as_raw_handle()), INFINITE) == WAIT_OBJECT_0 }
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod system {
    #[derive(Debug)]
    pub struct Claim;

    pub fn claim(_name: &str) -> Option<Claim> {
        Some(Claim)
    }

    impl Claim {
        pub fn wait_for_call(&self) -> bool {
            false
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
        let first = claim(&folder).expect("free");
        let _other = claim(&directory.path().join("other")).expect("another folder");
        assert!(claim(&folder).is_none());
        assert!(first.wait_for_call());
        // Nothing was written (rule FR2).
        assert!(!folder.exists());
        drop(first);
        assert!(claim(&folder).is_some(), "free again");
    }
}
