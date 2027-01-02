// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which rings are drawn after a key and after a press of the pointer (issue #730). The widgets
//! are built as the window builds them, and the rings that are lit are counted as they are styled.

use iced::widget::text_editor;

use crate::bookmarks::model::Bookmarks;
use crate::bookmarks::page as bookmarks_page;
use crate::group_row::{self, Sizes, Strip};
use crate::history::model::History;
use crate::history::page as history_page;
use crate::icons::Icon;
use crate::look::{self, Colours, Scheme, System, Variant};
use crate::paint::{LIT, Paint};
use crate::report_page::{ReportPage, Stop as ReportStop};
use crate::settings::describe::describe;
use crate::settings::keys::Keymap;
use crate::settings::page::{Facts, Key, ListButton, OpenAt, Page, Stop};
use crate::settings::place;
use crate::settings::profile::{Context, Profile};
use crate::settings::tree::Cat;
use crate::tab::group::Colour;
use crate::{bookmarks_view, group_view, history_view, report_view, settings_view, tab_view};

fn paint(rings: bool) -> Paint {
    Paint::new(Colours::new(
        Scheme::Fjord,
        Variant::Light,
        &System::default(),
    ))
    .with_rings(rings)
}

/// How many rings were lit while `build` made its widgets.
fn lit(build: impl FnOnce()) -> usize {
    LIT.set(0);
    build();
    LIT.get()
}

fn settings() -> Page {
    let mut profile = Profile::new(&Context::model());
    profile.lists.keep = vec!["example.org".to_owned()];
    Page::open(
        Context::model(),
        Keymap::model(),
        profile,
        Facts::default(),
        OpenAt::Menu,
    )
}

fn privacy() -> Page {
    let mut page = settings();
    page.cat = Cat::Privacy;
    page
}

fn in_settings(page: &Page, rings: bool) -> usize {
    let items = describe(page);
    lit(|| {
        let around = settings_view::Around {
            sidebar: None,
            focused: None,
            narrow: false,
            scale: 1.0,
            active: true,
            sample: Variant::Light,
            press: |_| (),
        };
        drop(settings_view::page(
            paint(rings),
            page,
            &items,
            |_| (),
            around,
        ));
    })
}

fn in_history(page: &history_page::Page, rings: bool) -> usize {
    let items = crate::history::describe::describe(page);
    lit(|| {
        drop(history_view::page(
            paint(rings),
            page,
            &items,
            |_| (),
            true,
            None,
            history_view::Around {
                narrow: false,
                scale: 1.0,
                close: (),
            },
        ));
    })
}

fn in_bookmarks(page: &bookmarks_page::Page, rings: bool) -> usize {
    let items = crate::bookmarks::describe::describe(page);
    lit(|| {
        drop(bookmarks_view::page(
            paint(rings),
            page,
            &items,
            |_| (),
            true,
            None,
            bookmarks_view::Around {
                narrow: false,
                scale: 1.0,
                close: (),
            },
        ));
    })
}

#[test]
fn a_text_field_of_settings_keeps_its_ring_after_a_click() {
    let search = settings();
    assert_eq!(search.focus, Stop::Search);
    let mut adding = privacy();
    adding.click_list_button("site_data.keep_for_sites", ListButton::Add);
    assert!(adding.adding.is_some());
    let mut placing = privacy();
    placing.click(Stop::Thing(place::ID));
    assert!(placing.placing.is_some());
    for page in [&search, &adding, &placing] {
        for rings in [true, false] {
            assert_eq!(in_settings(page, rings), 1, "{:?}, {rings}", page.focus);
        }
    }
    // A town that the arrows are on is no field: its ring is for the keyboard.
    placing.type_place("Os");
    placing.press(Key::Down);
    assert_eq!(in_settings(&placing, true), 1);
    assert_eq!(in_settings(&placing, false), 0);
}

#[test]
fn after_a_click_an_empty_list_of_settings_has_no_ring() {
    let mut page = privacy();
    page.focus_stop(Stop::Thing("blocking.off_for_sites"));
    assert!(page.buttons_of("blocking.off_for_sites").is_empty());
    assert_eq!(in_settings(&page, true), 1);
    assert_eq!(in_settings(&page, false), 0);
}

