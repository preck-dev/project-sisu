// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does as its own title bar (`title_bar.rs`): its three buttons, the dragging,
//! resizing and system menu, and what Windows is told of the row (`frame.rs`).

use iced::Length;
use iced::mouse::Interaction;
use iced::widget::{Space, column, mouse_area, row, stack};
use iced::window::Direction;

use super::*;
use crate::title_bar::{self, WindowButton};

/// The window's own title bar, while it has one.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Chrome {
    pub maximised: bool,
    /// The button that Windows says the pointer is on.
    pub hover: Option<WindowButton>,
}

/// What the title bar sends.
#[derive(Clone, Debug)]
pub(super) enum ChromeMessage {
    /// One of the three buttons was pressed with the pointer.
    Press(WindowButton),
    /// The empty part of the row was pressed: it drags the window. Windows does this itself.
    Drag,
    /// The empty part of the row was pressed twice.
    ToggleMaximise,
    /// The system menu was asked for.
    Menu,
    /// A right press on a tab, on the button that opens one or on one of the window's three
    /// buttons. It does nothing: it is taken there, so that it does not reach the row behind,
    /// which would open the system menu.
    RightPressOnControl,
    /// An edge of the window was pressed. Windows resizes by itself.
    Resize(Direction),
    Maximised(bool),
    /// Only Windows says this.
    #[cfg_attr(not(windows), allow(dead_code))]
    Hover(Option<WindowButton>),
}

impl App {
    pub(super) fn chrome_message(&mut self, message: ChromeMessage) -> Task<Message> {
        match message {
            ChromeMessage::Press(button) => self.window_button(button),
            ChromeMessage::Drag => self.window_task(window::drag),
            ChromeMessage::ToggleMaximise => self.window_task(window::toggle_maximize),
            // On Windows the menu is opened as Alt+Space opens it; elsewhere by Iced.
            ChromeMessage::Menu if cfg!(windows) => self.window_task(|id| {
                frame::open_menu(id);
                Task::none()
            }),
            ChromeMessage::Menu => self.window_task(window::show_system_menu),
            ChromeMessage::RightPressOnControl => Task::none(),
            ChromeMessage::Resize(direction) => {
                self.window_task(|id| window::drag_resize(id, direction))
            },
            ChromeMessage::Maximised(maximised) => {
                if let Some(chrome) = &mut self.chrome {
                    chrome.maximised = maximised;
                }
                Task::none()
            },
            ChromeMessage::Hover(button) => {
                if let Some(chrome) = &mut self.chrome {
                    chrome.hover = button;
                }
                Task::none()
            },
        }
    }

    pub(super) fn window_task(
        &self,
        task: impl FnOnce(window::Id) -> Task<Message>,
    ) -> Task<Message> {
        self.access.window.map_or_else(Task::none, task)
    }

    /// Asks Iced for a screenshot of the window. To make one, Iced draws the whole window again,
    /// with the latest picture of the page in it, and reads the result back.
    pub(super) fn screenshot_task(&self) -> Task<Message> {
        self.window_task(|id| window::screenshot(id).map(Message::Screenshot))
    }

    /// Does what one of the three buttons says.
    pub(super) fn window_button(&mut self, button: WindowButton) -> Task<Message> {
        match button {
            WindowButton::Minimise => self.window_task(|id| window::minimize(id, true)),
            WindowButton::Maximise => self.window_task(window::toggle_maximize),
            WindowButton::Close => self.request_close(),
        }
    }

    /// Asks whether the window is maximised, which changes the name of a button and the edges.
    pub(super) fn ask_maximised(&self) -> Task<Message> {
        if self.chrome.is_none() {
            return Task::none();
        }
        self.window_task(|id| {
            window::is_maximized(id)
                .map(|maximised| Message::Chrome(ChromeMessage::Maximised(maximised)))
        })
    }

    /// How wide the border is that the window draws over its own outermost pixels now, or 0.
    pub(super) fn window_edge(&self) -> f32 {
        edge_width(self.chrome, self.paint)
    }

