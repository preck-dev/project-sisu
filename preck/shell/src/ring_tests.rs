// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Every stop of the keyboard on the pages that use the search field and the rings of the
//! settings page draws exactly one ring (issue #724). The pages are built as the window builds
//! them, in every look, and the rings that are lit are counted as they are styled.
//!
//! The rings here are those after a key (`Paint::new` draws them). What is left of them after a
//! press of the pointer (issue #730) is counted in `focus_ring_tests.rs`.

use iced::advanced::layout::{Layout, Limits};
use iced::advanced::widget::operation::Operation;
use iced::advanced::widget::{Id, Tree};
use iced::{Element, Font, Pixels, Rectangle, Size};

use crate::bookmarks::model::Bookmarks;
use crate::bookmarks::page as bookmarks_page;
use crate::history::model::History;
use crate::history::page as history_page;
use crate::look::{self, Colours, Scheme, System, Variant};
use crate::paint::{LIT, Paint};
use crate::settings::describe::{Kind, describe};
use crate::settings::keys::Keymap;
use crate::settings::page::{Facts, Key, ListButton, OpenAt, Page, Stop};
use crate::settings::profile::{Answer, Context, Profile, change};
use crate::settings::tree::Cat;
use crate::settings::{place, tree};
use crate::sidebar::{Current, Sidebar};
use crate::{bookmarks_view, history_view, settings_view, sidebar_view};

fn looks() -> Vec<Paint> {
    [Scheme::Fjord, Scheme::Birch, Scheme::Aurora, Scheme::Kaamos]
        .into_iter()
        .flat_map(|scheme| {
            Variant::ALL
                .map(|variant| Paint::new(Colours::new(scheme, variant, &System::default())))
        })
        .collect()
}

/// How many rings were lit while `build` made its widgets.
fn lit(build: impl FnOnce()) -> usize {
    LIT.set(0);
    build();
    LIT.get()
}

fn sidebar(current: Current) -> Sidebar {
    Sidebar {
        current,
        bookmarks: 1,
        downloads: 1,
        version: "1.0".to_owned(),
    }
}

/// The page as it is now draws one ring, in every look, wide and narrow.
fn one_ring(page: &Page, seen: &mut Vec<Stop>) {
    let items = describe(page);
    for paint in looks() {
        for narrow in [false, true] {
            let count = lit(|| {
                let around = settings_view::Around {
                    sidebar: Some(sidebar(Current::Settings)),
                    focused: None,
                    narrow,
                    scale: 1.0,
                    active: true,
                    sample: Variant::Light,
                    press: |_| (),
                };
                drop(settings_view::page(paint, page, &items, |_| (), around));
            });
            assert_eq!(
                count, 1,
                "{:?} on {:?}, search {:?}, open {}, button {}, on {:?}, narrow {narrow}",
                page.focus, page.cat, page.text, page.open, page.inside, page.on,
            );
        }
    }
    seen.push(page.focus);
}

/// Goes once round the page with Tab, and at each stop through what the arrows reach.
fn round(page: &mut Page, seen: &mut Vec<Stop>) {
    for _ in 0..page.stops().len() {
        one_ring(page, seen);
        match page.focus {
            Stop::Thing(id) if id != place::ID => {
                // A list that opens, closed and open, on each of its values; each button of a
                // list; each of the two modes.
                page.press(Key::AltDown);
                for _ in 0..12 {
                    page.press(Key::Down);
                    one_ring(page, seen);
                }
                if page.open {
                    page.press(Key::Escape);
                    one_ring(page, seen);
                }
            },
            _ => {},
        }
        page.press(Key::Tab);
    }
}

fn page(profile: Profile) -> Page {
    Page::open(
        Context::model(),
        Keymap::model(),
        profile,
        Facts::default(),
        OpenAt::Menu,
    )
}

fn empty() -> Profile {
    Profile::new(&Context::model())
}

fn filled() -> Profile {
    let mut profile = empty();
    profile.lists.keep = vec!["example.org".to_owned()];
    profile.lists.off_sites = vec!["example.com".to_owned()];
    profile.lists.answers = vec![Answer {
        host: "example.org".to_owned(),
        what: "Camera".to_owned(),
        state: "blocked".to_owned(),
        last_use: None,
        source: None,
    }];
    profile
}