#[test]
fn after_a_click_history_has_a_ring_on_its_field_only() {
    let mut page = history_page::Page::new(History::default(), None);
    page.now = 1_800_000_000;
    page.visit("https://example.org/", Some("Example"), 1_800_000_000 - 60);
    page.visit("https://example.com/", Some("Other"), 1_800_000_000 - 30);
    // The list, the menu of a row, and the list with the bar that offers "Undo".
    let row = |page: &history_page::Page, wanted: fn(&history_page::Stop) -> bool| {
        page.stops().into_iter().find(&wanted).expect("a row")
    };
    let mut menu = page.copy();
    menu.click(row(&menu, |stop| {
        matches!(stop, history_page::Stop::More(_))
    }));
    let mut deleted = page.copy();
    deleted.click(row(&deleted, |stop| {
        matches!(stop, history_page::Stop::Delete(_))
    }));
    assert!(deleted.stops().contains(&history_page::Stop::Undo));
    for mut page in [page, menu, deleted] {
        for _ in 0..page.stops().len() {
            let field = page.focus == history_page::Stop::Search;
            assert_eq!(in_history(&page, true), 1, "{:?}", page.focus);
            assert_eq!(
                in_history(&page, false),
                usize::from(field),
                "{:?}",
                page.focus
            );
            page.press(history_page::Key::Tab);
        }
    }
}

#[test]
fn after_a_click_the_bar_has_no_ring() {
    for variant in [Variant::Light, Variant::Dark] {
        let colours = Colours::new(Scheme::Fjord, variant, &System::default());
        let clicked = Paint::new(colours).with_rings(false);
        let drawn = clicked.bar_ring(true)(&iced::Theme::Light);
        assert_eq!(drawn.border.color, iced::Color::TRANSPARENT, "{variant:?}");
    }
}

#[test]
fn after_a_click_bookmarks_have_a_ring_on_a_field_only() {
    let mut bookmarks = Bookmarks::default();
    bookmarks.add_link(&[], "Example", "https://example.org/", 1);
    let filled = bookmarks_page::Page::new(bookmarks, None);
    let mut import = filled.copy();
    import.click(bookmarks_page::Stop::Import);
    let mut edit = filled.copy();
    edit.click(bookmarks_page::Stop::More(vec![0]));
    edit.click(bookmarks_page::Stop::Edit(vec![0]));
    let mut fields = 0;
    for mut page in [filled, import, edit] {
        for _ in 0..page.stops().len() {
            let field = matches!(
                page.focus,
                bookmarks_page::Stop::Search |
                    bookmarks_page::Stop::File |
                    bookmarks_page::Stop::Name |
                    bookmarks_page::Stop::Address
            );
            fields += usize::from(field);
            assert_eq!(in_bookmarks(&page, true), 1, "{:?}", page.focus);
            assert_eq!(
                in_bookmarks(&page, false),
                usize::from(field),
                "{:?}",
                page.focus
            );
            page.press(bookmarks_page::Key::Tab);
        }
    }
    // The search field of each of the three, the field of the file, and the two of the form.
    assert_eq!(fields, 6);
}

#[test]
fn after_a_click_the_report_has_a_ring_on_its_two_fields_only() {
    let screen = ReportPage::new(crate::broken::report::Facts::browser(
        "1.4.2",
        "windows-x86_64",
    ))
    .screen();
    let report = text_editor::Content::with_text(&screen.text);
    let build = |index, rings| {
        lit(|| {
            drop(report_view::page(
                paint(rings),
                &screen,
                Some(index),
                &report,
                report_view::Handlers {
                    choose: |_| (),
                    tick: |_| (),
                    describe: |_| (),
                    edit: |_| (),
                    press: |_| (),
                },
                1.0,
            ));
        })
    };
    let mut fields = 0;
    for (index, stop) in screen.stops.iter().enumerate() {
        let field = matches!(stop, ReportStop::Describe | ReportStop::Text);
        fields += usize::from(field);
        assert_eq!(build(index, true), 1, "{stop:?}");
        assert_eq!(build(index, false), usize::from(field), "{stop:?}");
    }
    assert_eq!(fields, 2);
}

