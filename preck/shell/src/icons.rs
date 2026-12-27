// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The icons of the window's own controls, and the one place where they are drawn
//! (`docs/design/ux/icons.md`, issue #537).
//!
//! The pictures are Lucide's SVG files, kept unchanged in `../icons/` with their licence. A new
//! icon is its file there and its line in the list below. The files are drawn by `resvg`, which
//! the engine already has in the build; Iced's own `svg` feature would bring a second, older
//! copy of it.
//!
//! An icon has no colour of its own: the window draws it in the colour of the text where it
//! stands, so it follows the palette, and the control it is on when that is pointed at, pressed
//! or greyed. Its size is one of `palette.toml`'s `icon_*`.
//!
//! The site button's four shapes must be told apart in one colour (rule SB6 of
//! `docs/design/ux/site-button.md`); the test of section 11.2 (ST2) is at the end of this file.

use resvg::{tiny_skia, usvg};

use crate::site_button::Shape;

macro_rules! icons {
    ($($icon:ident => $name:literal,)*) => {
        /// An icon of the window.
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum Icon {
            $($icon,)*
        }

        impl Icon {
            pub const ALL: &'static [Icon] = &[$(Icon::$icon,)*];

            /// The name that Lucide gives it, which is also the name of its file.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Icon::$icon => $name,)*
                }
            }

            const fn svg(self) -> &'static str {
                match self {
                    $(Icon::$icon => include_str!(concat!("../icons/", $name, ".svg")),)*
                }
            }
        }
    };
}

// One line for each file of `../icons/`.
icons! {
    CloseTab => "x",
    NewTab => "plus",
    NewWindow => "app-window",
    Private => "eye-off",
    Bookmark => "star",
    Menu => "menu",
    Zoom => "zoom-in",
    ZoomOut => "minus",
    Find => "search",
    Blocking => "shield",
    BlockingOff => "shield-off",
    NotSecure => "triangle-exclamation-point",
    Page => "file",
    Back => "arrow-left",
    Forward => "arrow-right",
    Reload => "rotate-cw",
    Stop => "x",
    Bookmarks => "bookmark",
    Settings => "settings",
    History => "rotate-ccw-clock",
    Downloads => "download",
    Failed => "circle-exclamation-point",
    Camera => "video",
    Minimise => "minus",
    Maximise => "square",
    General => "sliders-horizontal",
    Search => "search",
    Appearance => "palette",
    Keyboard => "keyboard",
    Accessibility => "person-wheelchair-mobility",
    About => "info",
    Filter => "funnel",
    Opens => "chevron-right",
    OpensDown => "chevron-down",
    Tick => "check",
    More => "ellipsis",
    Site => "globe",
    OpenOutside => "external-link",
    Delete => "trash",
    Location => "map-pin",
    Microphone => "mic",
    Notifications => "bell",
    Clipboard => "clipboard",
    Folder => "folder",
    NewFolder => "folder-plus",
    Upload => "upload",
    Pause => "pause",
    OpenFolder => "folder-open",
    TextFile => "file-text",
    Archive => "archive",
    PreviousMatch => "chevron-up",
    NextMatch => "chevron-down",
    CloseFind => "x",
}

impl From<Shape> for Icon {
    /// The icon of each of the site button's four shapes (section 3.1 of the specification).
    fn from(shape: Shape) -> Icon {
        match shape {
            Shape::Shield => Icon::Blocking,
            Shape::ShieldStruck => Icon::BlockingOff,
            Shape::Warning => Icon::NotSecure,
            Shape::Page => Icon::Page,
        }
    }
}

/// How much of each pixel of a picture `side` pixels on a side the icon covers, from 0 (none) to
/// 255 (all), row by row from the top. `filled` also colours what the lines enclose (the star of
/// a page that is kept).
pub fn coverage(icon: Icon, filled: bool, side: u32) -> Vec<u8> {
    let source = if filled {
        icon.svg()
            .replacen("fill=\"none\"", "fill=\"currentColor\"", 1)
    } else {
        icon.svg().to_owned()
    };
    let tree = usvg::Tree::from_str(
        &source,
        &usvg::Options::default(),
        &usvg::Resolvers::default(),
    )
    .expect("the tests read every icon");
    let side = side.max(1);
    let mut picture = tiny_skia::Pixmap::new(side, side).expect("an icon is small and not empty");
    let size = tree.size();
    let scale =
        tiny_skia::Transform::from_scale(side as f32 / size.width(), side as f32 / size.height());
    resvg::render(&tree, scale, &mut picture.as_mut());
    // Drawn in black (`currentColor` with no colour given): only how much is covered counts.
    picture.pixels().iter().map(|pixel| pixel.alpha()).collect()
}

