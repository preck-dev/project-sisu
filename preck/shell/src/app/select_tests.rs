// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! When the window opens and closes the drop-down list (rules SL9 and SL10 of
//! `docs/design/ux/select.md`), with no engine: what the engine would say is handed in.

use super::*;
use crate::commands::{Key, Shortcut};
use crate::engine::InputArea;
use crate::permission::Feature;
use crate::select::{Choice, Group};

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

fn ask(number: u64) -> Option<SelectAsk> {
    let choice = |label: &str| Choice {
        label: label.to_owned(),
        disabled: false,
    };
    Some(SelectAsk {
        number,
        area: InputArea {
            x: 10.0,
            y: 10.0,
            width: 100.0,
            height: 20.0,
            secret: false,
        },
        groups: vec![Group {
            label: None,
            options: vec![choice("Apple"), choice("Banana")],
        }],
        selected: vec![0],
        multiple: false,
        menu: None,
    })
}

/// A window with the list of request 1 open.
fn open() -> App {
    let mut app = window();
    let _ = app.follow_select_of(Some(1), ask(1));
    assert!(app.select.is_some());
    assert_eq!(app.focus, Focus::Select(Some(0)));
    app
}

fn ask_a_question(app: &mut App) {
    let _ = app.permissions.show(Some(PAGE));
    app.permissions.click_on_page();
    let _ = app.permissions.request(Feature::Geolocation);
    assert!(app.permissions.question().is_some());
}

fn pressed(key: Key, ctrl: bool) -> Shortcut {
    Shortcut {
        ctrl,
        shift: false,
        alt: false,
        key,
    }
}

#[test]
fn a_late_list_does_not_take_the_keyboard_from_the_address_field() {
    let mut app = window();
    let _ = app.set_focus(Focus::Address);
    let _ = app.follow_select_of(Some(1), ask(1));
    assert!(app.select.is_none());
    assert_eq!(app.focus, Focus::Address);
}

#[test]
fn no_list_opens_under_a_sites_question() {
    let mut app = window();
    ask_a_question(&mut app);
    let _ = app.follow_select_of(Some(1), ask(1));
    assert!(app.select.is_none());
}

#[test]
fn an_open_list_closes_for_a_sites_question() {
    let mut app = open();
    ask_a_question(&mut app);
    let _ = app.follow_select_of(Some(1), None);
    assert!(app.select.is_none());
    assert_eq!(app.focus, Focus::Page);
}

#[test]
fn the_list_stays_while_the_page_waits_and_goes_with_the_request() {
    let mut app = open();
    let _ = app.follow_select_of(Some(1), None);
    assert!(app.select.is_some());
    // The page took the control away, or a new page or another tab is shown.
    for asked in [None, Some(2)] {
        let mut app = open();
        let _ = app.follow_select_of(asked, None);
        assert!(app.select.is_none());
        assert_eq!(app.focus, Focus::Page);
    }
}

#[test]
fn the_list_closes_when_the_window_shows_no_page_of_the_web() {
    let mut app = open();
    app.tabs.active_mut().content = Content::Start(crate::start_page::StartPage::NewTab);
    let _ = app.follow_select_of(Some(1), None);
    assert!(app.select.is_none());
}

#[test]
fn the_list_closes_when_the_keyboard_goes_elsewhere() {
    let mut app = open();
    let _ = app.set_focus(Focus::Address);
    assert!(app.select.is_none());
    assert_eq!(app.focus, Focus::Address);
}

#[test]
fn a_key_of_the_browser_closes_the_list_and_is_not_kept_from_it() {
    let mut app = open();
    assert!(app.select_key(pressed(Key::Char('l'), true)).is_none());
    assert!(app.select.is_none());
}

