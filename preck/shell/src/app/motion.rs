// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What comes and goes in the window, and how it is drawn on its way
//! (`docs/design/ux/motion.md`).

use iced::widget::container;

use super::places::Places;
use super::*;
use crate::animate::{self, Origin};
use crate::motion;
use crate::surfaces::{self, Side, Surface};

/// The keys of what goes start after those of what comes.
const GOING: u64 = 100;

/// What a thing that hangs in the window is doing.
#[derive(Clone, Copy)]
pub(super) enum Way {
    Coming,
    /// Closed, with the number under which it is kept.
    Going(u64),
}

/// The places of what hangs over the page, from the lowest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Layer {
    /// A sidebar that is going.
    Sidebar,
    /// A find bar that is going.
    Find,
    /// What takes a press outside the downloads panel.
    DownloadsOutside,
    Downloads,
    Suggestions,
    PanelOutside,
    Panel,
    Question,
    Status,
    Notification,
    MenuOutside,
    Menu,
}

const LAYERS: [Layer; 12] = [
    Layer::Sidebar,
    Layer::Find,
    Layer::DownloadsOutside,
    Layer::Downloads,
    Layer::Suggestions,
    Layer::PanelOutside,
    Layer::Panel,
    Layer::Question,
    Layer::Status,
    Layer::Notification,
    Layer::MenuOutside,
    Layer::Menu,
];

impl Layer {
    /// Where this thing stands, coming or going, if it hangs over the page. A kind is never
    /// both, so one place serves for the two.
    pub(super) fn of(surface: &Surface) -> Option<Layer> {
        Some(match surface {
            Surface::Sidebar(_) => Layer::Sidebar,
            Surface::Find(_) => Layer::Find,
            Surface::Downloads(_) => Layer::Downloads,
            Surface::Suggestions(_) => Layer::Suggestions,
            Surface::Panel(_) => Layer::Panel,
            Surface::Question(_) => Layer::Question,
            Surface::Notification(_) => Layer::Notification,
            Surface::Menu(_) => Layer::Menu,
            Surface::TabMenu(_) | Surface::GroupMenu(_) => return None,
        })
    }
}

/// `page` with what hangs over it, each in its own place. What a widget knows is kept by its
/// place, so the place is there also while nothing stands in it: what comes or goes does not
/// make anything else start anew. An empty place is not drawn (`places.rs`).
pub(super) fn layered<'a, M: 'a>(
    page: Stack<'a, M>,
    mut hung: Vec<(Layer, Element<'a, M>)>,
) -> Element<'a, M> {
    let places = LAYERS.map(|layer| {
        let here = hung.iter().position(|(at, _)| *at == layer);
        here.map(|at| hung.swap_remove(at).1)
    });
    Places::new(page, places).into()
}

impl App {
    /// Takes note of what is up, after a message.
    pub(super) fn follow_surfaces(&mut self) {
        let state = self.access_state();
        let up = surfaces::up(&state, self.suggestions.as_ref());
        let side = if self.is_narrow() {
            Side::Rows
        } else if self.tabs.active().content == Content::Settings {
            Side::Page
        } else {
            Side::Column
        };
        self.surfaces
            .note(up, self.tabs.active().id, self.paint.motion(), side);
    }

    /// `length`, or nothing with less motion.
    pub(super) fn length(&self, length: Duration) -> Duration {
        if self.paint.motion() {
            length
        } else {
            Duration::ZERO
        }
    }