#[test]
fn a_tab_and_the_button_after_the_tabs_have_a_ring_for_the_keyboard_only() {
    let labels = ["One".to_owned()];
    let marks = [tab_view::Mark {
        icon: Icon::NewTab,
        site: None,
        camera: false,
    }];
    // The one tab is in a group, so that the row has its label too.
    let groups = [group_view::Label {
        group: 1,
        colour: Colour::Blue,
        folded: false,
        words: "Work".to_owned(),
        whole: None,
        width: 60.0,
    }];
    let entries = group_row::entries([Some(1)].into_iter(), |_| Some((60.0, false)));
    let strip = Strip::new(
        &entries,
        Sizes {
            room: 600.0,
            pad: look::RING_WIDTH,
            inside: look::GROUP_PAD,
            least: look::TAB_MIN_WIDTH,
            most: look::TAB_MAX_WIDTH,
        },
    );
    let handlers = tab_view::Handlers {
        moved: |_| (),
        pressed: (),
        released: (),
        middle: (),
        close: |_| (),
        scrolled: |_| (),
        open: (),
        left: (),
        context: (),
        tab_context: (),
    };
    for (keyboard, button_keyboard, label_keyboard) in [
        (Some(0), false, None),
        (None, true, None),
        (None, false, Some(1)),
    ] {
        for rings in [true, false] {
            let tabs = tab_view::Tabs {
                labels: &labels,
                ids: &[1],
                room: 600.0,
                shown: 0,
                keyboard,
                button_keyboard,
                scale: 1.0,
                marks: &marks,
                pointed: None,
                hints: true,
                groups: &groups,
                label_keyboard,
                marked: None,
                lifted: None,
            };
            let count = lit(|| {
                drop(tab_view::tab_row(paint(rings), &tabs, &strip, &handlers));
            });
            assert_eq!(
                count,
                usize::from(rings),
                "{keyboard:?}, {label_keyboard:?}, {rings}"
            );
        }
    }
    // What a dragged tab is held on is marked by the pointer, so without the keyboard's rings
    // too (rule GR5 of `tab-groups.md`).
    for marked in [group_row::Hit::Tab(0), group_row::Hit::Label(1)] {
        let tabs = tab_view::Tabs {
            labels: &labels,
            ids: &[1],
            room: 600.0,
            shown: 0,
            keyboard: None,
            button_keyboard: false,
            scale: 1.0,
            marks: &marks,
            pointed: None,
            hints: true,
            groups: &groups,
            label_keyboard: None,
            marked: Some(marked),
            lifted: None,
        };
        let count = lit(|| {
            drop(tab_view::tab_row(paint(false), &tabs, &strip, &handlers));
        });
        assert_eq!(count, 1, "{marked:?}");
    }
}

#[test]
fn the_arrows_of_settings_move_the_keyboards_place_and_typing_does_not() {
    // From one stop to the next.
    let mut page = settings();
    let before = page.keyboard_place();
    page.press(Key::Tab);
    assert!(page.keyboard_place() != before, "the next stop");

    // The categories.
    let mut page = settings();
    page.focus_stop(Stop::Categories);
    let before = page.keyboard_place();
    page.press(Key::Down);
    assert!(page.keyboard_place() != before, "categories");

    // The two modes.
    let mut page = privacy();
    page.focus_stop(Stop::Thing("protection.mode"));
    let before = page.keyboard_place();
    page.press(Key::Down);
    assert!(page.keyboard_place() != before, "modes");

    // A list that opens: opening it, and the next value.
    let mut page = settings();
    page.cat = Cat::Appearance;
    page.focus_stop(Stop::Thing("appearance.theme"));
    let closed = page.keyboard_place();
    page.press(Key::AltDown);
    assert!(page.open);
    let open = page.keyboard_place();
    assert!(open != closed, "a list that was opened");
    page.press(Key::Down);
    assert!(page.keyboard_place() != open, "an open list");

    // The buttons of a list.
    let mut page = privacy();
    page.focus_stop(Stop::Thing("site_data.keep_for_sites"));
    let before = page.keyboard_place();
    page.press(Key::Down);
    assert!(page.keyboard_place() != before, "the buttons of a list");

    // The towns, and typing before them.
    let mut page = privacy();
    page.click(Stop::Thing(place::ID));
    let before = page.keyboard_place();
    page.type_place("Os");
    assert!(page.keyboard_place() == before, "typing a town");
    page.press(Key::Down);
    assert!(page.keyboard_place() != before, "the towns");

    let mut page = settings();
    let before = page.keyboard_place();
    page.type_search("block");
    assert!(page.keyboard_place() == before, "typing a search");
}
