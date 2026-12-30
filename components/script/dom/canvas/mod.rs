/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#[cfg(feature = "testbinding")]
use std::cell::Cell;

use servo_base::generic_channel::SendResult;

#[cfg(feature = "testbinding")]
thread_local!(static CUT_OFF: Cell<bool> = const { Cell::new(false) });

/// For a test: from now on every send of this script thread to the canvas and WebGL threads is
/// refused, so that nothing it asks them is answered.
#[cfg(feature = "testbinding")]
pub(crate) fn cut_off_drawing_threads() {
    CUT_OFF.set(true);
}

/// The sends with which a script makes or resizes a WebGL context, draws and reads back go
/// through here. A refused send drops the message, and with it the sender of an answer, so the
/// wait for the answer ends. The others (`SwapBuffers`, restore, remove, the image key,
/// `GetContextAttributes`, the 2D `Destroy`) are sent directly and take a refusal there.
pub(crate) fn send_to_drawing_thread(send: impl FnOnce() -> SendResult) -> SendResult {
    #[cfg(feature = "testbinding")]
    if CUT_OFF.get() {
        return Err(servo_base::generic_channel::SendError::Disconnected);
    }
    send()
}

#[path = "2d/mod.rs"]
mod canvas2d;
pub(crate) use canvas2d::*;
pub(crate) mod canvas_context;
pub(crate) mod imagebitmap;
pub(crate) mod imagebitmaprenderingcontext;
pub(crate) mod imagedata;
pub(crate) mod offscreencanvas;