/// The icon as RGBA pixels in one colour, for the window to draw. `colour` is red, green, blue
/// and how much of it is opaque.
pub fn rgba(icon: Icon, filled: bool, side: u32, colour: [u8; 4]) -> Vec<u8> {
    let [red, green, blue, opaque] = colour;
    coverage(icon, filled, side)
        .into_iter()
        .flat_map(|covered| {
            let alpha = (u16::from(covered) * u16::from(opaque) / 255) as u8;
            [red, green, blue, alpha]
        })
        .collect()
}

#[cfg(feature = "window")]
pub use widget::Picture;

#[cfg(feature = "window")]
mod widget {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use iced::advanced::image::{self, Handle, Image};
    use iced::advanced::widget::Tree;
    use iced::advanced::{Layout, Widget, layout, mouse, renderer};
    use iced::{Element, Length, Rectangle, Size, Theme};

    use super::{Icon, rgba};

    /// What a picture is made from.
    type Key = (Icon, bool, u32, [u8; 4]);

    thread_local! {
        /// The pictures made so far. Iced keeps what it has drawn by the handle, so the same
        /// picture must be the same handle every time. There are only as many as there are
        /// icons, sizes and colours.
        static PICTURES: RefCell<HashMap<Key, Handle>> = RefCell::default();
    }

    /// An icon as a widget. It takes no name and no press: those are its control's.
    #[derive(Clone, Copy, Debug)]
    pub struct Picture {
        icon: Icon,
        filled: bool,
        /// The side in physical pixels.
        side: u32,
        /// The same in logical pixels, so that each pixel of the picture is one of the screen's.
        logical: f32,
        /// The physical pixels to one logical pixel.
        scale: f32,
    }

    impl Picture {
        /// The icon with a side of `size` logical pixels, on a window with `scale` physical
        /// pixels to one logical pixel.
        pub fn new(icon: Icon, size: f32, scale: f32) -> Picture {
            let scale = scale.max(1.0);
            let side = (size * scale).round() as u32;
            Picture {
                icon,
                filled: false,
                side,
                logical: side as f32 / scale,
                scale,
            }
        }

        pub fn filled(self, filled: bool) -> Picture {
            Picture { filled, ..self }
        }
    }

    /// `bounds` with its corner moved to a whole physical pixel, its size as it is. An icon is
    /// often centred on half a pixel, where the GPU renderer would filter it into a blur.
    fn on_pixels(bounds: Rectangle, scale: f32) -> Rectangle {
        // Down, as the software renderer cuts it. A hundredth of a pixel to spare, both ways:
        // a corner worked out in f32 can fall a hair short of its pixel.
        let whole = |edge: f32| ((edge * scale + 0.01).floor() + 0.01) / scale;
        Rectangle {
            x: whole(bounds.x),
            y: whole(bounds.y),
            ..bounds
        }
    }

    impl<M, R> Widget<M, Theme, R> for Picture
    where
        R: image::Renderer<Handle = Handle>,
    {
        fn size(&self) -> Size<Length> {
            Size::new(Length::Fixed(self.logical), Length::Fixed(self.logical))
        }

        fn layout(
            &mut self,
            _tree: &mut Tree,
            _renderer: &R,
            limits: &layout::Limits,
        ) -> layout::Node {
            layout::atomic(limits, self.logical, self.logical)
        }

        fn draw(
            &self,
            _tree: &Tree,
            renderer: &mut R,
            _theme: &Theme,
            style: &renderer::Style,
            layout: Layout<'_>,
            _cursor: mouse::Cursor,
            viewport: &Rectangle,
        ) {
            let bounds = on_pixels(layout.bounds(), self.scale);
            let Some(clip) = bounds.intersection(viewport) else {
                return;
            };
            let key = (
                self.icon,
                self.filled,
                self.side,
                style.text_color.into_rgba8(),
            );
            let handle = PICTURES.with_borrow_mut(|pictures| {
                pictures
                    .entry(key)
                    .or_insert_with(|| {
                        let (icon, filled, side, colour) = key;
                        Handle::from_rgba(side, side, rgba(icon, filled, side, colour))
                    })
                    .clone()
            });
            renderer.draw_image(Image::new(handle).snap(true), bounds, clip);
        }
    }

