// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The cards of a category, laid out and pressed as in the window.

use iced::advanced::layout::Layout;
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Shell, clipboard, layout};
use iced::{Event, Font, Pixels, Point, Rectangle, Size, mouse, touch};

use super::*;
use crate::look::{Colours, Scheme, System, Variant};
use crate::settings::describe::describe;
use crate::settings::keys::Keymap;
use crate::settings::page::{Facts, OpenAt};
use crate::settings::profile::{Context, Profile};
use crate::settings::proxy;
use crate::settings::tree::Cat;

const WIDTH: f32 = 700.0;
const HEIGHT: f32 = 3000.0;

/// The place of each item that has a widget.
struct Places {
    items: usize,
    found: Vec<(usize, Rectangle)>,
}

impl Operation for Places {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        let Some(id) = id else { return };
        if let Some(index) = (0..self.items).find(|index| *id == item_id(*index)) {
            self.found.push((index, bounds));
        }
    }
}

/// Lays the cards of a category out, gives the events of a finger at a point, and says what
/// was sent.
fn cards(items: &[Item], at: Option<Point>) -> (Vec<Act>, Places) {
    let paint = Paint::new(Colours::new(
        Scheme::Fjord,
        Variant::Light,
        &System::default(),
    ));
    let widgets = items
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            // What the page draws of an item, as far as a press is concerned: a switch, or a
            // box of the item's size under its id.
            let widget: Element<'_, Act> = match entry.kind {
                Kind::Switch { on } => switch(
                    paint,
                    on,
                    entry.value.clone(),
                    false,
                    entry.act.clone(),
                    &entry.name,
                ),
                Kind::Button => button(text(entry.label.clone()))
                    .on_press(entry.act.clone())
                    .into(),
                _ => text(entry.name.clone()).into(),
            };
            (entry.region == Region::Main && drawn(entry))
                .then(|| Element::from(container(widget).id(item_id(index))))
        })
        .collect();
    let mut page: Element<'_, Act> = column(cards_of(paint, items, widgets, |act| act, None))
        .width(Fill)
        .into();
    let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(16.0));
    let mut tree = Tree::new(&page);
    let limits = layout::Limits::new(Size::ZERO, Size::new(WIDTH, HEIGHT));
    let node = page.as_widget_mut().layout(&mut tree, &renderer, &limits);
    let mut places = Places {
        items: items.len(),
        found: Vec::new(),
    };
    page.as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut places);
    let mut said = Vec::new();
    if let Some(position) = at {
        let id = touch::Finger(1);
        for event in [
            touch::Event::FingerPressed { id, position },
            touch::Event::FingerLifted { id, position },
        ] {
            let mut shell = Shell::new(&mut said);
            page.as_widget_mut().update(
                &mut tree,
                &Event::Touch(event),
                Layout::new(&node),
                mouse::Cursor::Available(position),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(Size::new(WIDTH, HEIGHT)),
            );
        }
    }
    (said, places)
}

fn opened() -> Page {
    let context = Context::model();
    let profile = Profile::new(&context);
    Page::open(
        context,
        Keymap::model(),
        profile,
        Facts::default(),
        OpenAt::Menu,
    )
}

fn general() -> Vec<Item> {
    describe(&opened())
}

fn place(places: &Places, index: usize) -> Rectangle {
    places
        .found
        .iter()
        .find(|(at, _)| *at == index)
        .expect("a place")
        .1
}

#[test]
fn a_tap_anywhere_on_the_row_of_a_setting_turns_its_switch() {
    let items = general();
    let (_, places) = cards(&items, None);
    let mut switches = 0;
    for (index, item) in items.iter().enumerate() {
        if !matches!(item.kind, Kind::Switch { .. }) {
            continue;
        }
        switches += 1;
        let drawn = place(&places, index);
        // On the switch itself, and at the far left of its row, where the name is.
        for x in [drawn.x + drawn.width - 20.0, 30.0] {
            let (said, _) = cards(&items, Some(Point::new(x, drawn.center_y())));
            assert_eq!(
                said,
                std::slice::from_ref(&item.act),
                "{} at {x}",
                item.name
            );
        }
    }
    assert!(switches > 0, "General has a switch");
}

