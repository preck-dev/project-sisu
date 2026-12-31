// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How large the engine draws a page (issue #2504). The page's picture has to fit into one
//! texture of whatever draws it. The room for the page can be larger than that: the page is then
//! drawn smaller, in the same shape and with a smaller scale, so that it is laid out as before,
//! and the window stretches the picture over the room. The window goes on naming places in its own
//! pixels, and [`super::Engine`] turns them into the picture's.

use dpi::PhysicalSize;
use iced::Size;
use servo::{RenderingContext, SoftwareRenderingContext};

/// Every context has textures of this size: OpenGL ES 3.0 promises it.
pub(super) const ALWAYS: u32 = 2048;

const GL_MAX_TEXTURE_SIZE: u32 = 0x0D33;
const GL_MAX_RENDERBUFFER_SIZE: u32 = 0x84E8;

/// What is drawn for a room of some size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Drawn {
    pub size: PhysicalSize<u32>,
    /// Pixels of the picture to one pixel of the window: 1, or less for a room too large.
    pub shrink: f32,
}

impl Drawn {
    /// For `room`, where no side of the picture may be longer than `largest`.
    pub fn within(room: PhysicalSize<u32>, largest: u32) -> Drawn {
        let room = Size::new(room.width.max(1), room.height.max(1));
        let size = iced_wgpu::drawn_size(room, largest);
        Drawn {
            size: PhysicalSize::new(size.width, size.height),
            shrink: if size == room {
                1.0
            } else {
                largest as f32 / room.width.max(room.height) as f32
            },
        }
    }
}

/// The longest side of a picture that `context`, which is current, can draw.
pub(super) fn largest_of(context: &SoftwareRenderingContext) -> u32 {
    let gl = context.gleam_gl_api();
    let ask = |name| {
        let mut answer = [0];
        // SAFETY: the context is current, and the answer to either name is one integer.
        unsafe { gl.get_integer_v(name, &mut answer) };
        u32::try_from(answer[0]).unwrap_or(0)
    };
    // The picture's depth is in a renderbuffer.
    ask(GL_MAX_TEXTURE_SIZE)
        .min(ask(GL_MAX_RENDERBUFFER_SIZE))
        .max(ALWAYS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_fits_is_drawn_as_it_is() {
        for (width, height) in [(1, 1), (1280, 800), (16384, 16384)] {
            let room = PhysicalSize::new(width, height);
            let drawn = Drawn::within(room, 16384);
            assert_eq!((drawn.size, drawn.shrink), (room, 1.0));
        }
        // A minimised window's page has a pixel all the same.
        let drawn = Drawn::within(PhysicalSize::new(0, 0), 2048);
        assert_eq!((drawn.size, drawn.shrink), (PhysicalSize::new(1, 1), 1.0));
    }

    #[test]
    fn a_page_that_is_too_large_is_drawn_smaller_and_laid_out_the_same() {
        for (width, height, largest) in [
            (18000, 1200, 16384),
            (1200, 18000, 16384),
            (2560, 1440, 2048),
            (40000, 100, 16384),
        ] {
            let drawn = Drawn::within(PhysicalSize::new(width, height), largest);
            assert_eq!(drawn.size.width.max(drawn.size.height), largest);
            assert!(drawn.shrink < 1.0);
            // The page's own pixels: the picture's by the scale. Less than one of the picture's
            // is lost where a side does not come out whole.
            for (room, side) in [(width, drawn.size.width), (height, drawn.size.height)] {
                let lost = room as f32 * drawn.shrink - side as f32;
                assert!(
                    (-0.01..1.0).contains(&lost),
                    "{width} x {height}: {drawn:?}"
                );
            }
        }
    }
}
