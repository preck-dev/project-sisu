// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Shows the drawn background of the new tab page. Where the processor draws the window, the
//! page is filled with one plain colour of the chosen background: drawing the picture there
//! made a new tab and typing an address slower than without it (issue #2661).
//!
//! Where a graphics card draws, the picture is drawn once for a size, when it is first shown,
//! and given to the renderer in strips, as wide as the picture. Where the processor draws, it is
//! never made.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use iced::advanced::image::{Handle, Image, Renderer as _};
use iced::advanced::widget::{Tree, Widget};
use iced::advanced::{Layout, Renderer as _, layout, renderer};
use iced::{Color, Element, Length, Rectangle, Renderer, Size, Theme, mouse};

use crate::drawing::{Drawer, Draws as _};

/// The height of a strip, in points of the picture.
const STRIP: u32 = 64;

/// A picture in strips. A copy is cheap and is the same picture.
#[derive(Clone)]
pub struct BackdropPicture {
    /// Another for each picture.
    number: u64,
    height: u32,
    /// Made when a graphics card first draws them.
    strips: Arc<Strips>,
    /// What the processor fills the picture's space with.
    plain: Color,
}

type Strips = LazyLock<Vec<Strip>, Box<dyn FnOnce() -> Vec<Strip> + Send>>;

struct Strip {
    /// The first row of the picture that it holds, and how many.
    top: u32,
    rows: u32,
    handle: Handle,
}

impl BackdropPicture {
    /// A picture of this size, which is not empty, whose opaque RGBA `rgba` draws. It is not
    /// called before a graphics card shows the picture. `plain` is the colour in its place.
    pub fn new(
        width: u32,
        height: u32,
        rgba: impl FnOnce() -> Vec<u8> + Send + 'static,
        plain: [u8; 3],
    ) -> BackdropPicture {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let strips: Box<dyn FnOnce() -> Vec<Strip> + Send> =
            Box::new(move || cut(width, height, &rgba()));
        BackdropPicture {
            number: MADE.fetch_add(1, Ordering::Relaxed),
            height,
            strips: Arc::new(LazyLock::new(strips)),
            plain: Color::from_rgb8(plain[0], plain[1], plain[2]),
        }
    }

    /// Another for each picture that is made.
    pub fn id(&self) -> u64 {
        self.number
    }

    /// Fills its space with the picture, stretched if the sizes differ.
    pub fn view<'a, M: 'a>(self) -> Element<'a, M> {
        Element::new(Shown(self))
    }
}

/// Cuts up the picture. Each strip reaches one point into the next, so that no line shows where
/// a strip's place is cut to a whole point, which at a scale that is not whole can be one point
/// early.
fn cut(width: u32, height: u32, rgba: &[u8]) -> Vec<Strip> {
    let line = width as usize * 4;
    (0..height)
        .step_by(STRIP as usize)
        .map(|top| {
            let rows = (STRIP + 1).min(height - top);
            let points = rgba[top as usize * line..(top + rows) as usize * line].to_vec();
            Strip {
                top,
                rows,
                handle: Handle::from_rgba(width, rows, points),
            }
        })
        .collect()
}

struct Shown(BackdropPicture);

impl Shown {
    /// Fills `bounds` as this kind of renderer is to.
    fn fill(
        &self,
        drawer: Drawer,
        renderer: &mut Renderer,
        bounds: Rectangle,
        viewport: &Rectangle,
    ) {
        if drawer == Drawer::Processor {
            let quad = renderer::Quad {
                bounds,
                ..renderer::Quad::default()
            };
            renderer.fill_quad(quad, self.0.plain);
            return;
        }
        let down = bounds.height / self.0.height as f32;
        for strip in self.0.strips.iter() {
            let place = Rectangle {
                y: bounds.y + strip.top as f32 * down,
                height: strip.rows as f32 * down,
                ..bounds
            };
            if place.intersects(viewport) {
                // Snapped to the screen's points, as Iced's `image` widget draws.
                let image = Image::new(strip.handle.clone()).snap(true);
                renderer.draw_image(image, place, *viewport);
            }
        }
    }
}

impl<M> Widget<M, Theme, Renderer> for Shown {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.fill(renderer.drawer(), renderer, layout.bounds(), viewport);
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::renderer::Headless;
    use iced::{Font, Pixels, Point};
    use iced_tiny_skia::graphics::{Layer as _, damage};

    use super::*;

    /// How far under the window's top the page is, with the tabs and the toolbar.
    const TOP: f32 = 88.0;

    /// A picture in which each point says where it is.
    fn places(width: u32, height: u32) -> Vec<u8> {
        (0..height)
            .flat_map(|y| {
                (0..width).flat_map(move |x| {
                    // The third byte tells the strips apart.
                    [x as u8, y as u8, (y / 256 * 16 + x / 256) as u8, 255]
                })
            })
            .collect()
    }

    const PLAIN: [u8; 3] = [1, 2, 3];