#[test]
fn a_tap_anywhere_on_the_row_of_a_palette_chooses_it() {
    let mut appearance = opened();
    appearance.show_category(Cat::Appearance);
    let items = describe(&appearance);
    let (_, places) = cards(&items, None);
    let mut palettes = 0;
    for (index, item) in items.iter().enumerate() {
        if !matches!(item.act, Act::Choose("appearance.palette", _)) {
            continue;
        }
        palettes += 1;
        let drawn = place(&places, index);
        for x in [30.0, WIDTH - 30.0] {
            let (said, _) = cards(&items, Some(Point::new(x, drawn.center_y())));
            assert_eq!(
                said,
                std::slice::from_ref(&item.act),
                "{} at {x}",
                item.name
            );
        }
    }
    assert_eq!(palettes, 4);
}

#[test]
fn the_list_of_the_proxys_kinds_has_the_name_and_its_label_above_it() {
    let context = Context::model();
    let profile = Profile::new(&context).with_own(&[(proxy::CHOICE, proxy::MANUAL)]);
    let items = describe(&Page::open(
        context,
        Keymap::model(),
        profile,
        Facts::default(),
        OpenAt::Menu,
    ));
    let list = items
        .iter()
        .position(|item| item.stop == Some(Stop::Thing(proxy::SERVER)))
        .expect("the list");
    let (_, places) = cards(&items, None);
    // The same row, as any other that holds fields.
    let mut other = items;
    other[list].stop = None;
    let (_, without) = cards(&other, None);
    let room = place(&places, list).y - place(&without, list).y;
    assert!(room >= look::TEXT + look::SMALL_TEXT, "{room}");
}

#[test]
fn the_button_that_puts_all_back_begins_where_the_rest_does() {
    let items = general();
    let (_, places) = cards(&items, None);
    let reset = items
        .iter()
        .position(|item| item.stop == Some(Stop::PutAllBack))
        .expect("the button");
    let heading = items
        .iter()
        .position(|item| item.kind == Kind::Heading(2))
        .expect("a heading");
    // The button stands inside the room of its ring, which the page draws round it.
    assert_eq!(place(&places, reset).x, 0.0);
    assert_eq!(place(&places, heading).x, look::RING_WIDTH + look::RING_GAP);
}

#[test]
fn the_cards_and_the_lines_outside_them_are_in_by_the_room_of_the_ring() {
    let ring = look::RING_WIDTH + look::RING_GAP;
    let items = general();
    let (_, places) = cards(&items, None);
    let switch = items
        .iter()
        .position(|item| matches!(item.kind, Kind::Switch { .. }))
        .expect("a switch");
    // The switch stands at the end of its row, inside the card's line.
    let drawn = place(&places, switch);
    assert_eq!(
        drawn.x + drawn.width,
        WIDTH - ring - look::EDGE_WIDTH - look::ROW_SIDE
    );
    // A line that is said of the page is on no card.
    let mut line = items[switch].clone();
    line.kind = Kind::Status;
    line.stop = None;
    line.depth = 1;
    let (_, places) = cards(std::slice::from_ref(&line), None);
    assert_eq!(place(&places, 0).x, ring);
}

/// Appearance with light or dark changed by hand.
fn changed() -> Page {
    let context = Context::model();
    let profile = Profile::new(&context).with_own(&[
        ("appearance.theme", "dark"),
        ("appearance.palette", "birch"),
    ]);
    let mut page = Page::open(
        context,
        Keymap::model(),
        profile,
        Facts::default(),
        OpenAt::Menu,
    );
    page.show_category(Cat::Appearance);
    page
}

