// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The screen that the window is on, as the picture clock asks about it (`pace.rs`).
//!
//! - **Windows:** DXGI waits for the next picture of the monitor that the window is on, and the
//!   system says that monitor's rate. Both follow the window to another screen.
//! - **Linux with X11:** `RandR` says the rate of the screen under the middle of the window.
//!   There is no wait for the picture: the clock keeps the time at that rate.
//! - **Elsewhere** (Wayland among them): nothing is asked, and the clock runs at
//!   [`UNKNOWN_RATE`](crate::pace::UNKNOWN_RATE).

use std::sync::Arc;

use iced::window::Window;
#[cfg(any(windows, target_os = "linux"))]
use iced::window::raw_window_handle::RawWindowHandle;

use crate::pace::Screen;

/// The screen of `window`, on a system that can be asked.
#[cfg(windows)]
pub fn of(window: &dyn Window) -> Option<Arc<dyn Screen>> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => {
            Some(Arc::new(windows_screen::Monitor::of(handle.hwnd.get())))
        },
        _ => None,
    }
}

/// The screen of `window`, on a system that can be asked.
#[cfg(target_os = "linux")]
pub fn of(window: &dyn Window) -> Option<Arc<dyn Screen>> {
    let id = match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => u32::try_from(handle.window).ok()?,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return None,
    };
    Some(Arc::new(x11_screen::Monitor::of(id)?))
}

/// The screen of `window`, on a system that can be asked.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn of(_window: &dyn Window) -> Option<Arc<dyn Screen>> {
    None
}

/// The handle of `window` as the drawing names it (`iced_wgpu`): Windows' own, and 0 elsewhere,
/// where no picture is left out.
pub fn handle(window: &dyn Window) -> isize {
    #[cfg(windows)]
    if let Ok(handle) = window.window_handle() &&
        let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        return handle.hwnd.get();
    }
    #[cfg(not(windows))]
    let _ = window;
    0
}

/// The redraws that are owed, and the thread that asks Windows for them.
#[cfg(all(windows, feature = "window"))]
mod redraw {
    use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
    use std::thread::Thread;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{RDW_INTERNALPAINT, RedrawWindow};

    use crate::pace::Redraws;

    static OWED: Mutex<Redraws> = Mutex::new(Redraws::new());
    static WAKER: OnceLock<Thread> = OnceLock::new();

    /// The longest sleep while a redraw is owed, so that an earlier one is not slept over.
    const SLICE: Duration = Duration::from_millis(2);

    fn owed() -> MutexGuard<'static, Redraws> {
        // Nothing is left half done by a panic.
        OWED.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Has `window` draw again at `at`, and each `again` after that until it shows a picture.
    pub fn draw_again(window: isize, at: Instant, again: Duration) {
        owed().owe(window, at, again);
        WAKER
            .get_or_init(|| std::thread::spawn(wake).thread().clone())
            .unpark();
    }

    /// `window` has shown a picture.
    pub fn shown(window: isize) {
        owed().shown(window);
    }

    fn wake() {
        loop {
            let (due, next) = {
                let mut owed = owed();
                (owed.due(Instant::now()), owed.next())
            };
            for window in due {
                let window = HWND(window as *mut std::ffi::c_void);
                // SAFETY: a window that has gone is refused, and nothing else is done.
                let _ = unsafe { RedrawWindow(Some(window), None, None, RDW_INTERNALPAINT) };
            }
            match next {
                // `sleep` is fine to the millisecond; a wait with a time limit on a channel
                // or a parked thread is only as fine as the system's timer.
                Some(at) => {
                    std::thread::sleep(at.saturating_duration_since(Instant::now()).min(SLICE))
                },
                None => std::thread::park(),
            }
        }
    }
}

#[cfg(all(windows, feature = "window"))]
pub use redraw::{draw_again, shown};

/// Nothing: pictures are left out on Windows only (`drawing.rs`).
#[cfg(not(windows))]
pub fn draw_again(_window: isize, _at: std::time::Instant, _again: std::time::Duration) {}

/// Nothing, as [`draw_again`].
#[cfg(not(windows))]
pub fn shown(_window: isize) {}