    /// `content`, coming or going.
    pub(super) fn moving<'a>(
        &self,
        content: impl Into<Element<'a, Message>>,
        way: Way,
        from: Origin,
        kind: u64,
        come: Duration,
        go: Duration,
    ) -> Element<'a, Message> {
        match way {
            Way::Coming => animate::come(
                content,
                from,
                kind,
                self.length(come),
                self.surfaces.slides(kind).then_some(Message::Came(kind)),
            ),
            Way::Going(serial) => animate::go(
                content,
                from,
                GOING + serial,
                self.length(go),
                Message::Gone(serial),
            ),
        }
    }

    /// `content`, which hangs over the page, on its way.
    fn risen<'a>(
        &self,
        way: Way,
        kind: u64,
        content: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        self.moving(content, way, Origin::Above, kind, motion::COME, motion::GO)
    }

    /// A menu, a panel, a card or the suggestions, in its place over the page area. `focus` is
    /// where the keyboard is, for its ring; `inset` is the room from the edges of the page area.
    pub(super) fn hang(
        &self,
        surface: &Surface,
        focus: Focus,
        inset: iced::Padding,
        way: Way,
    ) -> Option<Element<'_, Message>> {
        let paint = self.paint;
        let scale = self.pixel_scale();
        let kind = surface.kind();
        let hung = match surface {
            // The panel hangs below the toolbar, at the right, under the button that opened it
            // (rule DL6).
            Surface::Downloads(screen) => container(self.risen(
                way,
                kind,
                download_view::panel(
                    paint,
                    screen,
                    match focus {
                        Focus::Download(index) => Some(index),
                        _ => None,
                    },
                    Message::DownloadsPanelPressed,
                    download_view::Around {
                        narrow: self.is_narrow(),
                        scale,
                        close: Message::DownloadsMenuClose,
                    },
                ),
            ))
            .padding(look::GAP)
            .align_right(Fill)
            .align_top(Fill),
            // The panel hangs under the address field and does not stop the page (rules G3 and
            // BK11); a click on a line does what Enter would do with it.
            Surface::Suggestions(panel) => {
                let icons: Vec<_> = panel
                    .rows
                    .iter()
                    .map(|row| {
                        let place = self.tabs.place_of(row.tab?)?;
                        self.tabs.get(place)?.site_icon().cloned()
                    })
                    .collect();
                container(self.risen(
                    way,
                    kind,
                    suggest_view::panel(
                        paint,
                        panel,
                        &icons,
                        suggest_view::Place {
                            window_width: self.window_width,
                            scale,
                        },
                        Message::SuggestionPressed,
                        Message::Command(Command::GoToAddress),
                        Message::SuggestionsHeld,
                    ),
                ))
                .align_top(Fill)
            },
            // The panel hangs below the toolbar, and the button that opened it stays in view.
            Surface::Panel(open) => container(self.risen(
                way,
                kind,
                site_view::panel(paint, open, scale, focus, Message::PanelPressed),
            ))
            .padding(iced::Padding {
                left: page_area::under_the_button(self.window_width, look::SITE_PANEL_WIDTH),
                ..iced::Padding::new(look::GAP)
            })
            .align_left(Fill)
            .align_top(Fill),
            // The question hangs from the site button, under the toolbar, and does not stop the
            // page: a click outside it reaches the page (rule PK9).
            Surface::Question(question) => page_area::question(
                self.moving(
                    question_view::card(
                        paint,
                        question,
                        scale,
                        focus,
                        Message::QuestionAnswer,
                        crate::toolbar::rows_are_stacked(self.window_width),
                        crate::toolbar::is_low(self.window_height),
                        Message::QuestionScrolled,
                        self.permissions.showing(),
                        Message::QuestionSeen,
                    ),
                    way,
                    Origin::Above,
                    kind,
                    // It comes once: not again when it changes its place in a low window.
                    if self.surfaces.slides(kind) {
                        motion::COME
                    } else {
                        Duration::ZERO
                    },
                    motion::GO,
                ),
                page_area::under_the_button(self.window_width, look::QUESTION_WIDTH),
            ),
            // The card that shows a notification stands over the lower right corner of the page,
            // and does not stop the page: a click outside it reaches the page.
            Surface::Notification(shown) => container(self.risen(
                way,
                kind,
                notification_view::card(
                    paint,
                    shown,
                    focus == Focus::Notification,
                    Message::NotificationClose,
                ),
            ))
            .padding(look::GAP)
            .align_right(Fill)
            .align_bottom(Fill),
            // The menu hangs from its button at the right, below the toolbar, over the page and
            // whatever hangs over that (rule MN12).
            Surface::Menu(menu) => {
                // What hangs over the page is in from the window's edge.
                let width =
                    crate::menu::width(look::MENU_WIDTH, self.window_width, page_area::PAGE_INSET);
                container(self.risen(
                    way,
                    kind,
                    menu_view::menu(
                        paint,
                        menu,
                        match focus {
                            Focus::Menu(stop) => stop,
                            _ => None,
                        },
                        width,
                        scale,
                        Message::MenuPressed,
                        Message::InMenu,
                    ),
                ))
                .align_right(Fill)
                .align_top(Fill)
            },
            // These have places of their own in the window.
            Surface::TabMenu(_) |
            Surface::GroupMenu(_) |
            Surface::Find(_) |
            Surface::Sidebar(_) => return None,
        };
        Some(page_area::hung(hung, inset))
    }
}

