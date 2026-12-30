// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The wheel and a press find the pointer after it left the window and came back to the same
//! point (issue #2398). A real window of the window library is sent the messages that Windows
//! sends, and its events are read as Iced reads them: a leave forgets the place, a move sets
//! it. Windows only.

#[cfg(windows)]
mod windows_only {
    use std::ffi::c_void;

    use iced::window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    };
    use winit::application::ApplicationHandler;
    use winit::event::{ElementState, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, EventLoop};
    use winit::platform::windows::EventLoopBuilderExtWindows;
    use winit::window::{Window, WindowId};

    fn packed(x: i32, y: i32) -> isize {
        (((y as u32 & 0xffff) << 16) | (x as u32 & 0xffff)) as isize
    }

    #[derive(Default)]
    struct Run {
        window: Option<Window>,
        place: Option<(f64, f64)>,
        /// What the place was at each turn of the wheel and each press.
        wheels: Vec<Option<(f64, f64)>>,
        presses: Vec<Option<(f64, f64)>>,
    }

    impl ApplicationHandler for Run {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            let attributes = Window::default_attributes()
                .with_visible(false)
                .with_inner_size(winit::dpi::PhysicalSize::new(400, 300));
            let window = event_loop.create_window(attributes).expect("a window");
            preck_shell::pointer_place::attach(&window).expect("attached");
            let RawWindowHandle::Win32(handle) = window.window_handle().expect("a handle").as_raw()
            else {
                panic!("not a Win32 window");
            };
            let hwnd = HWND(handle.hwnd.get() as *mut c_void);
            let mut screen = POINT { x: 100, y: 80 };
            // SAFETY: the window is this thread's and `screen` outlives the call.
            assert!(unsafe { ClientToScreen(hwnd, &mut screen) }.as_bool());
            let send = |message, wparam, lparam| {
                // SAFETY: the window is this thread's; the messages carry numbers only.
                unsafe { SendMessageW(hwnd, message, Some(WPARAM(wparam)), Some(LPARAM(lparam))) };
            };
            let here = packed(100, 80);
            let wheel = || send(WM_MOUSEWHEEL, 120 << 16, packed(screen.x, screen.y));
            let press = || {
                send(WM_LBUTTONDOWN, 1, here);
                send(WM_LBUTTONUP, 0, here);
            };

            // Left, back at the same point, then the wheel and a press.
            send(WM_MOUSEMOVE, 0, here);
            send(WM_MOUSELEAVE, 0, 0);
            send(WM_MOUSEMOVE, 0, here);
            wheel();
            press();
            // Left, and no move at all before the wheel.
            send(WM_MOUSELEAVE, 0, 0);
            wheel();
            // And before a press.
            send(WM_MOUSELEAVE, 0, 0);
            press();
            self.window = Some(window);
        }

        fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
            match event {
                WindowEvent::CursorMoved { position, .. } => {
                    self.place = Some((position.x, position.y));
                },
                WindowEvent::CursorLeft { .. } => self.place = None,
                WindowEvent::MouseWheel { .. } => self.wheels.push(self.place),
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                } => self.presses.push(self.place),
                _ => {},
            }
            if self.wheels.len() == 2 && self.presses.len() == 2 {
                event_loop.exit();
            }
        }
    }

    #[test]
    fn the_wheel_and_a_press_find_the_pointer_after_a_leave() {
        let event_loop = EventLoop::builder()
            .with_any_thread(true)
            .build()
            .expect("an event loop");
        let mut run = Run::default();
        event_loop.run_app(&mut run).expect("the loop ran");
        let there = Some((100.0, 80.0));
        assert_eq!(run.wheels, [there, there]);
        assert_eq!(run.presses, [there, there]);
    }
}