#[test]
fn every_stop_of_settings_draws_one_ring() {
    let mut seen = Vec::new();
    for profile in [empty(), filled()] {
        for cat in Cat::ALL {
            let mut p = page(profile.clone());
            p.cat = cat;
            round(&mut p, &mut seen);
        }
        // Results of a search, also one that finds nothing, and what can send something.
        for text in ["block", "put all settings back", "zzzz"] {
            let mut p = page(profile.clone());
            p.type_search(text);
            round(&mut p, &mut seen);
        }
        let mut p = page(profile.clone());
        p.show_leaves();
        round(&mut p, &mut seen);
    }
    for stop in [
        Stop::Search,
        Stop::Filter,
        Stop::Categories,
        Stop::PutAllBack,
        Stop::FoundButton,
        Stop::Thing("blocking.off_for_sites"),
        Stop::Thing("site_data.keep_for_sites"),
        Stop::Thing("keys.changed"),
    ] {
        assert!(seen.contains(&stop), "{stop:?} was not reached");
    }
}

#[test]
fn every_stop_of_what_opens_on_settings_draws_one_ring() {
    let mut seen = Vec::new();
    // The question before a list is emptied, and the field that adds a site.
    let mut p = page(filled());
    p.cat = Cat::Privacy;
    p.click_list_button("blocking.off_for_sites", ListButton::RemoveAll);
    assert!(p.question.is_some());
    round(&mut p, &mut seen);
    let mut p = page(filled());
    p.cat = Cat::Privacy;
    p.click_list_button("site_data.keep_for_sites", ListButton::Add);
    assert!(p.adding.is_some());
    one_ring(&p, &mut seen);
    // The field of the place, and a town that the arrows are on.
    let mut p = page(empty());
    p.cat = Cat::Privacy;
    p.click(Stop::Thing(place::ID));
    p.type_place("Os");
    one_ring(&p, &mut seen);
    p.press(Key::Down);
    assert!(
        describe(&p)
            .iter()
            .any(|item| matches!(item.kind, Kind::Button) && item.stop == Some(p.focus))
    );
    one_ring(&p, &mut seen);
    // The question before all settings are put back, its box, and "Undo" after it.
    let changed = change(&Context::model(), &filled(), "appearance.theme", "dark").after;
    let mut p = page(changed);
    p.click(Stop::PutAllBack);
    assert!(p.question.is_some());
    round(&mut p, &mut seen);
    p.focus_stop(Stop::Yes);
    p.press(Key::Enter);
    assert!(p.undo.is_some());
    round(&mut p, &mut seen);
    // "Put back" beside a changed setting, and the view of the two new switches.
    let mut p =
        Page::open_two_new_settings(Context::model(), Keymap::model(), empty(), Facts::default());
    round(&mut p, &mut seen);
    for stop in [Stop::Cancel, Stop::Yes, Stop::Undo, Stop::Done] {
        assert!(seen.contains(&stop), "{stop:?} was not reached");
    }
    assert!(
        tree::CHECKS
            .iter()
            .all(|id| seen.contains(&Stop::Thing(id)))
    );
}

/// Every setting of this build given by hand a value that is not its usual one, as a person can
/// write it in `settings.json`.
fn all_changed(context: &Context) -> Profile {
    let mut profile = Profile::new(context);
    for thing in tree::shown_things().filter(|thing| thing.is_setting() && !thing.no_usual) {
        let usual = profile.usual(context, thing);
        let other = context
            .values_of(thing)
            .into_iter()
            .map(|(stored, _)| stored)
            .find(|stored| !thing.free && Some(stored) != usual.as_ref())
            .unwrap_or_else(|| "by hand".to_owned());
        profile.own.insert(thing.id.to_owned(), other);
    }
    profile
}

/// The changed settings of every category, in a build with everything and in this browser's own
/// (issue #1024): each stop draws its ring, "Put back" among them, and there is no button
/// without its stop. A setting that the build does not show has neither.
#[test]
fn every_stop_beside_a_changed_setting_draws_one_ring() {
    for context in [Context::model(), crate::settings::window::context()] {
        let profile = all_changed(&context);
        let mut seen = Vec::new();
        for cat in Cat::ALL {
            let mut p = Page::open(
                context.clone(),
                Keymap::model(),
                profile.clone(),
                Facts::default(),
                OpenAt::Menu,
            );
            p.cat = cat;
            round(&mut p, &mut seen);
            let buttons: Vec<Stop> = describe(&p)
                .iter()
                .filter_map(|item| item.stop)
                .filter(|stop| matches!(stop, Stop::PutBack(_)))
                .collect();
            let stops: Vec<Stop> = p
                .stops()
                .into_iter()
                .filter(|stop| matches!(stop, Stop::PutBack(_)))
                .collect();
            assert_eq!(buttons, stops, "{cat:?}");
        }
        for thing in tree::shown_things().filter(|thing| thing.is_setting() && !thing.no_usual) {
            assert_eq!(
                seen.contains(&Stop::PutBack(thing.id)),
                profile.shown(&context, thing),
                "{}",
                thing.id
            );
        }
    }
}