/// The whole window as Iced holds it from one picture to the next.
#[cfg(test)]
pub(super) struct Drawn {
    tree: iced::advanced::widget::Tree,
    renderer: iced::Renderer,
}

#[cfg(test)]
impl Drawn {
    pub(crate) fn new() -> Self {
        // The window's own fonts first: a font that another test loads between two pictures
        // would change the width of a label, and the tabs would slide.
        for bytes in [crate::fonts::REGULAR_BYTES, crate::fonts::BOLD_BYTES] {
            iced::advanced::graphics::text::font_system()
                .write()
                .expect("the fonts")
                .load_font(std::borrow::Cow::Borrowed(bytes));
        }
        Drawn {
            tree: iced::advanced::widget::Tree::empty(),
            renderer: crate::drawing::processor_renderer(iced::Font::DEFAULT, iced::Pixels(16.0)),
        }
    }

    /// What the window says on `event`, and whether it asks for another picture.
    pub(crate) fn tell(&mut self, app: &App, event: iced::Event) -> (bool, Vec<Message>) {
        let mut element = app.view();
        self.tree.diff(&element);
        let room = iced::Size::new(1000.0, 700.0);
        let limits = iced::advanced::layout::Limits::new(iced::Size::ZERO, room);
        let node = element
            .as_widget_mut()
            .layout(&mut self.tree, &self.renderer, &limits);
        let mut said = Vec::new();
        let mut shell = iced::advanced::Shell::new(&mut said);
        element.as_widget_mut().update(
            &mut self.tree,
            &event,
            iced::advanced::Layout::new(&node),
            iced::mouse::Cursor::Unavailable,
            &self.renderer,
            &mut iced::advanced::clipboard::Null,
            &mut shell,
            &iced::Rectangle::with_size(room),
        );
        let asks = shell.redraw_request() != iced::window::RedrawRequest::Wait;
        // A picture is drawn as well: the question asks for more of them until one has shown it.
        if let iced::Event::Window(iced::window::Event::RedrawRequested(_)) = event {
            element.as_widget().draw(
                &self.tree,
                &mut self.renderer,
                &iced::Theme::Light,
                &iced::advanced::renderer::Style {
                    text_color: iced::Color::BLACK,
                },
                iced::advanced::Layout::new(&node),
                iced::mouse::Cursor::Unavailable,
                &iced::Rectangle::with_size(room),
            );
        }
        (asks, said)
    }

    pub(crate) fn picture(&mut self, app: &App, now: Instant) -> (bool, Vec<Message>) {
        let event = iced::window::Event::RedrawRequested(now);
        self.tell(app, iced::Event::Window(event))
    }

