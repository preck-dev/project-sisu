// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! When the window shows a page's message and what its keys do
//! (`docs/design/ux/page-messages.md`), with no engine: what it would say is handed in.

use std::borrow::Cow;

use iced::advanced::Renderer as _;
use iced::advanced::graphics::Viewport;
use iced::advanced::graphics::text::font_system;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::Style;
use iced::advanced::widget::operation::{Outcome, Scrollable, TextInput};
use iced::advanced::widget::{Operation, Tree};

use super::super::question_tests::{lowest, under_toolbar};
use super::*;
use crate::commands::{Key, Shortcut};
use crate::page_message::colour_box;

const PAGE: &str = "https://example.org/a";

/// A window whose shown tab holds a page of the web, with the keyboard in the page.
fn window() -> App {
    let folder = tempfile::tempdir().expect("a folder");
    let options = Options {
        profile: Some(folder.path().to_owned()),
        ..Options::default()
    };
    let system = look::System {
        dark: false,
        contrast: None,
    };
    let (mut app, _) = App::without_engine(options, system);
    let tab = app.tabs.active_mut();
    tab.content = Content::Web;
    tab.address = PAGE.to_owned();
    tab.page.url = Some(PAGE.to_owned());
    let _ = app.set_focus(Focus::Page);
    app
}

fn message(number: u64, kind: Kind) -> Option<Shown> {
    Some(Shown {
        number,
        kind,
        heading: "example.org says".to_owned(),
        text: "Sure?".to_owned(),
        value: String::new(),
        offer: true,
        ticked: false,
    })
}

fn pressed(key: Key) -> Shortcut {
    Shortcut {
        ctrl: false,
        shift: false,
        alt: false,
        key,
    }
}

#[test]
fn the_box_takes_the_keyboard_from_the_page_and_gives_it_back() {
    let mut app = window();
    let _ = app.follow_page_message_of(message(1, Kind::Confirm));
    assert_eq!(app.focus, Focus::Message(Stop::Accept));
    assert!(!app.page_has_keyboard());
    let _ = app.follow_page_message_of(None);
    assert_eq!(app.focus, Focus::Page);
}

#[test]
fn a_box_does_not_take_the_keyboard_from_the_address_field() {
    let mut app = window();
    let _ = app.set_focus(Focus::Address);
    let _ = app.follow_page_message_of(message(1, Kind::Prompt));
    assert_eq!(app.focus, Focus::Address);
    assert!(app.page_message.is_some());
}

#[test]
fn the_keyboard_that_goes_to_a_page_that_waits_goes_to_its_box() {
    let mut app = window();
    let _ = app.follow_page_message_of(message(1, Kind::Prompt));
    let _ = app.set_focus(Focus::Address);
    let _ = app.set_focus(Focus::Page);
    let _ = app.settle_focus();
    assert_eq!(app.focus, Focus::Message(Stop::Field));
}

#[test]
fn tab_goes_round_the_box_and_the_browser() {
    let mut app = window();
    let _ = app.follow_page_message_of(message(1, Kind::Prompt));
    let order = Focus::order(&app.access_state());
    for stop in [Stop::Field, Stop::Tick, Stop::Cancel, Stop::Accept] {
        assert!(order.contains(&Focus::Message(stop)), "{stop:?}");
    }
    assert!(order.contains(&Focus::Address));
    assert!(!order.contains(&Focus::Page));
}

#[test]
fn escape_answers_the_box_and_the_press_is_not_the_pages() {
    let mut app = window();
    let _ = app.follow_page_message_of(message(1, Kind::Alert));
    assert!(app.message_key(pressed(Key::Escape)).is_some());
    assert!(app.page_message.is_none());
    assert_eq!(app.focus, Focus::Page);
    assert_eq!(app.select_took, Some(pressed(Key::Escape)));
}

#[test]
fn a_key_outside_the_box_does_not_answer_it() {
    let mut app = window();
    let _ = app.follow_page_message_of(message(1, Kind::Confirm));
    let _ = app.set_focus(Focus::Address);
    assert!(app.message_key(pressed(Key::Enter)).is_none());
    assert!(app.page_message.is_some());
}

#[test]
fn a_page_of_ours_shows_no_message_of_the_page_that_it_replaced() {
    let mut app = window();
    app.tabs.active_mut().content = Content::Report;
    let _ = app.follow_page_message_of(message(1, Kind::Alert));
    assert!(app.page_message.is_none());
}

#[test]
fn a_click_in_the_field_moves_the_keyboard_there() {
    let mut app = window();
    let _ = app.follow_page_message_of(message(1, Kind::Prompt));
    let _ = app.set_focus(Focus::Message(Stop::Accept));
    app.message_focused(true);
    assert_eq!(app.focus, Focus::Message(Stop::Field));
    // So Space is the field's, and does not press OK.
    assert!(app.message_key(pressed(Key::Space)).is_none());
    assert!(app.page_message.is_some());
}