/// The places of "Colours": its sentence, the mark and "Put back" (with the room of its ring),
/// with the widgets of the window, in a page this wide; and what a tap at a point sends.
fn put_back_places(width: f32, at: Option<Point>) -> (Vec<Act>, [Rectangle; 3]) {
    put_back_places_of("appearance.theme", width, at)
}

/// The same for any setting of Appearance that is changed.
fn put_back_places_of(id: &str, width: f32, at: Option<Point>) -> (Vec<Act>, [Rectangle; 3]) {
    let page_state = changed();
    let items = describe(&page_state);
    let paint = Paint::new(Colours::new(
        Scheme::Fjord,
        Variant::Light,
        &System::default(),
    ));
    let around = Around {
        sidebar: None,
        focused: None,
        narrow: false,
        scale: 1.0,
        active: false,
        sample: Variant::Light,
        press: |_| Act::None,
    };
    let widgets = items
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            (entry.region == Region::Main)
                .then(|| item(paint, &page_state, index, entry, |act| act, &around))
                .flatten()
        })
        .collect();
    let mut page: Element<'_, Act> = column(cards_of(paint, &items, widgets, |act| act, None))
        .width(Fill)
        .into();
    let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(16.0));
    let mut tree = Tree::new(&page);
    let limits = layout::Limits::new(Size::ZERO, Size::new(width, HEIGHT));
    let node = page.as_widget_mut().layout(&mut tree, &renderer, &limits);
    let mut places = Places {
        items: items.len(),
        found: Vec::new(),
    };
    page.as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut places);
    let button = items
        .iter()
        .position(|item| matches!(item.stop, Some(Stop::PutBack(of)) if of == id))
        .expect("Put back");
    let found = [button - 2, button - 1, button].map(|index| place(&places, index));
    let mut said = Vec::new();
    if let Some(position) = at {
        let id = touch::Finger(1);
        for event in [
            touch::Event::FingerPressed { id, position },
            touch::Event::FingerLifted { id, position },
        ] {
            let mut shell = Shell::new(&mut said);
            page.as_widget_mut().update(
                &mut tree,
                &Event::Touch(event),
                Layout::new(&node),
                mouse::Cursor::Available(position),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(Size::new(width, HEIGHT)),
            );
        }
    }
    (said, found)
}

#[test]
fn the_mark_and_put_back_stand_on_the_line_of_the_sentence() {
    let (_, [sentence, mark, button]) = put_back_places(1200.0, None);
    for place in [mark, button] {
        assert!(place.x >= sentence.x + sentence.width, "{place:?}");
        assert!(
            place.y < sentence.y + sentence.height && sentence.y < place.y + place.height,
            "{sentence:?} {place:?}"
        );
    }
}

#[test]
fn what_is_said_of_the_palettes_has_the_whole_width_of_its_row() {
    let of = "appearance.palette";
    let (_, [sentence, _, button]) = put_back_places_of(of, 1200.0, None);
    // Just room for the sentence, the mark and "Put back", with as much at each side.
    let width = button.x + button.width + sentence.x + 2.0;
    let (_, [sentence, _, button]) = put_back_places_of(of, width, None);
    assert!(
        button.y < sentence.y + sentence.height,
        "{sentence:?} {button:?}"
    );
}

#[test]
fn without_room_the_mark_and_put_back_go_onto_a_line_of_their_own() {
    let width = 480.0;
    let (_, [sentence, mark, button]) = put_back_places(width, None);
    for place in [mark, button] {
        assert!(
            place.y >= sentence.y + sentence.height,
            "{sentence:?} {place:?}"
        );
        assert!(place.x + place.width <= width, "cut off: {place:?}");
    }
    // They go together.
    assert!(mark.y < button.y + button.height && button.y < mark.y + mark.height);
}

