// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The places of the entries in the menu of a row, as a screen reader is told them (issue
//! #2371). The menu hangs over the page, so the look at the window reaches it by the road of
//! Iced's `UserInterface`. It needs no display and no engine.

use iced::Pixels;
use iced::advanced::widget::operation::black_box;
use iced_runtime::user_interface::{Cache, UserInterface};

use super::windows::{Scoped, mark, marked};
use super::*;
use crate::history::describe::describe;
use crate::history::model::History;
use crate::history_view;
use crate::look::{Colours, Scheme, System, Variant};

#[test]
fn the_entries_of_a_row_menu_are_under_its_button() {
    let room = Size::new(900.0, 540.0);
    let mut page = HistoryPage::new(History::default(), None);
    page.now = 1_800_000_000;
    let address = "https://example.org/guide";
    page.visit(address, Some("Guide"), page.now - 60);
    page.click(HistoryStop::More(address.to_owned()));
    let items = describe(&page);
    let more = items
        .iter()
        .position(|item| item.stop == Some(HistoryStop::More(address.to_owned())))
        .expect("the dots of the row");
    let entries: Vec<usize> = (0..items.len())
        .filter(|index| {
            matches!(
                items[*index].stop,
                Some(HistoryStop::NewTab(_) | HistoryStop::DeleteSite(_))
            )
        })
        .collect();
    assert_eq!(entries.len(), 2, "the menu is open");

    let mut renderer =
        crate::drawing::processor_renderer(crate::fonts::REGULAR, Pixels(look::TEXT));
    let paint = Paint::new(Colours::new(
        Scheme::Fjord,
        Variant::Light,
        &System::default(),
    ));
    let view = history_view::page(
        paint,
        &page,
        &items,
        Message::HistoryAct,
        true,
        None,
        history_view::Around {
            narrow: false,
            scale: 1.0,
            close: Message::HistoryMenuClose,
        },
    );
    let mut window = UserInterface::build(view, room, Cache::default(), &mut renderer);
    let mut survey = Survey {
        wanted: (0..items.len())
            .map(|index| (history_view::item_id(index), Part::History(index)))
            .collect(),
        found: Surveyed::default(),
        scrolled: Default::default(),
        scroll: 0.0,
        side_scroll: 0.0,
        side_items: Default::default(),
        narrow: false,
        tab_scroll: 0.0,
        question_scroll: 0.0,
        areas: Default::default(),
    };
    window.operate(&renderer, &mut black_box(&mut survey));
    let place = |index: usize| {
        *survey
            .found
            .parts
            .get(&Part::History(index))
            .unwrap_or_else(|| panic!("no place for {:?}", items[index].name))
    };
    let button = place(more);
    for index in entries {
        let entry = place(index);
        assert!(entry.y0 >= button.y1, "{entry:?} under {button:?}");
        assert!(
            entry.x0 < button.x0 && entry.x1 >= button.x0,
            "{entry:?} hangs from {button:?}"
        );
        assert!(entry.width() < f64::from(look::LIST_MENU_WIDTH));
    }
}

/// The same in the whole window, as the program has it: the look is that of one window alone
/// (`Scoped`), and Iced goes through the windows one after the other.
#[test]
fn the_window_finds_the_entries_of_a_row_menu() {
    let system = System {
        dark: false,
        contrast: None,
    };
    let room = Size::new(900.0, 650.0);
    let address = "https://example.org/guide";
    // The window's own typeface, loaded here: otherwise the widths of the texts depend on
    // whether another test of this process has loaded it, also while this one runs.
    for bytes in [crate::fonts::REGULAR_BYTES, crate::fonts::BOLD_BYTES] {
        iced::advanced::graphics::text::font_system()
            .write()
            .expect("the fonts")
            .load_font(std::borrow::Cow::Borrowed(bytes));
    }
    // One time for both windows (issue #2571): the text of a time is not as wide for every
    // minute, and the places in the two windows are compared.
    let now = 1_800_000_000;
    let open = |visited: u64| {
        let mut app = App::without_engine(Options::default(), system).0;
        app.history.keeping = true;
        app.history.visit(address, Some("Guide"), visited);
        app.show_history();
        let _ = app.update(Message::HistoryAct(HistoryStop::More(address.to_owned())));
        // The window read the clock for its list: make the list again for the time of the test.
        app.history.now = now;
        app.history_items = describe(&app.history);
        app
    };
    let apps = [open(now - 60), open(now - 60)];
    let ids = [window::Id::unique(), window::Id::unique()];
    let items = &apps[0].history_items;
    let entries: Vec<usize> = (0..items.len())
        .filter(|index| {
            matches!(
                items[*index].stop,
                Some(HistoryStop::NewTab(_) | HistoryStop::DeleteSite(_))
            )
        })
        .collect();
    assert_eq!(entries.len(), 2, "the menu is open");

    let mut renderer =
        crate::drawing::processor_renderer(crate::fonts::REGULAR, Pixels(look::TEXT));
    // What a look finds that is for the window `of`, when Iced has the windows `open`.
    let mut look_at = |of: usize, open: &[usize]| {
        let mut operation = Scoped::new(mark(ids[of]), Box::new(apps[of].look_at_window()));
        for window in open {
            let view = marked(ids[*window], apps[*window].view());
            UserInterface::build(view, room, Cache::default(), &mut renderer)
                .operate(&renderer, &mut black_box(&mut operation));
        }
        match operation.finish() {
            Outcome::Some(found) => found.parts,
            _ => panic!("the look has no answer"),
        }
    };
    let own = look_at(0, &[0]);
    for index in &entries {
        assert!(
            own.contains_key(&Part::History(*index)),
            "no place for {:?}",
            items[*index].name
        );
    }
    // Nothing of a window that comes before or after it, neither of its tree nor of its menu.
    assert_eq!(look_at(0, &[0, 1]), own);
    assert_eq!(look_at(1, &[0, 1]), own);
    assert!(look_at(0, &[1]).is_empty());
}