#[test]
fn a_value_from_an_assistive_tool_does_not_move_the_keyboard() {
    let mut app = window();
    let _ = app.follow_page_message_of(message(1, Kind::Prompt));
    let _ = app.set_focus(Focus::Address);
    let _ = app.message_value_set("Grace");
    assert_eq!(app.focus, Focus::Address);
    assert_eq!(app.page_message.as_ref().expect("the box").value, "Grace");
}

/// What an assistive tool asks of a node of the page's tree.
fn of_the_page(app: &mut App, action: AccessAction) {
    let tree = TreeId(accesskit::Uuid::from_bytes([9; 16]));
    app.access.page_tree = Some(tree);
    let _ = app.access_action(ActionRequest {
        action,
        target_tree: tree,
        target_node: accesskit::NodeId(7),
        data: None,
    });
}

#[test]
fn an_assistive_tool_cannot_take_the_keyboard_from_the_box_to_the_page() {
    let mut app = window();
    let _ = app.follow_page_message_of(message(1, Kind::Confirm));
    of_the_page(&mut app, AccessAction::Focus);
    assert_eq!(app.focus, Focus::Message(Stop::Accept));
    // Nor from the address field to the page.
    let _ = app.set_focus(Focus::Address);
    of_the_page(&mut app, AccessAction::Focus);
    assert_eq!(app.focus, Focus::Address);
    // Once the box is answered the page takes it again.
    let _ = app.answer_shown_message(false);
    of_the_page(&mut app, AccessAction::Focus);
    assert_eq!(app.focus, Focus::Page);
}

#[test]
fn under_a_box_the_page_is_only_read() {
    let mut app = window();
    assert!(app.page_takes(AccessAction::Click));
    let _ = app.follow_page_message_of(message(1, Kind::Alert));
    assert!(!app.page_takes(AccessAction::Click));
    assert!(!app.page_takes(AccessAction::Focus));
    assert!(app.page_takes(AccessAction::ScrollIntoView));
}

/// Where the parts of the box are, and how far the part that scrolls has to go.
#[derive(Default)]
struct Places {
    found: Vec<(widget::Id, Rectangle)>,
    /// The frame of the part that scrolls, how high its content is and how far it has scrolled.
    scroll: Option<(Rectangle, f32, f32)>,
}

impl Operation for Places {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&widget::Id>, bounds: Rectangle) {
        if let Some(id) = id {
            self.found.push((id.clone(), bounds));
        }
    }

    fn text_input(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        _state: &mut dyn TextInput,
    ) {
        self.container(id, bounds);
    }

    fn scrollable(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: iced::Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&widget::Id::new(SCROLL_ID)) {
            self.scroll = Some((bounds, content_bounds.height, translation.y));
        }
    }
}

impl Places {
    fn of(&self, id: &'static str) -> Rectangle {
        let id = widget::Id::new(id);
        self.found
            .iter()
            .find(|(at, _)| *at == id)
            .unwrap_or_else(|| panic!("no place for {id:?}"))
            .1
    }
}

/// The picture that the software renderer makes of the box, in a room of this size.
fn picture(
    element: &Element<'_, Message>,
    tree: &Tree,
    node: &layout::Node,
    renderer: &mut iced::Renderer,
    room: Size,
) -> tiny_skia::Pixmap {
    let bounds = Rectangle::with_size(room);
    renderer.reset(bounds);
    element.as_widget().draw(
        tree,
        renderer,
        &iced::Theme::Light,
        &Style {
            text_color: iced::Color::BLACK,
        },
        Layout::new(node),
        iced::mouse::Cursor::Unavailable,
        &bounds,
    );
    let (width, height) = (room.width.ceil() as u32, room.height.ceil() as u32);
    let mut pixels = tiny_skia::Pixmap::new(width, height).expect("a picture");
    let mut mask = tiny_skia::Mask::new(width, height).expect("a mask");
    let iced_renderer::fallback::Renderer::Secondary(software) = renderer else {
        panic!("not the software renderer");
    };
    software.draw(
        &mut pixels.as_mut(),
        &mut mask,
        &Viewport::with_physical_size(Size::new(width, height), 1.0),
        &[bounds],
        iced::Color::WHITE,
    );
    pixels
}

/// How many pixels of `part` differ from its corner: the words and the edge of a button.
fn drawn_in(pixels: &tiny_skia::Pixmap, part: Rectangle) -> usize {
    let at = |x, y| pixels.pixel(x, y).expect("in the picture");
    let corner = at(part.x as u32, part.y as u32);
    (part.y as u32..(part.y + part.height) as u32)
        .flat_map(|y| (part.x as u32..(part.x + part.width) as u32).map(move |x| (x, y)))
        .filter(|&(x, y)| at(x, y) != corner)
        .count()
}

fn within(part: Rectangle, frame: Rectangle) -> bool {
    part.x >= frame.x - 0.5 &&
        part.y >= frame.y - 0.5 &&
        part.x + part.width <= frame.x + frame.width + 0.5 &&
        part.y + part.height <= frame.y + frame.height + 0.5
}

