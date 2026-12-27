// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What Windows is told about the title bar that the window draws itself, and which Iced does
//! not offer (`docs/design/ux/title-bar.md`, the `full` recipe). All of the window's `unsafe`
//! code for the title bar is here.
//!
//! Iced 0.14 can make a window with no title bar, but cannot answer `WM_NCHITTEST`, Windows'
//! question of what is under the mouse. So the window is subclassed from outside, as
//! AccessKit's adapter does. The answer for each point is `title_bar.rs`'s. Windows then does
//! the drag, the double click, the resizing and the snap layouts itself. The presses on the
//! three buttons and the system menu on a right click are done here.
//!
//! On other systems nothing is attached.

use iced::window::{self, Window};
pub use platform::{events, install, open_menu, remove, set_row};

use crate::title_bar::WindowButton;

#[cfg(any(windows, test))]
mod marks;

#[cfg(not(windows))]
mod platform {
    use iced::futures::Stream;

    use super::{Window, WindowButton, window};

    pub fn install(_id: window::Id, _window: &dyn Window) -> Result<(), String> {
        Ok(())
    }

    pub fn remove(_id: window::Id) {}

    pub fn set_row(_id: window::Id, _tabs_end: f32, _scale: f32) {}

    pub fn open_menu(_id: window::Id) {}

    pub fn events() -> impl Stream<Item = (window::Id, Option<WindowButton>)> {
        iced::futures::stream::pending()
    }
}

#[cfg(windows)]
mod platform {
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::{Mutex, OnceLock};