    /// Tells Windows where the tabs end, so that they are never taken for the title bar.
    pub(super) fn tell_frame(&self) {
        if self.chrome.is_some() {
            let row = self.strip_now();
            let button = look::NEW_TAB_TARGET + 2.0 * look::RING_WIDTH;
            let tabs_end = look::GAP + row.seen_width() + button;
            if let Some(id) = self.access.window {
                frame::set_row(id, tabs_end, self.pixel_scale());
            }
        }
    }

    /// Puts strips that resize the window over the edges of what is drawn, where nothing else
    /// does: with a title bar of its own, and not on Windows, which is told of the edges.
    pub(super) fn with_edges<'a>(&self, content: Element<'a, Message>) -> Element<'a, Message> {
        match self.chrome {
            Some(chrome) if !cfg!(windows) => edged(content, chrome.maximised),
            _ => content,
        }
    }
}

/// A contrast theme draws no border round a window with no title bar, so the window draws its
/// own while it is not maximised (title-bar.md, section 3.3).
fn edge_width(chrome: Option<Chrome>, paint: Paint) -> f32 {
    match chrome {
        Some(chrome) if !chrome.maximised && paint.has_window_edge() => look::EDGE_WIDTH,
        _ => 0.0,
    }
}

/// The content under the strips of the edges. A maximised window has no strips, but keeps the
/// layer: the widgets below lose their state (where the keyboard is in a field, how far a list
/// is scrolled) if the shape of the tree changes.
fn edged<'a>(content: Element<'a, Message>, maximised: bool) -> Element<'a, Message> {
    if maximised {
        return stack![content, Space::new().width(Fill).height(Fill)].into();
    }
    let strip = |width: Length, height: Length, direction, look: Interaction| {
        mouse_area(Space::new().width(width).height(height))
            .on_press(Message::Chrome(ChromeMessage::Resize(direction)))
            .interaction(look)
    };
    let edge = Length::Fixed(title_bar::EDGE);
    let across = Interaction::ResizingHorizontally;
    let along = Interaction::ResizingVertically;
    let down = Interaction::ResizingDiagonallyDown;
    let up = Interaction::ResizingDiagonallyUp;
    let top = row![
        strip(edge, edge, Direction::NorthWest, down),
        strip(Fill, edge, Direction::North, along),
        strip(edge, edge, Direction::NorthEast, up),
    ];
    let middle = row![
        strip(edge, Fill, Direction::West, across),
        Space::new().width(Fill),
        strip(edge, Fill, Direction::East, across),
    ]
    .height(Fill);
    let bottom = row![
        strip(edge, edge, Direction::SouthWest, up),
        strip(Fill, edge, Direction::South, along),
        strip(edge, edge, Direction::SouthEast, down),
    ];
    stack![content, column![top, middle, bottom]].into()
}

#[cfg(test)]
mod tests {
    use iced::advanced::widget::Tree;
    use iced::advanced::{Layout, Shell, clipboard, layout};
    use iced::widget::{column, text_input};
    use iced::{Point, Rectangle, Size, mouse};

    use super::*;
    use crate::look::{Colours, Scheme, System, Variant};

    type FieldState =
        text_input::State<<iced::Renderer as iced::advanced::text::Renderer>::Paragraph>;

    #[test]
    fn a_field_keeps_the_keyboard_when_the_window_is_maximised_and_restored() {
        let window = |maximised| edged(column![text_input("", "")].into(), maximised);
        let mut tree = Tree::new(window(false));
        tree.children[0].children[0]
            .state
            .downcast_mut::<FieldState>()
            .focus();
        for maximised in [true, false] {
            tree.diff(window(maximised));
            let field = &tree.children[0].children[0];
            assert!(field.state.downcast_ref::<FieldState>().is_focused());
        }
    }