/// The name of the graphics card that drives the monitor of `window`, on Windows.
pub fn card_of_the_screen(window: isize) -> Option<String> {
    #[cfg(windows)]
    {
        windows_screen::card_of_the_screen(window)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

#[cfg(windows)]
mod windows_screen {
    use std::ffi::c_void;
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput};
    use windows::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, HMONITOR,
        MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
    use windows::core::PCWSTR;

    use crate::pace::Screen;

    /// How long a monitor's rate is believed: a person may change it.
    const KEPT: Duration = Duration::from_secs(1);

    #[derive(Clone)]
    struct Found {
        monitor: isize,
        at: Instant,
        rate: Option<f64>,
        /// The output, and the factory that listed it: while the factory is current, so is the
        /// output, and the adapters need not be walked again.
        output: Option<(IDXGIFactory1, IDXGIOutput)>,
    }

    pub(super) struct Monitor {
        window: isize,
        found: Mutex<Option<Found>>,
    }

    // SAFETY: the only things in `Found` that Rust cannot tell this of are DXGI objects, and
    // DXGI's objects may be used from any thread.
    unsafe impl Send for Monitor {}
    // SAFETY: as above; the cache itself is behind a lock.
    unsafe impl Sync for Monitor {}

    impl Monitor {
        pub(super) fn of(window: isize) -> Monitor {
            Monitor {
                window,
                found: Mutex::new(None),
            }
        }

        fn window(&self) -> HWND {
            HWND(self.window as *mut c_void)
        }

        fn found(&self) -> Found {
            // SAFETY: a window that has gone is answered with the nearest monitor.
            let monitor = unsafe { MonitorFromWindow(self.window(), MONITOR_DEFAULTTONEAREST) };
            let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(found) = found.as_ref() &&
                found.monitor == monitor.0 as isize &&
                found.at.elapsed() < KEPT
            {
                return found.clone();
            }
            // This runs on the clock's thread just before the wait for the picture, so the
            // output is looked for again only when it may have changed.
            let kept = found
                .take()
                .filter(|found| found.monitor == monitor.0 as isize)
                .and_then(|found| found.output)
                // SAFETY: the factory is alive: this is a counted reference to it.
                .filter(|(factory, _)| unsafe { factory.IsCurrent() }.as_bool());
            let new = Found {
                monitor: monitor.0 as isize,
                at: Instant::now(),
                rate: rate_of(monitor),
                output: kept.or_else(|| output_of(monitor)),
            };
            *found = Some(new.clone());
            new
        }
    }

    fn rate_of(monitor: HMONITOR) -> Option<f64> {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `info` says its own size and outlives the call.
        if !unsafe { GetMonitorInfoW(monitor, &raw mut info.monitorInfo) }.as_bool() {
            return None;
        }
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..DEVMODEW::default()
        };
        // SAFETY: the name ends in a zero, as the system wrote it, and `mode` says its size.
        let asked = unsafe {
            EnumDisplaySettingsW(
                PCWSTR(info.szDevice.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &raw mut mode,
            )
        };
        // 0 and 1 stand for "the hardware's own", which is no figure.
        (asked.as_bool() && mode.dmDisplayFrequency > 1).then(|| f64::from(mode.dmDisplayFrequency))
    }

    pub(super) fn card_of_the_screen(window: isize) -> Option<String> {
        let window = HWND(window as *mut c_void);
        // SAFETY: a window that is not there is answered with the nearest monitor.
        let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) };
        // SAFETY: makes a new factory, which knows the outputs as they are now.
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
        // SAFETY (the calls below): they are asked until they say that there is no more.
        (0..)
            .map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok())
            .find(|adapter| {
                (0..)
                    .map_while(|index| unsafe { adapter.EnumOutputs(index) }.ok())
                    .any(|output| {
                        unsafe { output.GetDesc() }
                            .is_ok_and(|description| description.Monitor == monitor)
                    })
            })
            .and_then(|adapter| unsafe { adapter.GetDesc1() }.ok())
            .map(|description| {
                let name = description.Description;
                let end = name
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(name.len());
                String::from_utf16_lossy(&name[..end])
            })
    }

    /// The output of the graphics card that shows `monitor`.
    fn output_of(monitor: HMONITOR) -> Option<(IDXGIFactory1, IDXGIOutput)> {
        // SAFETY: makes a new factory, which knows the outputs as they are now.
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
        // SAFETY (the three calls below): they are asked until they say that there is no more.
        let output = (0..)
            .map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok())
            .find_map(|adapter| {
                (0..)
                    .map_while(|index| unsafe { adapter.EnumOutputs(index) }.ok())
                    .find(|output| {
                        unsafe { output.GetDesc() }
                            .is_ok_and(|description| description.Monitor == monitor)
                    })
            })?;
        Some((factory, output))
    }

    impl Screen for Monitor {
        fn rate(&self) -> Option<f64> {
            self.found().rate
        }

        fn hidden(&self) -> bool {
            // SAFETY (both): they only read the window's state.
            unsafe {
                IsIconic(self.window()).as_bool() || !IsWindowVisible(self.window()).as_bool()
            }
        }

        fn wait(&self) -> bool {
            // SAFETY: the output is alive: this is a counted reference to it.
            self.found()
                .output
                .is_some_and(|(_, output)| unsafe { output.WaitForVBlank() }.is_ok())
        }
    }
}

