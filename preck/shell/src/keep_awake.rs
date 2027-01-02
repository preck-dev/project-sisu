// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Keeps the screen on while a page holds a screen wake lock (issue #1152).
//!
//! The engine says when the first lock is taken and when the last one ends
//! ([`WakeLockDelegate`]). A thread of its own asks the system, so that a service that answers
//! slowly holds nothing up, and so that Windows is told by one thread, which is what its call
//! counts.

use std::sync::mpsc::{Sender, channel};
use std::thread;

use servo::{WakeLockDelegate, WakeLockType};

/// What can keep the screen on.
trait Screen: Send + 'static {
    fn keep_on(&mut self, on: bool) -> Result<(), String>;
}

struct KeepAwake(Sender<bool>);

impl KeepAwake {
    fn start(mut screen: impl Screen) -> Option<Box<dyn WakeLockDelegate>> {
        let (sender, receiver) = channel();
        let run = move || {
            for on in receiver {
                if let Err(error) = screen.keep_on(on) {
                    note!("the screen may not stay on as asked: {error}");
                }
            }
            // The engine is gone.
            let _ = screen.keep_on(false);
        };
        thread::Builder::new()
            .name("keep-awake".into())
            .spawn(run)
            .ok()?;
        Some(Box::new(KeepAwake(sender)))
    }
}

impl WakeLockDelegate for KeepAwake {
    fn acquire(&self, _: WakeLockType) -> Result<(), Box<dyn std::error::Error>> {
        Ok(self.0.send(true)?)
    }

    fn release(&self, _: WakeLockType) -> Result<(), Box<dyn std::error::Error>> {
        Ok(self.0.send(false)?)
    }
}

/// What keeps the screen on here, or none if nothing can be asked: the engine then refuses
/// pages their locks.
pub fn of_this_system() -> Option<Box<dyn WakeLockDelegate>> {
    #[cfg(target_os = "windows")]
    {
        KeepAwake::start(windows_screen::Display)
    }
    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
    {
        over(zbus::block_on(zbus::Connection::session()).ok()?)
    }
    #[cfg(not(any(
        target_os = "windows",
        all(target_os = "linux", not(target_env = "ohos"))
    )))]
    {
        None
    }
}

/// The screen saver of the desktop that `connection` is the bus of, if it has one. Each call
/// waits for its answer on the thread that asks; between the calls a thread of `zbus` reads what
/// the bus sends.
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub fn over(connection: zbus::Connection) -> Option<Box<dyn WakeLockDelegate>> {
    let reply = zbus::block_on(connection.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "NameHasOwner",
        &(screen_saver::NAME,),
    ))
    .ok()?;
    if !reply.body().deserialize::<bool>().ok()? {
        return None;
    }
    KeepAwake::start(screen_saver::ScreenSaver {
        connection,
        cookie: None,
    })
}

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod screen_saver {
    use super::Screen;
    use crate::strings::{APP_NAME, KEEPS_SCREEN_ON};

    /// The name, and the interface, that GNOME, KDE and others answer to.
    pub(super) const NAME: &str = "org.freedesktop.ScreenSaver";
    const PATH: &str = "/org/freedesktop/ScreenSaver";

    pub(super) struct ScreenSaver {
        pub(super) connection: zbus::Connection,
        /// What names our request, while there is one. The desktop also drops the request when
        /// the connection ends.
        pub(super) cookie: Option<u32>,
    }

    impl Screen for ScreenSaver {
        fn keep_on(&mut self, on: bool) -> Result<(), String> {
            let call = |method: &str, error: zbus::Error| format!("{method}: {error}");
            if on && self.cookie.is_none() {
                let reply = zbus::block_on(self.connection.call_method(
                    Some(NAME),
                    PATH,
                    Some(NAME),
                    "Inhibit",
                    &(APP_NAME, KEEPS_SCREEN_ON),
                ))
                .map_err(|error| call("Inhibit", error))?;
                let cookie = reply.body().deserialize::<u32>();
                self.cookie = Some(cookie.map_err(|error| call("Inhibit", error))?);
            } else if !on && let Some(cookie) = self.cookie.take() {
                zbus::block_on(self.connection.call_method(
                    Some(NAME),
                    PATH,
                    Some(NAME),
                    "UnInhibit",
                    &(cookie,),
                ))
                .map_err(|error| call("UnInhibit", error))?;
            }
            Ok(())
        }
    }
}

#[cfg(target_os = "windows")]
mod windows_screen {
    use windows::Win32::System::Power::{
        ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, EXECUTION_STATE,
        SetThreadExecutionState,
    };

    use super::Screen;

    /// Windows' own count of what the calling thread needs.
    pub(super) struct Display;

    fn set(state: EXECUTION_STATE) -> Result<EXECUTION_STATE, String> {
        // SAFETY: the call takes flags by value and touches no memory of ours.
        let before = unsafe { SetThreadExecutionState(state) };
        if before.0 == 0 {
            return Err("SetThreadExecutionState failed".into());
        }
        Ok(before)
    }

    impl Screen for Display {
        fn keep_on(&mut self, on: bool) -> Result<(), String> {
            set(if on {
                ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
            } else {
                ES_CONTINUOUS
            })
            .map(drop)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_display_is_required_while_it_is_kept_on_and_only_then() {
            // The call gives back what the thread needed before it.
            let required = || set(ES_CONTINUOUS).unwrap().0 & ES_DISPLAY_REQUIRED.0 != 0;
            Display.keep_on(true).unwrap();
            assert!(required());
            Display.keep_on(true).unwrap();
            Display.keep_on(false).unwrap();
            assert!(!required());
        }
    }
}