    /// The strips that resize the window lie over the page (issue #827). A press on one of
    /// them is not the page's; a drag that began on the page stays the page's under them, to
    /// its end.
    #[test]
    fn a_drag_of_the_page_ends_under_the_strips_that_resize_the_window() {
        let size = Size::new(600.0, 500.0);
        let page = PageView::new(None, 1.0, Message::Page);
        let mut window = edged(page.into(), false);
        let renderer = crate::drawing::processor_renderer(iced::Font::DEFAULT, iced::Pixels(16.0));
        let mut tree = Tree::new(&window);
        let limits = layout::Limits::new(Size::ZERO, size);
        let node = window.as_widget_mut().layout(&mut tree, &renderer, &limits);
        let mut told = |event: iced::Event, x: f32| {
            let mut said = Vec::new();
            let mut shell = Shell::new(&mut said);
            window.as_widget_mut().update(
                &mut tree,
                &event,
                Layout::new(&node),
                mouse::Cursor::Available(Point::new(x, 250.0)),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(size),
            );
            said.into_iter()
                .filter_map(|message| match message {
                    Message::Page(event) => Some(event),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let press = || iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = || iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        let moved = |x| {
            iced::Event::Mouse(mouse::Event::CursorMoved {
                position: Point::new(x, 250.0),
            })
        };
        let button = |pressed, x| PageEvent::Button {
            button: mouse::Button::Left,
            pressed,
            point: Point::new(x, 250.0),
        };
        let edge = size.width - 1.0;

        assert_eq!(told(press(), edge), []);
        assert_eq!(told(release(), edge), []);
        assert_eq!(told(press(), 590.0), [button(true, 590.0)]);
        assert_eq!(
            told(moved(edge), edge),
            [PageEvent::Moved(Point::new(edge, 250.0))]
        );
        // The button is up, so the strip is over the page again: the page is left, after the
        // button.
        assert_eq!(
            told(release(), edge),
            [button(false, edge), PageEvent::Left]
        );
        assert_eq!(told(moved(edge), edge), []);

        // Out of the window the page is left once, but not in the middle of a drag.
        let out = || iced::Event::Mouse(mouse::Event::CursorLeft);
        assert_eq!(told(out(), 590.0), []);
        let back = [PageEvent::Moved(Point::new(590.0, 250.0))];
        assert_eq!(told(moved(590.0), 590.0), back);
        assert_eq!(told(out(), 590.0), [PageEvent::Left]);
        assert_eq!(told(out(), 590.0), []);
        assert_eq!(told(moved(590.0), 590.0), back);
        assert_eq!(told(press(), 590.0), [button(true, 590.0)]);
        assert_eq!(told(out(), 590.0), []);

        // A drag out of the page area leaves the page at the release, after the button.
        let outside = size.width + 10.0;
        // The drag goes on out there.
        assert_eq!(
            told(moved(outside), outside),
            [PageEvent::Moved(Point::new(outside, 250.0))]
        );
        assert_eq!(
            told(release(), outside),
            [button(false, outside), PageEvent::Left]
        );
        assert_eq!(told(moved(outside), outside), []);

        // A window that loses the focus may never get the release: the drag is over, and the
        // pointer outside the page leaves it at the next move.
        assert_eq!(told(moved(590.0), 590.0), back);
        assert_eq!(told(press(), 590.0), [button(true, 590.0)]);
        let unfocused = iced::Event::Window(iced::window::Event::Unfocused);
        assert_eq!(told(unfocused, 590.0), []);
        assert_eq!(told(moved(outside), outside), [PageEvent::Left]);
        assert_eq!(told(moved(outside), outside), []);
    }

    #[test]
    fn the_border_is_drawn_in_high_contrast_only_and_not_while_maximised() {
        let paint = |variant| Paint::new(Colours::new(Scheme::Fjord, variant, &System::default()));
        let chrome = |maximised| {
            Some(Chrome {
                maximised,
                hover: None,
            })
        };
        let high = paint(Variant::HighContrast);
        assert_eq!(edge_width(chrome(false), high), look::EDGE_WIDTH);
        assert_eq!(edge_width(chrome(true), high), 0.0);
        assert_eq!(edge_width(None, high), 0.0);
        assert_eq!(edge_width(chrome(false), paint(Variant::Light)), 0.0);
    }
}
