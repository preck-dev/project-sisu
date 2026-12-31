// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A window that is larger than the graphics card's largest texture (issue #2504,
//! `third_party/iced_wgpu/src/window/size.rs`).

use iced::Size;
use iced_wgpu::wgpu::Limits;
use iced_wgpu::{drawn_size, limits_to_ask};

/// A card that can do no more than `rest`, but has textures of this size.
fn card(largest: u32, rest: Limits) -> Limits {
    Limits {
        max_texture_dimension_1d: largest,
        max_texture_dimension_2d: largest,
        ..rest
    }
}

#[test]
fn the_window_asks_for_the_cards_own_limit() {
    for (largest, rest) in [
        (2048, Limits::downlevel_defaults()),
        (4096, Limits::downlevel_defaults()),
        (16384, Limits::downlevel_defaults()),
        (16384, Limits::default()),
    ] {
        let card = card(largest, rest);
        let taken = limits_to_ask(&card)
            .into_iter()
            .find(|limits| limits.check_limits(&card))
            .unwrap_or_else(|| panic!("a card of {largest} is asked for more than it has"));
        assert_eq!(taken.max_texture_dimension_2d, largest);
    }
}

#[test]
fn a_window_that_fits_is_drawn_as_it_is() {
    for largest in [2048, 4096, 16384] {
        for size in [
            Size::new(1, 1),
            Size::new(largest, largest),
            Size::new(largest, 1),
            Size::new(1280, 800),
        ] {
            assert_eq!(drawn_size(size, largest), size);
        }
    }
}

#[test]
fn a_window_that_is_too_large_is_drawn_smaller_in_its_shape() {
    for (size, largest, drawn) in [
        (Size::new(2560, 1440), 2048, Size::new(2048, 1152)),
        (Size::new(1440, 2560), 2048, Size::new(1152, 2048)),
        (Size::new(7680, 4320), 4096, Size::new(4096, 2304)),
        (Size::new(32768, 2160), 16384, Size::new(16384, 1080)),
        // No side is drawn with no pixels.
        (Size::new(16385, 1), 16384, Size::new(16384, 1)),
        (
            Size::new(u32::MAX, u32::MAX),
            16384,
            Size::new(16384, 16384),
        ),
    ] {
        assert_eq!(drawn_size(size, largest), drawn, "{size:?} on {largest}");
    }
}

/// On Direct3D 12's software adapter, with a device that is given textures of 2048 pixels.
#[cfg(windows)]
mod on_a_device {
    use iced::{Color, Point, Rectangle};
    use iced_wgpu::core::Renderer as _;
    use iced_wgpu::core::renderer::Quad;
    use iced_wgpu::graphics::{Shell, Viewport};
    use iced_wgpu::primitive::{self, Renderer as _};
    use iced_wgpu::{Engine, Renderer, wgpu};

    use super::*;

    const LARGEST: u32 = 2048;
    const SCALE: f32 = 1.25;

    /// Stands for the page's picture: the renderer sets its area on the card, and it draws
    /// nothing.
    #[derive(Debug)]
    struct Page;

    struct Nothing;

    impl primitive::Pipeline for Nothing {
        fn new(_: &wgpu::Device, _: &wgpu::Queue, _: wgpu::TextureFormat) -> Nothing {
            Nothing
        }
    }

    impl primitive::Primitive for Page {
        type Pipeline = Nothing;

        fn prepare(
            &self,
            _: &mut Nothing,
            _: &wgpu::Device,
            _: &wgpu::Queue,
            _: &Rectangle,
            _: &Viewport,
        ) {
        }

        fn draw(&self, _: &Nothing, _: &mut wgpu::RenderPass<'_>) -> bool {
            true
        }
    }

    fn renderer() -> Renderer {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..Default::default()
        });
        iced::futures::executor::block_on(async {
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    force_fallback_adapter: true,
                    ..Default::default()
                })
                .await
                .expect("Direct3D 12's software adapter");
            let [required_limits, _] = limits_to_ask(&card(LARGEST, adapter.limits()));
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    required_limits,
                    ..Default::default()
                })
                .await
                .expect("a device");
            assert_eq!(device.limits().max_texture_dimension_2d, LARGEST);
            let format = wgpu::TextureFormat::Bgra8Unorm;
            let engine = Engine::new(&adapter, device, queue, format, None, Shell::headless());
            Renderer::new(engine, iced::Font::DEFAULT, iced::Pixels(16.0))
        })
    }

    /// The left half red and the right half blue, with the page's place over all of it.
    fn picture_of(renderer: &mut Renderer, width: u32, height: u32) -> Vec<u8> {
        let viewport = Viewport::with_physical_size(Size::new(width, height), SCALE);
        let window = Rectangle::with_size(viewport.logical_size());
        let half = Size::new(window.width / 2.0, window.height);
        renderer.reset(window);
        for (x, colour) in [
            (0.0, Color::from_rgb8(255, 0, 0)),
            (half.width, Color::from_rgb8(0, 0, 255)),
        ] {
            renderer.fill_quad(
                Quad {
                    bounds: Rectangle::new(Point::new(x, 0.0), half),
                    ..Quad::default()
                },
                colour,
            );
        }
        renderer.draw_primitive(window, Page);
        renderer.screenshot(&viewport, Color::BLACK)
    }

    /// Whether the window's own width, worked out as the renderer does it, is a hair longer
    /// than the card allows.
    fn is_rounded_up(width: u32) -> bool {
        let logical = width as f32 / SCALE;
        logical * (SCALE * (LARGEST as f32 / width as f32)) > LARGEST as f32
    }

    #[test]
    fn a_window_larger_than_the_card_allows_is_drawn() {
        let mut renderer = renderer();
        let rounded_up = (LARGEST + 1..2 * LARGEST)
            .find(|width| is_rounded_up(*width))
            .expect("a width that is rounded up");
        for (width, height) in [(1000, 40), (3000, 40), (rounded_up, 40), (64, 3000)] {
            let picture = picture_of(&mut renderer, width, height);
            assert_eq!(picture.len(), width as usize * height as usize * 4);
            let at = |x: u32, y: u32| {
                let start = (y as usize * width as usize + x as usize) * 4;
                &picture[start..start + 4]
            };
            for y in [2, height / 2, height - 3] {
                // Near the middle too: content that is cut off instead of drawn smaller has
                // its middle elsewhere.
                for x in [width / 4, width / 2 - width / 16] {
                    assert_eq!(at(x, y), [255, 0, 0, 255], "{x} of {width} x {height}");
                }
                for x in [width / 2 + width / 16, width * 3 / 4] {
                    assert_eq!(at(x, y), [0, 0, 255, 255], "{x} of {width} x {height}");
                }
            }
            // Drawn to the last column.
            assert_eq!(at(width - 3, height / 2), [0, 0, 255, 255]);
        }
    }
}
