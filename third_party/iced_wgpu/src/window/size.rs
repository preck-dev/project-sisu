// Copyright (c) Preck.Dev. Under the licence of this crate (MIT, LICENSE), as the rest of it.

//! How large a window the graphics card can draw (ours, issue #2504 of the browser).
use crate::core::Size;
use crate::graphics::Viewport;

/// The limits to ask of an adapter that offers `card`, the better ones first. Either way the
/// textures may be as large as the card can make them: a window has to fit into one.
#[cfg(not(target_arch = "wasm32"))]
pub fn limits_to_ask(card: &wgpu::Limits) -> [wgpu::Limits; 2] {
    // Iced's own change, commit bad80440c6 (Luca Stefani).
    [
        wgpu::Limits::default().using_resolution(card.clone()),
        wgpu::Limits::downlevel_defaults().using_resolution(card.clone()),
    ]
}

/// The size in which a window of `size` is drawn where no side may be longer than `largest`:
/// its own, or a smaller one of the same shape.
pub fn drawn_size(size: Size<u32>, largest: u32) -> Size<u32> {
    let longest = size.width.max(size.height);

    if longest <= largest {
        return size;
    }

    let shrink = |side: u32| {
        let side = u64::from(side) * u64::from(largest) / u64::from(longest);
        // Not longer than `largest`, so it fits.
        (side as u32).max(1)
    };

    Size::new(shrink(size.width), shrink(size.height))
}

/// What to draw in place of `viewport` where no side may be longer than `largest`: the same
/// content, smaller. `None` if it fits as it is.
pub(crate) fn fitted(viewport: &Viewport, largest: u32) -> Option<Viewport> {
    let size = viewport.physical_size();
    let drawn = drawn_size(size, largest);

    (drawn != size).then(|| {
        let shrink = largest as f32 / size.width.max(size.height) as f32;

        Viewport::with_physical_size(drawn, viewport.scale_factor() * shrink)
    })
}

/// Enlarges a picture of four bytes a pixel, for whoever asked for one of the size `to`.
pub(crate) fn enlarged(
    picture: &[u8],
    from: Size<u32>,
    to: Size<u32>,
) -> Vec<u8> {
    let place = |at: u32, from: u32, to: u32| {
        (u64::from(at) * u64::from(from) / u64::from(to)) as usize
    };
    let row = from.width as usize * 4;
    let mut large =
        Vec::with_capacity(to.width as usize * to.height as usize * 4);

    for y in 0..to.height {
        let line = &picture[place(y, from.height, to.height) * row..][..row];

        for x in 0..to.width {
            let pixel = place(x, from.width, to.width) * 4;
            large.extend_from_slice(&line[pixel..pixel + 4]);
        }
    }

    large
}