#[test]
fn in_the_lowest_window_the_buttons_are_drawn_and_the_rest_scrolls() {
    for font in [crate::fonts::REGULAR_BYTES, crate::fonts::BOLD_BYTES] {
        font_system()
            .write()
            .expect("the fonts")
            .load_font(Cow::Borrowed(font));
    }
    for size in [1.0, 1.5, 2.0] {
        let mut app = window();
        let window = lowest(size);
        app.window_width = window.width;
        app.window_height = window.height;
        let mut shown = message(1, Kind::Prompt).expect("a box");
        shown.text = "A long message of the page.\n".repeat(100);
        let _ = app.follow_page_message_of(Some(shown));
        let room = under_toolbar(window);

        let mut element = app
            .page_message_layer(Focus::Message(Stop::Accept))
            .expect("the box");
        let mut renderer =
            crate::drawing::processor_renderer(crate::fonts::REGULAR, iced::Pixels(look::TEXT));
        let mut tree = Tree::new(&element);
        let node = element.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, room),
        );
        let mut places = Places::default();
        element
            .as_widget_mut()
            .operate(&mut tree, Layout::new(&node), &renderer, &mut places);
        let card = places.of(BOX_ID);
        assert!(
            within(card, Rectangle::with_size(room)),
            "{size}: {card:?} in {room:?}"
        );
        let (view, content, _) = places.scroll.expect("the part that scrolls");
        assert!(content > view.height, "{size}: nothing to scroll");
        assert!(
            view.height >= look::TEXT,
            "{size}: no line is seen: {view:?}"
        );
        let pixels = picture(&element, &tree, &node, &mut renderer, room);
        for id in [CANCEL_ID, ACCEPT_ID] {
            let answer = places.of(id);
            assert!(within(answer, card), "{size} {id}: {answer:?} in {card:?}");
            assert!(
                answer.height >= look::TARGET,
                "{size} {id}: cut to {answer:?}"
            );
            assert!(
                view.y + view.height <= answer.y + 0.5,
                "{size} {id}: {view:?} lies under {answer:?}"
            );
            assert!(drawn_in(&pixels, answer) > 20, "{size} {id}: not drawn");
        }

        // The keyboard brings the field and the check box into view.
        for stop in [Stop::Tick, Stop::Field] {
            let mut reveal = reveal(stop).expect("a place to bring into view");
            element
                .as_widget_mut()
                .operate(&mut tree, Layout::new(&node), &renderer, &mut reveal);
            if let Outcome::Chain(mut scroll) = Operation::<()>::finish(&reveal) {
                element.as_widget_mut().operate(
                    &mut tree,
                    Layout::new(&node),
                    &renderer,
                    scroll.as_mut(),
                );
            }
            let mut places = Places::default();
            element
                .as_widget_mut()
                .operate(&mut tree, Layout::new(&node), &renderer, &mut places);
            let (view, _, gone) = places.scroll.expect("the part that scrolls");
            let id = if stop == Stop::Field {
                FIELD_ID
            } else {
                super::TICK_ID
            };
            let mut place = places.of(id);
            place.y -= gone;
            // Its top, where it is higher than the part that scrolls.
            assert!(
                place.y >= view.y - 0.5 &&
                    (place.y + place.height <= view.y + view.height + 0.5 ||
                        place.height > view.height),
                "{size} {stop:?}: {place:?} is not in {view:?}"
            );
        }
    }
}

#[test]
fn a_box_lies_over_an_open_list_and_none_opens_over_it() {
    let ask = |number| {
        Some(crate::engine::SelectAsk {
            number,
            groups: vec![crate::select::Group {
                label: None,
                options: vec![crate::select::Choice {
                    label: "One".to_owned(),
                    disabled: false,
                }],
            }],
            selected: vec![0],
            multiple: false,
            menu: None,
            area: crate::engine::InputArea {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 20.0,
                secret: false,
            },
        })
    };
    let mut app = window();
    let _ = app.follow_select_of(Some(1), ask(1));
    assert!(app.select.is_some());
    let _ = app.follow_page_message_of(message(1, Kind::Confirm));
    assert!(app.select.is_none());
    assert_eq!(app.focus, Focus::Message(Stop::Accept));
    let _ = app.set_focus(Focus::Page);
    let _ = app.follow_select_of(Some(2), ask(2));
    assert!(app.select.is_none());
}

#[test]
fn a_colour_is_pressed_or_typed_and_ok_wants_one() {
    let mut app = window();
    let _ = app.follow_page_message_of(Some(colour_box(1, "#000000")));
    assert_eq!(app.focus, Focus::Message(Stop::Field));
    let _ = app.message_swatch(4);
    assert_eq!(app.page_message.as_ref().expect("the box").value, "#ff0000");
    assert_eq!(app.focus, Focus::Message(Stop::Swatch(4)));
    let _ = app.message_typed("#ff");
    let _ = app.answer_shown_message(true);
    assert!(app.page_message.is_some(), "OK with no colour");
    let _ = app.answer_shown_message(false);
    assert!(app.page_message.is_none());
    assert_eq!(app.focus, Focus::Page);
}