    impl<'a, M: 'a> From<Picture> for Element<'a, M> {
        fn from(picture: Picture) -> Element<'a, M> {
            Element::new(picture)
        }
    }

    #[cfg(test)]
    mod tests {
        use iced::{Background, Point, Transformation};

        use super::*;

        /// Remembers how each picture was drawn: the picture, its place and its clip.
        #[derive(Default)]
        struct Drawn(Vec<(Image<Handle>, Rectangle, Rectangle)>);

        impl renderer::Renderer for Drawn {
            fn start_layer(&mut self, _bounds: Rectangle) {}
            fn end_layer(&mut self) {}
            fn start_transformation(&mut self, _transformation: Transformation) {}
            fn end_transformation(&mut self) {}
            fn fill_quad(&mut self, _quad: renderer::Quad, _background: impl Into<Background>) {}
            fn reset(&mut self, _new_bounds: Rectangle) {}
            fn allocate_image(
                &mut self,
                _handle: &Handle,
                _callback: impl FnOnce(Result<image::Allocation, image::Error>) + Send + 'static,
            ) {
            }
        }

        impl image::Renderer for Drawn {
            type Handle = Handle;

            fn load_image(&self, _handle: &Handle) -> Result<image::Allocation, image::Error> {
                Err(image::Error::Unsupported)
            }
            fn measure_image(&self, _handle: &Handle) -> Option<Size<u32>> {
                None
            }
            fn draw_image(&mut self, image: Image<Handle>, bounds: Rectangle, clip: Rectangle) {
                self.0.push((image, bounds, clip));
            }
        }

        /// An icon that is laid out between two pixels is drawn on whole ones, each pixel of
        /// its picture on one of the screen's: else the GPU renderer blurs it (issue #1221).
        #[test]
        fn an_icon_at_half_a_pixel_is_drawn_on_whole_pixels() {
            for scale in [1.0_f32, 1.5, 2.0] {
                for side in [24_u32, 27] {
                    for pixel in 0..200_u32 {
                        let case = format!("{scale} {side} {pixel}");
                        let picture = Picture::new(Icon::Back, side as f32 / scale, scale);
                        let corner = (pixel as f32 + 0.5) / scale;
                        let size = Size::new(picture.logical, picture.logical);
                        let node = layout::Node::new(size).move_to(Point::new(corner, corner));
                        let mut drawn = Drawn::default();
                        Widget::<(), Theme, Drawn>::draw(
                            &picture,
                            &Tree::empty(),
                            &mut drawn,
                            &Theme::Light,
                            &renderer::Style::default(),
                            Layout::new(&node),
                            mouse::Cursor::Unavailable,
                            &Rectangle::with_size(Size::new(1000.0, 1000.0)),
                        );

                        let [(image, bounds, clip)] = &drawn.0[..] else {
                            panic!("{case}");
                        };
                        assert!(image.snap, "{case}");
                        for (one, other) in [
                            (clip.x, bounds.x),
                            (clip.y, bounds.y),
                            (clip.width, bounds.width),
                            (clip.height, bounds.height),
                        ] {
                            assert!((one - other).abs() < 0.001, "{case} {one} {other}");
                        }
                        for edge in [bounds.x, bounds.y] {
                            let off = edge * scale - pixel as f32;
                            assert!(off.abs() < 0.02, "{case} {off}");
                            // As the software renderer works out the pixel.
                            let cut = (edge / (bounds.width / side as f32)) as u32;
                            assert_eq!(cut, pixel, "{case}");
                        }
                        for length in [bounds.width, bounds.height] {
                            assert!((length * scale - side as f32).abs() < 0.001, "{case}");
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::{self, Colours, Role, Scheme, System, Variant};

    /// The scalings that section 11.2 asks for.
    const SCALES: [f32; 3] = [1.0, 1.5, 2.0];

    fn side(size: f32, scale: f32) -> u32 {
        (size * scale).round() as u32
    }

    /// A shield for a page that is not secure, or a page's sheet, would tell a person something
    /// untrue: each shape has the icon that the specification gives it.
    #[test]
    fn each_shape_of_the_site_button_has_its_own_icon() {
        let names: Vec<&str> = Shape::ALL
            .iter()
            .map(|shape| Icon::from(*shape).name())
            .collect();
        assert_eq!(
            names,
            ["shield", "shield-off", "triangle-exclamation-point", "file"]
        );
    }

    #[test]
    fn every_icon_draws_something_and_takes_its_colour() {
        for &icon in Icon::ALL {
            let picture = rgba(icon, false, 24, [10, 20, 30, 255]);
            assert_eq!(picture.len(), 24 * 24 * 4);
            assert!(picture.chunks(4).all(|pixel| pixel[..3] == [10, 20, 30]));
            assert!(
                picture.chunks(4).any(|pixel| pixel[3] == 255),
                "{} draws nothing",
                icon.name()
            );
        }
    }

    #[test]
    fn a_colour_that_is_not_opaque_stays_so() {
        let picture = rgba(Icon::NewTab, false, 24, [0, 0, 0, 100]);
        assert_eq!(picture.chunks(4).map(|pixel| pixel[3]).max(), Some(100));
    }

    #[test]
    fn a_filled_star_is_covered_in_the_middle_and_an_outline_is_not() {
        let middle = (12 * 24 + 12) as usize;
        assert_eq!(coverage(Icon::Bookmark, false, 24)[middle], 0);
        assert_eq!(coverage(Icon::Bookmark, true, 24)[middle], 255);
    }

    fn luminance(colour: [u8; 4]) -> f32 {
        let channel = |value: u8| {
            let value = f32::from(value) / 255.0;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(colour[0]) + 0.7152 * channel(colour[1]) + 0.0722 * channel(colour[2])
    }

    /// The test of section 11.2: draw the shape in the colour of the button's text on the
    /// button's face, and reduce the picture to two values, drawn or not drawn.
    fn two_values(shape: Shape, size: u32, scheme: Scheme, variant: Variant) -> Vec<bool> {
        let colours = Colours::new(scheme, variant, &System::default());
        let (light, dark) = (
            luminance(colours.get(Role::Text)),
            luminance(colours.get(Role::Button)),
        );
        coverage(shape.into(), false, size)
            .into_iter()
            .map(|alpha| {
                // The pixel as it is on screen: the text's colour over the button's face.
                let share = f32::from(alpha) / 255.0;
                let shown = light * share + dark * (1.0 - share);
                (shown - dark).abs() * 2.0 >= (light - dark).abs()
            })
            .collect()
    }

    #[test]
    fn the_four_shapes_differ_without_colour() {
        for (scheme, variant) in Scheme::ALL
            .into_iter()
            .flat_map(|scheme| Variant::ALL.map(|variant| (scheme, variant)))
        {
            for scale in SCALES {
                let size = side(look::ICON_SITE, scale);
                let pictures: Vec<(Shape, Vec<bool>)> = Shape::ALL
                    .iter()
                    .map(|shape| (*shape, two_values(*shape, size, scheme, variant)))
                    .collect();
                for (shape, picture) in &pictures {
                    assert!(
                        picture.iter().any(|drawn| *drawn),
                        "{shape:?} draws nothing in {scheme:?} {variant:?} at {scale}"
                    );
                }
                for (index, (one, first)) in pictures.iter().enumerate() {
                    for (other, second) in &pictures[index + 1..] {
                        let differ = first.iter().zip(second).filter(|(a, b)| a != b).count();
                        let smaller = first
                            .iter()
                            .filter(|drawn| **drawn)
                            .count()
                            .min(second.iter().filter(|drawn| **drawn).count());
                        // A fifth of the pixels drawn in the smaller of the two.
                        assert!(
                            differ * 5 >= smaller,
                            "{one:?} and {other:?} differ in {differ} pixels, and the smaller draws \
                             {smaller}, in {scheme:?} {variant:?} at {scale}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_shield_has_nothing_inside_it() {
        // No padlock and no tick (rule SB7): the middle of the shield is not drawn.
        let size = 40;
        let picture = coverage(Shape::Shield.into(), false, size);
        let middle = (size * 4 / 10..size * 6 / 10)
            .flat_map(|row| (size * 4 / 10..size * 6 / 10).map(move |column| (row, column)));
        for (row, column) in middle {
            assert_eq!(picture[(row * size + column) as usize], 0);
        }
    }

    /// Lucide's licence asks that its notice goes with every copy: the page of licences holds
    /// each line of the file that is kept with the icons.
    #[test]
    fn the_licence_of_the_icons_is_on_the_page_of_licences() {
        let licence = include_str!("../icons/LICENSE");
        for line in licence.lines().filter(|line| !line.trim().is_empty()) {
            assert!(
                crate::licences::PAGE.contains(line.trim()),
                "LICENCES.html lacks: {line}"
            );
        }
    }
}