#[cfg(target_os = "linux")]
mod x11_screen {
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use x11rb::connection::Connection as _;
    use x11rb::protocol::randr::ConnectionExt as _;
    use x11rb::protocol::xproto::{ConnectionExt as _, MapState};
    use x11rb::rust_connection::RustConnection;

    use crate::pace::Screen;

    /// How long a rate is believed before it is asked for again.
    const KEPT: Duration = Duration::from_secs(1);

    pub(super) struct Monitor {
        connection: RustConnection,
        root: u32,
        window: u32,
        rate: Mutex<Option<(Instant, Option<f64>)>>,
    }

    impl Monitor {
        pub(super) fn of(window: u32) -> Option<Monitor> {
            let (connection, screen) = x11rb::connect(None).ok()?;
            let root = connection.setup().roots.get(screen)?.root;
            Some(Monitor {
                connection,
                root,
                window,
                rate: Mutex::new(None),
            })
        }

        fn ask_rate(&self) -> Option<f64> {
            let geometry = self
                .connection
                .get_geometry(self.window)
                .ok()?
                .reply()
                .ok()?;
            let middle = self
                .connection
                .translate_coordinates(
                    self.window,
                    self.root,
                    i16::try_from(geometry.width / 2).ok()?,
                    i16::try_from(geometry.height / 2).ok()?,
                )
                .ok()?
                .reply()
                .ok()?;
            let (x, y) = (i32::from(middle.dst_x), i32::from(middle.dst_y));
            let resources = self
                .connection
                .randr_get_screen_resources_current(self.root)
                .ok()?
                .reply()
                .ok()?;
            resources.crtcs.iter().find_map(|&crtc| {
                let shown = self
                    .connection
                    .randr_get_crtc_info(crtc, resources.config_timestamp)
                    .ok()?
                    .reply()
                    .ok()?;
                let (left, top) = (i32::from(shown.x), i32::from(shown.y));
                let inside = (left..left + i32::from(shown.width)).contains(&x) &&
                    (top..top + i32::from(shown.height)).contains(&y);
                let mode = resources.modes.iter().find(|mode| mode.id == shown.mode)?;
                let dots = f64::from(mode.htotal) * f64::from(mode.vtotal);
                (inside && mode.dot_clock > 0 && dots > 0.0)
                    .then(|| f64::from(mode.dot_clock) / dots)
            })
        }
    }

    impl Screen for Monitor {
        fn rate(&self) -> Option<f64> {
            let mut kept = self.rate.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((at, rate)) = *kept &&
                at.elapsed() < KEPT
            {
                return rate;
            }
            let rate = self.ask_rate();
            *kept = Some((Instant::now(), rate));
            rate
        }

        /// A window that a window manager has minimised is not mapped.
        fn hidden(&self) -> bool {
            self.connection
                .get_window_attributes(self.window)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .is_some_and(|attributes| attributes.map_state != MapState::VIEWABLE)
        }
    }
}