#[test]
fn every_entry_of_the_sidebar_draws_one_ring() {
    for current in [Current::Settings, Current::Bookmarks] {
        let side = sidebar(current);
        for entry in side.entries() {
            if current == Current::Settings && matches!(entry, crate::sidebar::Entry::Category(_)) {
                continue;
            }
            for paint in looks() {
                for narrow in [false, true] {
                    let count = lit(|| {
                        for which in side.entries() {
                            drop(sidebar_view::entry(
                                paint,
                                &side,
                                which,
                                Some(entry),
                                narrow,
                                1.0,
                                |_| (),
                            ));
                        }
                    });
                    assert_eq!(count, 1, "{entry:?}, narrow {narrow}");
                }
            }
        }
    }
}

/// The window round the history page: wide, at scale 1.
fn around() -> history_view::Around<()> {
    history_view::Around {
        narrow: false,
        scale: 1.0,
        close: (),
    }
}

#[test]
fn every_stop_of_history_draws_one_ring() {
    let mut history = history_page::Page::new(History::default(), None);
    history.now = 1_800_000_000;
    let mut filled = history.copy();
    filled.visit("https://example.org/", Some("Example"), 1_800_000_000 - 60);
    let mut form = filled.copy();
    form.click(history_page::Stop::ClearOpen);
    let mut menu = filled.copy();
    let dots = menu
        .stops()
        .into_iter()
        .find(|stop| matches!(stop, history_page::Stop::More(_)))
        .expect("a row");
    menu.click(dots);
    assert!(matches!(menu.focus, history_page::Stop::NewTab(_)));
    // A deletion, then the form opened and left: the line is gone, and "Undo" with it.
    let mut left = filled.copy();
    left.click(history_page::Stop::Delete(
        "https://example.org/".to_owned(),
    ));
    left.click(history_page::Stop::ClearOpen);
    left.click(history_page::Stop::ClearCancel);
    for mut page in [history, filled, form, menu, left] {
        for _ in 0..page.stops().len() {
            let items = crate::history::describe::describe(&page);
            for paint in looks() {
                let count = lit(|| {
                    drop(history_view::page(
                        paint,
                        &page,
                        &items,
                        |_| (),
                        true,
                        None,
                        around(),
                    ));
                });
                assert_eq!(count, 1, "{:?}", page.focus);
            }
            page.press(history_page::Key::Tab);
        }
    }
}

/// The height of every line of `page` that holds the caret, as the window lays it out.
fn caret_lines(mut page: Element<'_, ()>) -> Vec<f32> {
    #[derive(Default)]
    struct Heights(Vec<f32>);

    impl Operation for Heights {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn text(&mut self, _id: Option<&Id>, bounds: Rectangle, text: &str) {
            if text.ends_with('|') {
                self.0.push(bounds.height);
            }
        }
    }

    let renderer = crate::drawing::processor_renderer(Font::DEFAULT, Pixels(look::TEXT));
    let mut tree = Tree::new(&page);
    let limits = Limits::new(Size::ZERO, Size::new(1000.0, 900.0));
    let node = page.as_widget_mut().layout(&mut tree, &renderer, &limits);
    let mut heights = Heights::default();
    page.as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut heights);
    heights.0
}

/// A lower line leaves the top of the caret on the screen after the text has changed.
#[test]
fn every_line_with_a_caret_is_as_high_as_a_target() {
    let paint = looks()[0];
    let history = history_page::Page::new(History::default(), None);
    let items = crate::history::describe::describe(&history);
    let lines = caret_lines(history_view::page(
        paint,
        &history,
        &items,
        |_| (),
        true,
        None,
        around(),
    ));
    assert_eq!(lines, [look::TARGET], "history");

    let mut bookmarks = bookmarks_page::Page::new(Bookmarks::default(), None);
    for stop in [bookmarks_page::Stop::Search, bookmarks_page::Stop::File] {
        if stop == bookmarks_page::Stop::File {
            bookmarks.click(bookmarks_page::Stop::Import);
        }
        bookmarks.click(stop.clone());
        let items = crate::bookmarks::describe::describe(&bookmarks);
        let lines = caret_lines(bookmarks_view::page(
            paint,
            &bookmarks,
            &items,
            |_| (),
            true,
            None,
            around(),
        ));
        assert_eq!(lines, [look::TARGET], "bookmarks, {stop:?}");
    }

    // The search field of Settings, the field of "Add a site" and that of the place.
    let search = page(empty());
    let mut adding = page(empty());
    adding.cat = Cat::Privacy;
    adding.click_list_button("site_data.keep_for_sites", ListButton::Add);
    let mut placing = page(empty());
    placing.cat = Cat::Privacy;
    placing.click(Stop::Thing(place::ID));
    for page in [search, adding, placing] {
        let items = describe(&page);
        let around = settings_view::Around {
            sidebar: None,
            focused: None,
            narrow: false,
            scale: 1.0,
            active: true,
            sample: Variant::Light,
            press: |_| (),
        };
        let lines = caret_lines(settings_view::page(paint, &page, &items, |_| (), around));
        assert!(!lines.is_empty(), "{:?}", page.focus);
        assert!(
            lines.iter().all(|height| *height == look::TARGET),
            "{:?}: {lines:?}",
            page.focus
        );
    }
}