    /// A renderer that has drawn the picture's strips over a space of this size, this far
    /// down, as for a graphics card. The processor's renderer stands in for the card's, which
    /// a test has none of.
    fn drawn(picture: BackdropPicture, size: Size, top: f32) -> Renderer {
        let mut renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(16.0));
        let window = Rectangle::with_size(Size::new(size.width, size.height + top));
        renderer.reset(window);
        let bounds = Rectangle::new(Point::new(0.0, top), size);
        Shown(picture).fill(Drawer::Card, &mut renderer, bounds, &window);
        renderer
    }

    #[test]
    fn the_processor_is_given_the_plain_colour_and_no_picture() {
        let size = Size::new(300.0, 200.0);
        let window = Rectangle::with_size(size);
        let mut renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(16.0));
        renderer.reset(window);
        let never = || panic!("the processor made the picture");
        let picture = BackdropPicture::new(300, 200, never, [10, 20, 30]);
        let element: Element<'_, ()> = picture.view();
        element.as_widget().draw(
            &Tree::empty(),
            &mut renderer,
            &Theme::Dark,
            &renderer::Style {
                text_color: Color::WHITE,
            },
            Layout::new(&layout::Node::new(size)),
            mouse::Cursor::Unavailable,
            &window,
        );
        let iced_renderer::fallback::Renderer::Secondary(inner) = &mut renderer else {
            panic!("the processor");
        };
        assert!(inner.layers().iter().all(|layer| layer.images.is_empty()));
        let shot = renderer.screenshot(Size::new(300, 200), 1.0, Color::BLACK);
        assert!(shot.chunks(4).all(|point| point == [10, 20, 30, 255]));
    }

    #[test]
    fn a_stretched_picture_shows_no_line_between_its_strips() {
        for scale in [1.0_f32, 1.25, 1.5, 1.75] {
            for top in [0.0, TOP] {
                for (wide, high) in [(731_u32, 577_u32), (977, 613), (1103, 811), (641, 523)] {
                    let picture =
                        BackdropPicture::new(700, 550, || vec![255; 700 * 550 * 4], PLAIN);
                    let size = Size::new(wide as f32 / scale, high as f32 / scale);
                    let above = (top * scale) as u32;
                    let points = drawn(picture, size, top).screenshot(
                        Size::new(wide, above + high),
                        scale,
                        Color::BLACK,
                    );
                    for y in above + 1..above + high - 1 {
                        for x in 1..wide - 1 {
                            let seen = points[((y * wide + x) * 4) as usize];
                            assert!(
                                seen >= 254,
                                "{seen} at {x},{y} of {wide}x{high}, scale {scale}, top {top}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_strips_are_the_picture_and_none_is_high() {
        let (width, height) = (600, 300);
        let picture = BackdropPicture::new(width, height, move || places(width, height), PLAIN);
        assert_eq!(picture.strips.len(), 5);
        let whole = places(width, height);
        for strip in picture.strips.iter() {
            assert!(strip.rows <= STRIP + 1);
            let Handle::Rgba { pixels, .. } = &strip.handle else {
                panic!("points");
            };
            let start = (strip.top * width * 4) as usize;
            assert_eq!(pixels[..], whole[start..start + pixels.len()]);
        }
    }

    #[test]
    fn the_drawn_strips_leave_no_gap_and_no_shift_at_any_scale() {
        for scale in [1.0_f32, 1.25, 1.5, 1.75] {
            for top in [0.0, TOP] {
                let (width, height) = (700_u32, 550_u32);
                let picture =
                    BackdropPicture::new(width, height, move || places(width, height), PLAIN);
                let size = Size::new(width as f32 / scale, height as f32 / scale);
                let above = (top * scale) as u32;
                let shot = drawn(picture, size, top).screenshot(
                    Size::new(width, above + height),
                    scale,
                    Color::BLACK,
                );
                // The last row and column may be short of one point at a scale that is not
                // whole.
                for y in 0..height - 1 {
                    for x in 0..width - 1 {
                        let point = &shot[(((above + y) * width + x) * 4) as usize..][..4];
                        let near = |seen: u8, right: u32| {
                            seen.wrapping_sub(right as u8).wrapping_add(1) <= 2
                        };
                        assert!(
                            near(point[0], x) && near(point[1], y),
                            "{point:?} at {x},{y}, scale {scale}, top {top}"
                        );
                    }
                }
            }
        }
    }

    /// Ctrl+T, a switch of tabs, another background or a new size changes every strip.
    #[test]
    fn a_change_of_the_picture_is_one_area_to_redraw() {
        for (width, height) in [(1280_u32, 710_u32), (1920, 990), (2560, 1350)] {
            let size = Size::new(width as f32, height as f32);
            let window = Rectangle::with_size(Size::new(size.width, size.height + TOP));
            let layers = || {
                let picture = BackdropPicture::new(
                    width,
                    height,
                    move || vec![255; (width * height * 4) as usize],
                    PLAIN,
                );
                let mut renderer = drawn(picture, size, TOP);
                let iced_renderer::fallback::Renderer::Secondary(inner) = &mut renderer else {
                    panic!("the processor");
                };
                inner.layers().to_vec()
            };
            let (before, now) = (layers(), layers());
            let areas = damage::group(
                damage::diff(
                    &before,
                    &now,
                    |layer| vec![layer.bounds()],
                    iced_tiny_skia::Layer::damage,
                ),
                window,
            );
            assert_eq!(areas.len(), 1, "{width}x{height}: {areas:?}");
        }
    }
}