    /// What Iced's own operations do to the window.
    pub(crate) fn operate(&mut self, app: &App, operation: &mut dyn widget::Operation) {
        let mut element = app.view();
        self.tree.diff(&element);
        let room = iced::Size::new(1000.0, 700.0);
        let limits = iced::advanced::layout::Limits::new(iced::Size::ZERO, room);
        let node = element
            .as_widget_mut()
            .layout(&mut self.tree, &self.renderer, &limits);
        element.as_widget_mut().operate(
            &mut self.tree,
            iced::advanced::Layout::new(&node),
            &self.renderer,
            operation,
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use iced::advanced::{Layout, Renderer as _, renderer};
    use iced::widget::button;
    use iced::{Color, Theme};

    use super::*;
    use crate::animate::tests::{Held, started};

    const MS: Duration = Duration::from_millis(1);

    fn block() -> Element<'static, u32> {
        button(Space::new().width(40).height(20)).into()
    }

    fn over_a_page(hung: Vec<(Layer, Element<'static, u32>)>) -> Element<'static, u32> {
        layered(
            Stack::new().push(Space::new().width(Fill).height(Fill)),
            hung,
        )
    }

    /// When the widget in this place started, the page being under all of them.
    fn start_of(held: &Held<'_>, layer: Layer) -> Option<Instant> {
        let at = LAYERS.iter().position(|at| *at == layer).expect("a place");
        started(&held.tree.children[at + 1])
    }

    fn menu() -> (Layer, Element<'static, u32>) {
        let come = animate::come(block(), Origin::Above, 1, 120 * MS, None);
        (Layer::Menu, come)
    }

    #[test]
    fn an_open_menu_stays_as_it_is_when_a_status_comes_and_goes() {
        let start = Instant::now();
        let mut held = Held::new(over_a_page(vec![menu()]));
        held.picture(start, None);
        for (status, later) in [(true, 200), (false, 400)] {
            let mut hung = vec![menu()];
            if status {
                hung.push((Layer::Status, block()));
            }
            held = held.view(over_a_page(hung));
            assert!(!held.picture(start + later * MS, None), "it came long ago");
            assert_eq!(start_of(&held, Layer::Menu), Some(start), "{status}");
        }
    }

    /// The areas of the layers that the software renderer is given for one picture of `element`.
    fn layers(element: Element<'static, u32>) -> Vec<Size> {
        let mut held = Held::new(element);
        let node = held.layout();
        let bounds = Rectangle::with_size(Size::new(600.0, 100.0));
        held.renderer.reset(bounds);
        held.element.as_widget().draw(
            &held.tree,
            &mut held.renderer,
            &Theme::Light,
            &renderer::Style {
                text_color: Color::BLACK,
            },
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &bounds,
        );
        let iced_renderer::fallback::Renderer::Secondary(software) = &mut held.renderer else {
            panic!("not the software renderer");
        };
        software
            .layers()
            .iter()
            .map(|layer| layer.bounds.size())
            .collect()
    }

    /// Issue #1569: the software renderer pays for each layer that has an area.
    #[test]
    fn an_empty_place_has_no_area_and_keeps_its_number() {
        let with_area = |layers: &[Size]| {
            layers
                .iter()
                .filter(|size| size.width > 0.0 && size.height > 0.0)
                .count()
        };
        let nothing = layers(over_a_page(vec![]));
        let open = layers(over_a_page(vec![menu()]));
        // The window's own layer, under the page.
        assert_eq!(with_area(&nothing), 1);
        // The menu's place. The menu has not begun to come, so it has no layer of its own.
        assert_eq!(with_area(&open), 2);
        assert_eq!(open.len(), nothing.len());
        assert_eq!(nothing.len(), 1 + LAYERS.len());
    }

    #[test]
    fn what_goes_does_not_start_again_when_something_else_has_gone() {
        let start = Instant::now();
        let suggestions = || {
            let go = animate::go(block(), Origin::Above, 101, 80 * MS, 1);
            (Layer::Suggestions, go)
        };
        let sidebar = || {
            let go = animate::go(block(), Origin::Left, 102, 150 * MS, 2);
            (Layer::Sidebar, go)
        };
        let mut held = Held::new(over_a_page(vec![sidebar(), suggestions()]));
        held.picture(start, None);
        held.picture(start + 80 * MS, None);
        held = held.view(over_a_page(vec![sidebar()]));
        held.picture(start + 90 * MS, None);
        assert_eq!(start_of(&held, Layer::Sidebar), Some(start));
    }
}