#[test]
fn every_stop_of_downloads_draws_one_ring() {
    use crate::download::{Entry, State};
    use crate::download_page::Screen;
    use crate::download_view;

    let mut list = crate::download_list::List::in_memory();
    for (name, state) in [("a.zip", State::Finished), ("b.pdf", State::Running)] {
        list.add(Entry {
            id: 0,
            name: name.to_owned(),
            folder: "/tmp".to_owned(),
            url: format!("https://example.org/{name}"),
            ask_url: String::new(),
            host: "example.org".to_owned(),
            state,
            received: 10,
            total: Some(100),
            accepts_ranges: true,
            validator: Some("\"v\"".to_owned()),
            referrer: None,
            repeatable: true,
            started: 0,
        });
    }
    let zone = jiff::tz::TimeZone::system();
    let around = || download_view::Around {
        narrow: false,
        scale: 1.0,
        close: (),
    };
    let finished = list
        .all()
        .find(|entry| entry.state == State::Finished)
        .map(|entry| entry.id);
    for menu in [None, finished] {
        let mut page = Screen::page(&list).arranged("", &zone, 1_800_000_000);
        page.menu = menu;
        let mut panel = Screen::panel(&list);
        panel.menu = menu;
        for paint in looks() {
            for index in 0..page.stops().len() {
                let count = lit(|| {
                    drop(download_view::page(
                        paint,
                        &page,
                        Some(index),
                        |_| (),
                        None,
                        around(),
                    ));
                });
                assert_eq!(count, 1, "page, stop {index}, menu {menu:?}");
            }
            for index in 0..panel.stops().len() {
                let count = lit(|| {
                    drop(download_view::panel(
                        paint,
                        &panel,
                        Some(index),
                        |_| (),
                        around(),
                    ));
                });
                assert_eq!(count, 1, "panel, stop {index}, menu {menu:?}");
            }
        }
    }
}

#[test]
fn every_stop_of_bookmarks_draws_one_ring() {
    let mut bookmarks = Bookmarks::default();
    bookmarks.add_link(&[], "Example", "https://example.org/", 1);
    let folder = bookmarks.add_folder(&[], "Reading", 2).expect("a folder");
    bookmarks.add_link(&folder, "Other", "https://example.com/", 3);
    let empty = bookmarks_page::Page::new(Bookmarks::default(), None);
    let filled = bookmarks_page::Page::new(bookmarks, None);
    let mut import = filled.copy();
    import.click(bookmarks_page::Stop::Import);
    let mut export = filled.copy();
    export.click(bookmarks_page::Stop::Export);
    let mut menu = filled.copy();
    menu.click(bookmarks_page::Stop::More(vec![0]));
    let mut edit = menu.copy();
    edit.click(bookmarks_page::Stop::Edit(vec![0]));
    let mut closed = filled.copy();
    closed.click(bookmarks_page::Stop::Open(vec![1]));
    // A deletion, then "Import": the line is gone, and "Undo" with it.
    let mut deleted = filled.copy();
    deleted.click(bookmarks_page::Stop::More(vec![0]));
    deleted.click(bookmarks_page::Stop::Delete(vec![0]));
    deleted.click(bookmarks_page::Stop::Import);
    for mut page in [empty, filled, import, export, menu, edit, closed, deleted] {
        for _ in 0..page.stops().len() {
            let items = crate::bookmarks::describe::describe(&page);
            for paint in looks() {
                let count = lit(|| {
                    drop(bookmarks_view::page(
                        paint,
                        &page,
                        &items,
                        |_| (),
                        true,
                        None,
                        around(),
                    ));
                });
                assert_eq!(count, 1, "{:?}", page.focus);
            }
            page.press(bookmarks_page::Key::Tab);
        }
    }
}
