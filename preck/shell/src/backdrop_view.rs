// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Shows the drawn background of the new tab page. The picture is drawn once for a size and
//! given to the renderer in tiles: the processor's renderer reads the whole of a picture that it
//! draws any part of, so one picture of the size of the window would make every key press cost
//! as much as a redraw of the whole page (issue #2661). A tile away from what changed is not
//! read.

use std::sync::Arc;

use iced::advanced::image::{Handle, Image, Renderer as _};
use iced::advanced::widget::{Tree, Widget};
use iced::advanced::{Layout, layout, renderer};
use iced::{Element, Length, Rectangle, Renderer, Size, Theme, mouse};

/// The side of a tile, in points of the picture.
const TILE: u32 = 256;

/// A picture in tiles. A copy is cheap and is the same picture.
#[derive(Clone)]
pub struct BackdropPicture {
    width: u32,
    height: u32,
    tiles: Arc<[Tile]>,
}

struct Tile {
    /// Where in the picture it is.
    place: Rectangle<u32>,
    handle: Handle,
}

impl BackdropPicture {
    /// Cuts up opaque RGBA of this size, which is not empty. Each tile reaches one point into
    /// the next, as a guard against a line between them at a scale that is not whole. The
    /// processor's renderer showed no such line without it in the tests.
    pub fn new(width: u32, height: u32, rgba: &[u8]) -> BackdropPicture {
        let mut tiles = Vec::new();
        for y in (0..height).step_by(TILE as usize) {
            for x in (0..width).step_by(TILE as usize) {
                let place = Rectangle {
                    x,
                    y,
                    width: (TILE + 1).min(width - x),
                    height: (TILE + 1).min(height - y),
                };
                let mut points = Vec::with_capacity((place.width * place.height * 4) as usize);
                for row in y..y + place.height {
                    let start = (row as usize * width as usize + x as usize) * 4;
                    points.extend_from_slice(&rgba[start..start + place.width as usize * 4]);
                }
                tiles.push(Tile {
                    place,
                    handle: Handle::from_rgba(place.width, place.height, points),
                });
            }
        }
        BackdropPicture {
            width,
            height,
            tiles: tiles.into(),
        }
    }

    /// Another for each picture that is made.
    pub fn id(&self) -> Option<iced::advanced::image::Id> {
        self.tiles.first().map(|tile| tile.handle.id())
    }

    /// Fills its space with the picture, stretched if the sizes differ.
    pub fn view<'a, M: 'a>(self) -> Element<'a, M> {
        Element::new(Shown(self))
    }
}

struct Shown(BackdropPicture);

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
        let bounds = layout.bounds();
        let (across, down) = (
            bounds.width / self.0.width as f32,
            bounds.height / self.0.height as f32,
        );
        for tile in self.0.tiles.iter() {
            let place = Rectangle {
                x: bounds.x + tile.place.x as f32 * across,
                y: bounds.y + tile.place.y as f32 * down,
                width: tile.place.width as f32 * across,
                height: tile.place.height as f32 * down,
            };
            if place.intersects(viewport) {
                renderer.draw_image(Image::new(tile.handle.clone()), place, *viewport);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::Renderer as _;
    use iced::advanced::renderer::Headless;
    use iced::{Color, Font, Pixels, Point};

    use super::*;

    /// A picture in which each point says where it is.
    fn places(width: u32, height: u32) -> Vec<u8> {
        (0..height)
            .flat_map(|y| {
                (0..width).flat_map(move |x| {
                    // The third byte tells the tiles apart, across and down.
                    [x as u8, y as u8, (x / 256 + y / 256 * 16) as u8, 255]
                })
            })
            .collect()
    }

    /// Draws the picture over a space of this size and gives the points of the screen.
    fn shot(picture: BackdropPicture, size: Size, screen: Size<u32>, scale: f32) -> Vec<u8> {
        let mut renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(16.0));
        renderer.reset(Rectangle::with_size(size));
        let element: Element<'_, ()> = picture.view();
        element.as_widget().draw(
            &Tree::empty(),
            &mut renderer,
            &Theme::Dark,
            &renderer::Style {
                text_color: Color::WHITE,
            },
            Layout::new(&layout::Node::new(size).move_to(Point::ORIGIN)),
            mouse::Cursor::Unavailable,
            &Rectangle::with_size(size),
        );
        renderer.screenshot(screen, scale, Color::BLACK)
    }

    /// While the window is dragged the picture is stretched, and the edges of the tiles fall
    /// between the points of the screen.
    #[test]
    fn a_stretched_picture_shows_no_line_between_its_tiles() {
        for (wide, high) in [(731_u32, 577_u32), (977, 613), (1103, 811), (641, 523)] {
            let picture = BackdropPicture::new(700, 550, &vec![255; 700 * 550 * 4]);
            let size = Size::new(wide as f32, high as f32);
            let points = shot(picture, size, Size::new(wide, high), 1.0);
            for y in 1..high - 1 {
                for x in 1..wide - 1 {
                    let seen = points[((y * wide + x) * 4) as usize];
                    assert!(seen >= 254, "{seen} at {x},{y} of {wide}x{high}");
                }
            }
        }
    }

    #[test]
    fn the_tiles_are_the_picture_and_none_is_large() {
        let (width, height) = (600, 300);
        let picture = BackdropPicture::new(width, height, &places(width, height));
        assert_eq!(picture.tiles.len(), 6);
        let whole = places(width, height);
        for tile in picture.tiles.iter() {
            assert!(tile.place.width <= TILE + 1 && tile.place.height <= TILE + 1);
            let Handle::Rgba { pixels, .. } = &tile.handle else {
                panic!("points");
            };
            for (row, points) in pixels.chunks(tile.place.width as usize * 4).enumerate() {
                let start =
                    ((tile.place.y as usize + row) * width as usize + tile.place.x as usize) * 4;
                assert_eq!(points, &whole[start..start + points.len()]);
            }
        }
    }

    #[test]
    fn the_drawn_tiles_leave_no_gap_and_no_shift_at_any_scale() {
        for scale in [1.0_f32, 1.25, 1.5, 1.75] {
            let (width, height) = (700_u32, 550_u32);
            let picture = BackdropPicture::new(width, height, &places(width, height));
            let size = Size::new(width as f32 / scale, height as f32 / scale);
            let shot = shot(picture, size, Size::new(width, height), scale);
            // The last row and column may be short of one point at a scale that is not whole.
            for y in 0..height - 1 {
                for x in 0..width - 1 {
                    let point = &shot[((y * width + x) * 4) as usize..][..4];
                    let near =
                        |seen: u8, right: u32| seen.wrapping_sub(right as u8).wrapping_add(1) <= 2;
                    assert!(
                        near(point[0], x) && near(point[1], y),
                        "{point:?} at {x},{y}, scale {scale}"
                    );
                }
            }
        }
    }
}
