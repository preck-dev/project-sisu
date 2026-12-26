// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! For tests: calls of the driver that fail (a change of ours, see `PRECK.md`).

/// The calls that a test can let fail.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DriverCall {
    /// Making the context current that `create_context` has just made.
    MakeNewContextCurrent,
    /// Making the pbuffer of a surface (ANGLE).
    CreatePbufferSurface,
    /// Creating the GL objects of a surface (EGL on Linux), which give 0 after a reset.
    CreateSurfaceObjects,
}

#[cfg(feature = "sm-test-failures")]
std::thread_local! {
    static NEXT: std::cell::Cell<Option<(DriverCall, u32)>> = const { std::cell::Cell::new(None) };
}

/// Lets the next `times` such calls on this thread fail.
#[cfg(feature = "sm-test-failures")]
pub fn fail_next(call: DriverCall, times: u32) {
    NEXT.set((times > 0).then_some((call, times)));
}

/// Whether a test wants this call to fail. Without the feature it never does.
#[allow(dead_code)] // Not every backend has every call.
pub(crate) fn fails(call: DriverCall) -> bool {
    #[cfg(feature = "sm-test-failures")]
    match NEXT.get() {
        Some((next, times)) if next == call => {
            fail_next(call, times - 1);
            return true;
        },
        _ => {},
    }
    let _ = call;
    false
}