    use iced::futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
    use iced::futures::{SinkExt, Stream, StreamExt};
    use iced::window::raw_window_handle::RawWindowHandle;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::Controls::MARGINS;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetSystemMenu, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT,
        HTCLOSE, HTLEFT, HTMAXBUTTON, HTMINBUTTON, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IsZoomed,
        PostMessageW, SC_CLOSE, SC_KEYMENU, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE,
        SetForegroundWindow, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN,
        TrackPopupMenu, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK,
        WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_NCRBUTTONUP,
        WM_SYSCOMMAND,
    };

    use super::marks::Marks;
    use super::{Window, WindowButton, window};
    use crate::title_bar::{Bar, Hit, Side};

    const SUBCLASS_ID: usize = 0x7072_6b31;

    /// What is kept of a window that was subclassed.
    struct Kept {
        id: window::Id,
        /// Where the tabs end, and the physical pixels to a logical one, as the window last
        /// drew them. Until it has, Windows is told nothing of its own.
        row: Option<(f32, f32)>,
    }

    /// The windows that were subclassed, by their handles.
    static WINDOWS: Mutex<BTreeMap<isize, Kept>> = Mutex::new(BTreeMap::new());
    /// The pointer and pressed marks of the buttons of each window, by its handle.
    static MARKS: Mutex<Marks<isize>> = Mutex::new(Marks::new());

    type Hovered = (window::Id, Option<WindowButton>);
    type Channel = (
        UnboundedSender<Hovered>,
        Mutex<Option<UnboundedReceiver<Hovered>>>,
    );
    static CHANNEL: OnceLock<Channel> = OnceLock::new();

    fn channel() -> &'static Channel {
        CHANNEL.get_or_init(|| {
            let (sender, receiver) = mpsc::unbounded();
            (sender, Mutex::new(Some(receiver)))
        })
    }

    pub fn events() -> impl Stream<Item = Hovered> {
        iced::stream::channel(16, async |mut output| {
            let receiver = channel().1.lock().ok().and_then(|mut slot| slot.take());
            if let Some(mut receiver) = receiver {
                while let Some(event) = receiver.next().await {
                    if output.send(event).await.is_err() {
                        break;
                    }
                }
            }
        })
    }

    /// Attaches the subclass. Call it on the thread that owns the window.
    pub fn install(id: window::Id, window: &dyn Window) -> Result<(), String> {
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
        if !attached.as_bool() {
            return Err("SetWindowSubclass failed".to_owned());
        }
        if let Ok(mut windows) = WINDOWS.lock() {
            windows.insert(hwnd.0 as isize, Kept { id, row: None });
        }
        // A window with no frame has no shadow either: a one-pixel frame gives it one.
        let margins = MARGINS {
            cxLeftWidth: 1,
            cxRightWidth: 1,
            cyTopHeight: 1,
            cyBottomHeight: 1,
        };
        // SAFETY: `margins` outlives the call, which only reads it.
        unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) }
            .map_err(|error| format!("the window has no shadow: {error}"))
    }

    pub fn set_row(id: window::Id, tabs_end: f32, scale: f32) {
        if let Ok(mut windows) = WINDOWS.lock() {
            for kept in windows.values_mut().filter(|kept| kept.id == id) {
                kept.row = Some((tabs_end, scale));
            }
        }
    }

    /// Forgets a window that has been closed.
    pub fn remove(id: window::Id) {
        if let Ok(mut windows) = WINDOWS.lock() {
            windows.retain(|_, kept| kept.id != id);
        }
    }

    /// Opens the system menu where Windows puts it for Alt+Space.
    pub fn open_menu(id: window::Id) {
        let hwnd = WINDOWS.lock().ok().and_then(|windows| {
            windows
                .iter()
                .find_map(|(hwnd, kept)| (kept.id == id).then_some(*hwnd))
        });
        if let Some(hwnd) = hwnd {
            post(HWND(hwnd as *mut c_void), SC_KEYMENU, isize::from(b' '));
        }
    }

    fn post(hwnd: HWND, command: u32, data: isize) {
        // SAFETY: the message carries numbers and no pointer.
        let _ = unsafe {
            PostMessageW(
                Some(hwnd),
                WM_SYSCOMMAND,
                WPARAM(command as usize),
                LPARAM(data),
            )
        };
    }

    /// The two signed coordinates that a mouse message packs into its `LPARAM`.
    fn point_of(lparam: LPARAM) -> (i32, i32) {
        (
            i32::from((lparam.0 & 0xffff) as u16 as i16),
            i32::from(((lparam.0 >> 16) & 0xffff) as u16 as i16),
        )
    }

    fn zoomed(hwnd: HWND) -> bool {
        // SAFETY: the call takes a window handle and nothing else.
        unsafe { IsZoomed(hwnd) }.as_bool()
    }

    /// Windows' code for what is at a point of the screen, or `None` where Windows' own answer
    /// stands.
    fn hit_test(hwnd: HWND, lparam: LPARAM) -> Option<u32> {
        let (tabs_end, scale) = WINDOWS.lock().ok()?.get(&(hwnd.0 as isize))?.row?;
        let (x, y) = point_of(lparam);
        let mut point = POINT { x, y };
        let mut client = RECT::default();
        // SAFETY: `point` and `client` are this function's own, of the types that the calls
        // write, and outlive them.
        unsafe {
            if !ScreenToClient(hwnd, &mut point).as_bool() {
                return None;
            }
            GetClientRect(hwnd, &mut client).ok()?;
        }
        let bar = Bar {
            width: client.right as f32 / scale,
            height: client.bottom as f32 / scale,
            tabs_end,
            maximised: zoomed(hwnd),
        };
        Some(
            match bar.hit(point.x as f32 / scale, point.y as f32 / scale) {
                Hit::Resize(Side::Top) => HTTOP,
                Hit::Resize(Side::Bottom) => HTBOTTOM,
                Hit::Resize(Side::Left) => HTLEFT,
                Hit::Resize(Side::Right) => HTRIGHT,
                Hit::Resize(Side::TopLeft) => HTTOPLEFT,
                Hit::Resize(Side::TopRight) => HTTOPRIGHT,
                Hit::Resize(Side::BottomLeft) => HTBOTTOMLEFT,
                Hit::Resize(Side::BottomRight) => HTBOTTOMRIGHT,
                Hit::Button(WindowButton::Minimise) => HTMINBUTTON,
                Hit::Button(WindowButton::Maximise) => HTMAXBUTTON,
                Hit::Button(WindowButton::Close) => HTCLOSE,
                Hit::Caption => HTCAPTION,
                Hit::Tabs | Hit::Page => HTCLIENT,
            },
        )
    }

    fn button_of(code: u32) -> Option<WindowButton> {
        match code {
            HTMINBUTTON => Some(WindowButton::Minimise),
            HTMAXBUTTON => Some(WindowButton::Maximise),
            HTCLOSE => Some(WindowButton::Close),
            _ => None,
        }
    }

    fn hover(hwnd: HWND, code: u32) {
        let code = if button_of(code).is_some() { code } else { 0 };
        if MARKS
            .lock()
            .is_ok_and(|mut marks| marks.hover(hwnd.0 as isize, code))
        {
            let id = WINDOWS
                .lock()
                .ok()
                .and_then(|windows| windows.get(&(hwnd.0 as isize)).map(|kept| kept.id));
            if let Some(id) = id {
                let _ = channel().0.unbounded_send((id, button_of(code)));
            }
        }
    }

    fn press(hwnd: HWND, code: u32) {
        if let Ok(mut marks) = MARKS.lock() {
            marks.press(hwnd.0 as isize, code);
        }
    }

    /// Ends the press that was begun on a button of this window, and answers which.
    fn release(hwnd: HWND) -> u32 {
        MARKS
            .lock()
            .map_or(0, |mut marks| marks.release(hwnd.0 as isize))
    }

    /// The window's messages, before the window library sees them.
    ///
    /// # Safety
    ///
    /// Only Windows calls it, as the subclass of the window that [`install`] attached it to.
    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        // For the messages of the non-client area, the code of what is under the pointer.
        let code = wparam.0 as u32;
        match message {
            WM_NCHITTEST => {
                if let Some(hit) = hit_test(hwnd, lparam) {
                    return LRESULT(hit as isize);
                }
            },
            WM_NCMOUSEMOVE => {
                hover(hwnd, code);
                if button_of(code).is_some() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE | TME_NONCLIENT,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: `track` has its size in `cbSize` and outlives the call.
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
            },
            WM_MOUSEMOVE => hover(hwnd, 0),
            // A press that was begun on a button ends when the pointer leaves the buttons or
            // the left button is let go elsewhere: a later release on that button, pressed
            // somewhere else, must do nothing.
            WM_NCMOUSELEAVE => {
                release(hwnd);
                hover(hwnd, 0);
            },
            WM_LBUTTONUP => {
                release(hwnd);
            },
            // The press is kept from Windows, which would draw a button of its own, and the
            // release on the same button does what the button says.
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if button_of(code).is_some() => {
                press(hwnd, code);
                return LRESULT(0);
            },
            WM_NCLBUTTONUP => {
                let pressed = release(hwnd);
                if let Some(button) = button_of(code) {
                    if pressed == code {
                        let command = match button {
                            WindowButton::Minimise => SC_MINIMIZE,
                            WindowButton::Maximise if zoomed(hwnd) => SC_RESTORE,
                            WindowButton::Maximise => SC_MAXIMIZE,
                            WindowButton::Close => SC_CLOSE,
                        };
                        post(hwnd, command, 0);
                    }
                    return LRESULT(0);
                }
            },
            // A right click on the empty part of the row: the system menu, shown from here.
            WM_NCRBUTTONUP if code == HTCAPTION => {
                let (x, y) = point_of(lparam);
                // SAFETY: the menu is the window's own system menu, shown on the window's
                // thread; `TPM_RETURNCMD` makes the call answer with what was chosen.
                let chosen = unsafe {
                    let menu = GetSystemMenu(hwnd, false);
                    let _ = SetForegroundWindow(hwnd);
                    let flags = TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON;
                    TrackPopupMenu(menu, flags, x, y, Some(0), hwnd, None)
                };
                if chosen.0 != 0 {
                    post(hwnd, chosen.0 as u32, 0);
                }
                return LRESULT(0);
            },
            WM_NCDESTROY => {
                // Windows may give the handle to another window: nothing is posted to it now.
                if let Ok(mut windows) = WINDOWS.lock() {
                    windows.remove(&(hwnd.0 as isize));
                }
                if let Ok(mut marks) = MARKS.lock() {
                    marks.forget(hwnd.0 as isize);
                }
                // SAFETY: takes off what `install` put on, from the window's own thread.
                let _ = unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID) };
            },
            _ => {},
        }
        // SAFETY: the message is passed on as it came.
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }
}
