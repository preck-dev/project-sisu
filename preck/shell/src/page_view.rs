// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The widget that shows the page and tells the program what happens over it.
//!
//! It draws the latest picture of the page (an image the engine made) over all of the space it is
//! given. It reports three things as messages: the size it was given (so that the engine can make
//! the page that size), the pointer moving, pressing and releasing over it, and the wheel turning
//! over it.

use iced::advanced::image::{self, Handle};
use iced::advanced::input_method::{InputMethod, Purpose};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::{Color, Element, Event, Length, Point, Rectangle, Size, mouse, touch, window};

use crate::drawing::{self, Draws};
use crate::look;
#[cfg(windows)]
use crate::shared_picture::Picture;

/// What happened over the page. Points are in logical pixels from the page's top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PageEvent {
    /// The page area has this size now.
    Resized(Size),
    /// The pointer moved over the page.
    Moved(Point),
    /// The pointer left the page.
    Left,
    Button {
        button: mouse::Button,
        pressed: bool,
        point: Point,
    },
    /// While scrolling with the middle button: a press or a finger outside the page.
    PressedOutside,
    Wheel {
        delta: mouse::ScrollDelta,
        point: Point,
    },
}

/// The sign of scrolling with the middle button (`autoscroll.rs`), over the page. While there is
/// one, the pointer and the wheel are the page's also outside it.
#[derive(Clone, Debug)]
pub struct Sign {
    pub at: Point,
    pub picture: Handle,
    pub sideways: bool,
    pub up_and_down: bool,
}

/// The field of the page that has the keyboard, in logical pixels from the page's top left
/// corner, where the system's input method is told to put its own window (issue #331).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputField {
    pub area: Rectangle,
    /// A field that takes a password.
    pub secret: bool,
}

/// The size to tell the program, if the page area has a new one. A minimised window on Windows
/// is laid out with no size at all, and that is not told: the page keeps the size it had (issue
/// #990).
fn size_to_report(last: Option<Size>, now: Size) -> Option<Size> {
    (now.width > 0.0 && now.height > 0.0 && last != Some(now)).then_some(now)
}

/// `bounds`, in logical pixels, with each edge moved to a whole physical pixel of a window of
/// this scale. Every edge is rounded by itself, so that an edge at the window's edge stays there
/// (issue #827: at a scale of 1.5 the page can begin at half a pixel).
fn on_pixels(bounds: Rectangle, scale: f32) -> Rectangle {
    let whole = |edge: f32| (edge * scale).round() / scale;
    let (x, y) = (whole(bounds.x), whole(bounds.y));
    Rectangle {
        x,
        y,
        width: whole(bounds.x + bounds.width) - x,
        height: whole(bounds.y + bounds.height) - y,
    }
}

/// The page, as a widget.
pub struct PageView<'a, Message> {
    frame: Option<&'a Handle>,
    #[cfg(windows)]
    shared: Option<std::sync::Arc<Picture>>,
    scale: f32,
    on_event: Box<dyn Fn(PageEvent) -> Message + 'a>,
    input: Option<InputField>,
    sign: Option<Sign>,
}

impl<'a, Message> PageView<'a, Message> {
    /// `scale` is the number of physical pixels to one logical pixel. The page is drawn, and
    /// its size reported, on whole physical pixels.
    pub fn new(
        frame: Option<&'a Handle>,
        scale: f32,
        on_event: impl Fn(PageEvent) -> Message + 'a,
    ) -> Self {
        PageView {
            frame,
            #[cfg(windows)]
            shared: None,
            scale,
            on_event: Box::new(on_event),
            input: None,
            sign: None,
        }
    }

    /// The picture on the graphics card, where the engine shares it (issue #1225). It is
    /// drawn under `frame`, which is there only until the shared one has been drawn once.
    #[cfg(windows)]
    pub fn shared(mut self, shared: Option<std::sync::Arc<Picture>>) -> Self {
        self.shared = shared;
        self
    }