#[test]
fn the_page_is_given_no_key_of_the_list() {
    let enter = keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(keyboard::key::Named::Enter),
        modified_key: keyboard::Key::Named(keyboard::key::Named::Enter),
        physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Enter),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    };
    let mut app = open();
    assert!(app.select_keeps(&enter));
    // The press that closed the list may come to the page after it.
    assert!(app.select_key(pressed(Key::Enter, false)).is_some());
    assert!(app.select.is_none());
    assert!(app.select_keeps(&enter));
    assert!(!app.select_keeps(&enter));
}

#[test]
fn the_entry_that_an_assistive_tool_moved_to_is_the_one_that_enter_takes() {
    let mut app = open();
    let _ = app.set_focus(Focus::Select(Some(1)));
    let list = app.select_data().expect("a list");
    assert_eq!(list.current, Some(1));
}

/// A window with the menu of a link open, as the engine would have asked for it.
fn with_menu(facts: crate::page_menu::Facts) -> App {
    let mut app = window();
    app.page_size = Some(iced::Size::new(800.0, 600.0));
    let _ = app.set_focus(Focus::Page);
    let mut asked = ask(1).expect("a request");
    asked.groups = Vec::new();
    asked.selected = Vec::new();
    asked.menu = Some(facts);
    let _ = app.follow_select_of(Some(1), Some(asked));
    app
}

#[test]
fn a_links_menu_opens_it_in_a_private_window() {
    let link = url::Url::parse("https://example.org/a").expect("an address");
    let mut app = with_menu(crate::page_menu::Facts {
        link: Some(link.clone()),
        ..Default::default()
    });
    let list = app.select_data().expect("the menu is open");
    assert!(list.menu);
    let labels: Vec<&str> = list
        .rows
        .iter()
        .filter_map(|row| match row {
            crate::select::Row::Option { label, .. } => Some(label.as_str()),
            crate::select::Row::Heading(_) => None,
        })
        .collect();
    assert_eq!(
        labels,
        [
            "Open link in new tab",
            "Open link in private window",
            "Copy link address"
        ]
    );
    let _ = app.update(Message::SelectPressed(1));
    assert!(app.select_data().is_none(), "the menu is gone");
    assert_eq!(app.wants_window, Some(WindowKind::Private));
    assert_eq!(app.wants_address, Some(link));
}

#[test]
fn tab_leaves_a_menu_and_presses_nothing() {
    let mut app = with_menu(crate::page_menu::Facts {
        link: Some(url::Url::parse("https://example.org/a").expect("an address")),
        ..Default::default()
    });
    // On the entry that would open a private window.
    for key in [Key::Down, Key::Tab] {
        let _ = app.key(Shortcut {
            ctrl: false,
            shift: false,
            alt: false,
            key,
        });
    }
    assert!(app.select_data().is_none());
    assert_eq!(app.wants_window, None);
    assert_eq!(app.focus, Focus::Page);
}

#[test]
fn the_list_grows_with_its_longest_entry_up_to_the_page_area() {
    let width = |labels: Vec<String>| {
        let mut app = window();
        app.page_size = Some(iced::Size::new(1000.0, 700.0));
        let mut asked = ask(1).expect("a request");
        asked.groups[0].options = labels
            .into_iter()
            .map(|label| Choice {
                label,
                disabled: false,
            })
            .collect();
        let _ = app.follow_select_of(Some(1), Some(asked));
        app.select_place().expect("a list").width
    };
    let short = "Art".to_owned();
    assert_eq!(width(vec![short.clone()]), 200.0);
    // Past the 480 of before, and as far as the words go.
    let long = width(vec![short.clone(), "Beauty & Personal Care ".repeat(4)]);
    assert!(long > 480.0 && long < 1000.0 - 2.0 * look::GAP, "{long}");
    assert_eq!(
        width(vec![short.clone(), "Beauty ".repeat(60)]),
        1000.0 - 2.0 * look::GAP
    );
    // Among very many, the long one is still found.
    let mut many = vec![short; 1000];
    many.push("Beauty & Personal Care ".repeat(4));
    assert_eq!(width(many), long);
}
