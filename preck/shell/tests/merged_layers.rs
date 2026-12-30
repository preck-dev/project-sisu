// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The GPU renderer merges its layers before it draws them, and nothing may be lost in that
//! (issue #2348). The layers are recorded as the window records them; no graphics device is
//! needed.

use iced_wgpu::core::renderer::Quad;
use iced_wgpu::core::{Background, Color, Point, Rectangle, Size, Transformation};
use iced_wgpu::graphics::Layer as _;
use iced_wgpu::layer::Stack;

const WINDOW: Size = Size::new(800.0, 600.0);

/// A layer with this area, with a box in it or with nothing.
fn layer(stack: &mut Stack, area: Rectangle, with_a_box: bool) {
    stack.push_clip(area);
    if with_a_box {
        let (layer, _) = stack.current_mut();
        layer.draw_quad(
            Quad {
                bounds: area,
                ..Quad::default()
            },
            Background::Color(Color::WHITE),
            Transformation::IDENTITY,
        );
    }
    stack.pop_clip();
}

/// The ground of a page, an empty place of this size, and a card in the place after it: after
/// the merge both boxes are in layers that have the window's area.
fn both_are_drawn_over_an_empty_place_of(empty: Size) {
    let window = Rectangle::with_size(WINDOW);
    let mut stack = Stack::new();
    stack.reset(window);
    layer(&mut stack, window, true);
    layer(&mut stack, Rectangle::new(Point::ORIGIN, empty), false);
    layer(&mut stack, window, true);
    stack.merge();

    let areas: Vec<Rectangle> = stack
        .iter()
        .filter(|layer| !layer.is_empty())
        .map(|layer| layer.bounds())
        .collect();
    assert_eq!(areas, [window, window], "an empty place of {empty:?}");
}

/// The empty places of `app/places.rs` have no size: the card was moved into one and not drawn.
#[test]
fn what_hangs_after_an_empty_place_of_no_size_is_drawn() {
    both_are_drawn_over_an_empty_place_of(Size::ZERO);
}

/// An empty layer that is smaller than the card would have cut it.
#[test]
fn what_hangs_after_a_small_empty_layer_is_not_cut() {
    both_are_drawn_over_an_empty_place_of(Size::new(10.0, 10.0));
}