    /// The sign to draw, while scrolling with the middle button.
    pub fn autoscroll(mut self, sign: Option<Sign>) -> Self {
        self.sign = sign;
        self
    }

    /// The field of the page that has the keyboard, if a person is typing in one: the system's
    /// input method (the window in which a composition is made) is put beside it.
    pub fn input(mut self, input: Option<InputField>) -> Self {
        self.input = input;
        self
    }
}

#[derive(Default)]
struct State {
    /// The size last reported.
    size: Option<Size>,
    /// Whether the pointer was over the page at the last move.
    inside: bool,
    /// The buttons that were pressed on the page and are still held.
    held: Vec<mouse::Button>,
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer> for PageView<'_, Message>
where
    Renderer: image::Renderer<Handle = Handle> + Draws,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fill)
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = on_pixels(layout.bounds(), self.scale);
        drawing::say(renderer.drawer());

        // White, like a page with no background of its own, until the first picture arrives.
        renderer.fill_quad(
            Quad {
                bounds,
                ..Quad::default()
            },
            {
                let [red, green, blue, _] = look::PAGE_BLANK;
                Color::from_rgb8(red, green, blue)
            },
        );

        #[cfg(windows)]
        if let Some(shared) = &self.shared {
            renderer.draw_shared(bounds, shared.clone());
        }

        if let Some(frame) = self.frame {
            // The software renderer cuts the picture's corner down to a whole pixel, and a
            // corner worked out in f32 can fall a hair short of its pixel: it would be drawn
            // one row too high, and the window's last row left without it. Only then the
            // picture starts a hundredth of a physical pixel lower: any other picture stays
            // exactly the size of the engine's, which the renderer copies pixel for pixel.
            let rows = (bounds.height * self.scale).round();
            let cut = (bounds.y / (bounds.height / rows)) as i32;
            let hair = if cut == (bounds.y * self.scale).round() as i32 {
                0.0
            } else {
                0.01 / self.scale
            };
            let picture = Rectangle {
                y: bounds.y + hair,
                height: bounds.height - hair,
                ..bounds
            };
            // The GPU renderer copies a picture of this size to the card on a thread of its
            // own, and draws nothing until it has: every new picture of the page would show
            // white first. So it is copied here, before it is drawn. A picture that cannot be
            // copied is not drawn, and the next one is tried.
            let _copied = renderer.load_image(frame);
            renderer.draw_image(image::Image::new(frame.clone()).snap(true), picture, bounds);
        }

        if let Some(sign) = &self.sign {
            let side = crate::autoscroll::SIGN_SIZE;
            let place = Rectangle::new(
                Point::new(
                    bounds.x + sign.at.x - side / 2.0,
                    bounds.y + sign.at.y - side / 2.0,
                ),
                Size::new(side, side),
            );
            // A layer of its own, so that the sign lies over the page's picture.
            renderer.with_layer(bounds, |renderer| {
                renderer.draw_image(image::Image::new(sign.picture.clone()), place, bounds);
            });
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = on_pixels(layout.bounds(), self.scale);
        // While a button pressed on the page is held, the pointer is the page's wherever it
        // goes, also under something that lies over the page, such as the strips that resize
        // the window: Iced gives no position to what is below those.
        let landed = if state.held.is_empty() && self.sign.is_none() {
            cursor
        } else {
            cursor.land()
        };

        match event {
            Event::Window(window::Event::RedrawRequested(_)) => {
                if let Some(size) = size_to_report(state.size, bounds.size()) {
                    state.size = Some(size);
                    shell.publish((self.on_event)(PageEvent::Resized(size)));
                }
                // The system's input method is told where the person is typing, which is where
                // it puts the window that shows a composition. Iced honours the request only in
                // a redraw, and takes it back when a redraw does not repeat it.
                if let Some(input) = self.input {
                    shell.request_input_method(&InputMethod::<String>::Enabled {
                        cursor: Rectangle {
                            x: bounds.x + input.area.x,
                            y: bounds.y + input.area.y,
                            ..input.area
                        },
                        purpose: if input.secret {
                            Purpose::Secure
                        } else {
                            Purpose::Normal
                        },
                        preedit: None,
                    });
                }
            },
            // The release of a button that is held may never come to a window that has lost the
            // focus.
            Event::Window(window::Event::Unfocused) => state.held.clear(),
            Event::Mouse(mouse::Event::CursorMoved { .. }) => match landed
                .position()
                .filter(|position| {
                    self.sign.is_some() || !state.held.is_empty() || bounds.contains(*position)
                })
                .map(|position| Point::new(position.x - bounds.x, position.y - bounds.y))
            {
                Some(point) => {
                    state.inside = true;
                    shell.publish((self.on_event)(PageEvent::Moved(point)));
                },
                // In a drag the pointer is still the page's: the leave waits for the release.
                None if state.inside && state.held.is_empty() => {
                    state.inside = false;
                    shell.publish((self.on_event)(PageEvent::Left));
                },
                None => {},
            },
            // Out of the window there is no move to say so. A drag and the scroll sign keep
            // the pointer for the page.
            Event::Mouse(mouse::Event::CursorLeft)
                if state.inside && state.held.is_empty() && self.sign.is_none() =>
            {
                state.inside = false;
                shell.publish((self.on_event)(PageEvent::Left));
            },
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                if let Some(point) = cursor.position_in(bounds) {
                    state.held.push(*button);
                    shell.publish((self.on_event)(PageEvent::Button {
                        button: *button,
                        pressed: true,
                        point,
                    }));
                } else if self.sign.is_some() {
                    shell.publish((self.on_event)(PageEvent::PressedOutside));
                }
            },
            Event::Touch(touch::Event::FingerPressed { .. }) if self.sign.is_some() => {
                shell.publish((self.on_event)(PageEvent::PressedOutside));
            },
            Event::Mouse(mouse::Event::ButtonReleased(button)) => {
                // A release is passed on even outside the page, so that a press that began on
                // the page always ends.
                state.held.retain(|other| other != button);
                if let Some(position) = landed.position() {
                    let point = Point::new(position.x - bounds.x, position.y - bounds.y);
                    shell.publish((self.on_event)(PageEvent::Button {
                        button: *button,
                        pressed: false,
                        point,
                    }));
                }
                // A drag that ended outside the page leaves it now, after the button.
                if state.inside &&
                    state.held.is_empty() &&
                    self.sign.is_none() &&
                    !cursor.position().is_some_and(|at| bounds.contains(at))
                {
                    state.inside = false;
                    shell.publish((self.on_event)(PageEvent::Left));
                }
            },
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                // While scrolling with the middle button the wheel ends it, wherever it turns.
                let point = cursor
                    .position_in(bounds)
                    .or_else(|| self.sign.as_ref().map(|sign| sign.at));
                if let Some(point) = point {
                    shell.publish((self.on_event)(PageEvent::Wheel {
                        delta: *delta,
                        point,
                    }));
                }
            },
            _ => {},
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        match &self.sign {
            Some(sign) if sign.sideways && sign.up_and_down => mouse::Interaction::AllScroll,
            Some(sign) if sign.sideways => mouse::Interaction::ResizingHorizontally,
            Some(_) => mouse::Interaction::ResizingVertically,
            None => mouse::Interaction::None,
        }
    }
}

impl<'a, Message, Theme, Renderer> From<PageView<'a, Message>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: image::Renderer<Handle = Handle> + Draws + 'a,
{
    fn from(view: PageView<'a, Message>) -> Self {
        Element::new(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_size_is_told_once_and_no_size_is_not_told() {
        let size = Size::new(800.0, 600.0);
        assert_eq!(size_to_report(None, size), Some(size));
        assert_eq!(size_to_report(Some(size), size), None);
        for (width, height) in [(0.0, 0.0), (800.0, 0.0), (0.0, 600.0)] {
            assert_eq!(size_to_report(Some(size), Size::new(width, height)), None);
        }
    }
}