#[test]
fn a_tap_on_put_back_puts_back_and_its_area_is_large_enough() {
    // On the line of the sentence, and on a line of its own, where no sentence makes it high.
    for width in [700.0, 480.0] {
        let (_, [_, _, button]) = put_back_places(width, None);
        // The place is that of the button with the room of its ring round it.
        let ring = look::RING_WIDTH + look::RING_GAP;
        assert!(button.width - 2.0 * ring >= 24.0, "{button:?}");
        assert!(button.height - 2.0 * ring >= 24.0, "{button:?}");
        // No higher either: a link that fills the height it is given lies over its neighbours.
        assert!(
            button.height - 2.0 * ring <= look::TARGET + 0.5,
            "{button:?}"
        );
        for at in [
            button.center(),
            Point::new(button.x + ring + 1.0, button.y + ring + 1.0),
            Point::new(
                button.x + button.width - ring - 1.0,
                button.y + button.height - ring - 1.0,
            ),
        ] {
            let (said, _) = put_back_places(width, Some(at));
            assert_eq!(
                said,
                [Act::Press(Stop::PutBack("appearance.theme"))],
                "{at:?}"
            );
        }
    }
}

/// The Search category of the window, laid out in the room under the toolbar of a window of
/// this size: the places of the items.
fn search_page(page: &Page, items: &[Item], size: Size, at: Option<Point>) -> (Vec<Act>, Places) {
    let paint = Paint::new(Colours::new(
        Scheme::Fjord,
        Variant::Light,
        &System::default(),
    ));
    let around = Around {
        sidebar: None,
        focused: None,
        narrow: false,
        scale: 1.0,
        active: false,
        sample: Variant::Light,
        press: |_| Act::None,
    };
    let mut drawn: Element<'_, Act> = super::page(paint, page, items, |act| act, around);
    let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(16.0));
    let mut tree = Tree::new(&drawn);
    let limits = layout::Limits::new(Size::ZERO, size);
    let node = drawn.as_widget_mut().layout(&mut tree, &renderer, &limits);
    let mut places = Places {
        items: items.len(),
        found: Vec::new(),
    };
    drawn
        .as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut places);
    let mut said = Vec::new();
    if let Some(position) = at {
        let id = touch::Finger(1);
        for event in [
            touch::Event::FingerPressed { id, position },
            touch::Event::FingerLifted { id, position },
        ] {
            let mut shell = Shell::new(&mut said);
            drawn.as_widget_mut().update(
                &mut tree,
                &Event::Touch(event),
                Layout::new(&node),
                mouse::Cursor::Available(position),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(size),
            );
        }
    }
    (said, places)
}

/// Issue #2689: all nine engines are in view in a window 800 high.
#[test]
fn all_nine_engines_fit_into_a_window_800_high() {
    // A private window has one line more over the category.
    for private in [false, true] {
        nine_engines_fit(private);
    }
}

fn nine_engines_fit(private: bool) {
    let context = crate::settings::window::context();
    let profile = Profile::new(&context);
    let mut page = Page::open(
        context,
        Keymap::model(),
        profile,
        Facts {
            private,
            ..Facts::default()
        },
        OpenAt::Menu,
    );
    page.show_category(Cat::Search);
    let items = describe(&page);
    let height = 800.0 - look::CHROME_HEIGHT as f32;
    let size = Size::new(1280.0, height);
    let (_, places) = search_page(&page, &items, size, None);
    let mut engines = 0;
    for (index, item) in items.iter().enumerate() {
        if !matches!(item.act, Act::Choose("search.engine", _)) {
            continue;
        }
        engines += 1;
        let row = place(&places, index);
        let details = place(&places, index + 1);
        let bottom = (row.y + row.height).max(details.y + details.height);
        // The page keeps its padding clear under what scrolls.
        assert!(
            bottom <= height - look::PAGE_PADDING,
            "{} ends at {bottom} of {height}",
            item.name
        );
        // A press on the row's head chooses the engine, one on "Details" does nothing else.
        for (part, act) in [(row, &item.act), (details, &items[index + 1].act)] {
            let (said, _) = search_page(&page, &items, size, Some(part.center()));
            assert_eq!(said, std::slice::from_ref(act), "{}", item.name);
        }
    }
    assert_eq!(engines, 9);
}
