// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Keeps the window knowing where the pointer is (issue #2398).
//!
//! When the pointer leaves a window, Iced forgets its place, and neither the wheel nor a
//! button does anything until a move says where it is. Winit 0.30 sends no move when the
//! pointer comes back to the very point it was last seen at: after a minimised window is
//! restored, or after another window over the pointer is gone. So the first move after such a
//! leave is preceded here by one to the next pixel, and so is a turn of the wheel or a press
//! that arrives with no move before it.
//!
//! On other systems nothing is attached.

#[cfg(not(windows))]
use iced::window::Window;

/// Attaches to a window. Call it on the thread that owns the window.
#[cfg(not(windows))]
pub fn attach(_window: &dyn Window) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
pub use platform::attach;

#[cfg(windows)]
mod platform {
    use std::collections::BTreeSet;
    use std::ffi::c_void;
    use std::sync::Mutex;

    use iced::window::Window;
    use iced::window::raw_window_handle::RawWindowHandle;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN,
        WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_RBUTTONDBLCLK,
        WM_RBUTTONDOWN, WM_XBUTTONDBLCLK, WM_XBUTTONDOWN,
    };

    const SUBCLASS_ID: usize = 0x7072_6b32;

    /// The windows whose window library has the pointer's place, by their handles.
    static KNOWN: Mutex<BTreeSet<isize>> = Mutex::new(BTreeSet::new());

    pub fn attach(window: &dyn Window) -> Result<(), String> {
        let handle = window
            .window_handle()
            .map_err(|error| format!("the window has no handle: {error}"))?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err("the window is not a Win32 window".to_owned());
        };
        let hwnd = HWND(handle.hwnd.get() as *mut c_void);
        // SAFETY: `hwnd` is the window of this thread, given by the window library, and
        // `subclass_proc` is a function of the program that lasts as long as it does. It takes
        // itself off the window when the window is destroyed.
        let attached = unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, 0) };
        if attached.as_bool() {
            Ok(())
        } else {
            Err("SetWindowSubclass failed".to_owned())
        }
    }

    fn known(hwnd: HWND) -> bool {
        KNOWN
            .lock()
            .is_ok_and(|known| known.contains(&(hwnd.0 as isize)))
    }

    fn set_known(hwnd: HWND, is_known: bool) {
        if let Ok(mut known) = KNOWN.lock() {
            if is_known {
                known.insert(hwnd.0 as isize);
            } else {
                known.remove(&(hwnd.0 as isize));
            }
        }
    }

    /// The two signed coordinates that a mouse message packs into its `LPARAM`.
    fn point_of(lparam: LPARAM) -> POINT {
        POINT {
            x: i32::from((lparam.0 & 0xffff) as u16 as i16),
            y: i32::from(((lparam.0 >> 16) & 0xffff) as u16 as i16),
        }
    }

    fn move_to(x: i32, y: i32) -> LPARAM {
        LPARAM((((y as u32 & 0xffff) << 16) | (x as u32 & 0xffff)) as isize)
    }

    /// The client area of the window, if the point is inside it.
    fn client_holding(hwnd: HWND, point: POINT) -> Option<RECT> {
        let mut area = RECT::default();
        // SAFETY: `area` outlives the call, which only writes it.
        unsafe { GetClientRect(hwnd, &mut area) }.ok()?;
        ((area.left..area.right).contains(&point.x) && (area.top..area.bottom).contains(&point.y))
            .then_some(area)
    }

    /// Tells the window library that the pointer is at `point`, a point of the client area:
    /// first at the pixel beside it, because it passes on no move to where it last saw the
    /// pointer.
    ///
    /// # Safety
    ///
    /// Only from the subclass procedure of `hwnd`.
    unsafe fn tell(hwnd: HWND, keys: WPARAM, point: POINT) {
        let beside = if point.x > 0 {
            point.x - 1
        } else {
            point.x + 1
        };
        for x in [beside, point.x] {
            // SAFETY: the message carries numbers and no pointer.
            unsafe { DefSubclassProc(hwnd, WM_MOUSEMOVE, keys, move_to(x, point.y)) };
        }
    }

    /// The window's messages, before the window library sees them.
    ///
    /// # Safety
    ///
    /// Only Windows calls it, as the subclass of the window that [`attach`] attached it to.
    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        // The keys and buttons held, as a move carries them: the low word of the others.
        let keys = WPARAM(wparam.0 & 0xffff);
        match message {
            WM_MOUSEMOVE => {
                let point = point_of(lparam);
                // A move outside the client area, while a button is held, is a leave too.
                let inside = client_holding(hwnd, point).is_some();
                if inside && !known(hwnd) {
                    // SAFETY: this is the subclass procedure of `hwnd`.
                    unsafe { tell(hwnd, keys, point) };
                }
                set_known(hwnd, inside);
            },
            WM_MOUSELEAVE => set_known(hwnd, false),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK |
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONDBLCLK |
            WM_XBUTTONDOWN | WM_XBUTTONDBLCLK
                if !known(hwnd) =>
            {
                let mut point = point_of(lparam);
                // The wheel's place is one of the screen, a button's one of the client area.
                let placed = !matches!(message, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) ||
                    // SAFETY: `point` outlives the call.
                    unsafe { ScreenToClient(hwnd, &mut point) }.as_bool();
                if placed && client_holding(hwnd, point).is_some() {
                    set_known(hwnd, true);
                    // SAFETY: this is the subclass procedure of `hwnd`.
                    unsafe { tell(hwnd, keys, point) };
                }
            },
            WM_NCDESTROY => {
                set_known(hwnd, false);
                // SAFETY: takes off what `attach` put on, from the window's own thread.
                let _ = unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID) };
            },
            _ => {},
        }
        // SAFETY: the message is passed on as it came.
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }
}
