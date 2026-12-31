// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! When the window shows a page's message and what its keys do
//! (`docs/design/ux/page-messages.md`), with no engine: what it would say is handed in.

use super::*;
use crate::commands::{Key, Shortcut};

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

#[test]
fn a_box_lies_over_an_open_list_and_none_opens_over_it() {
    let ask = |number| {
        Some(crate::engine::SelectAsk {
            number,
            groups: vec![crate::select::Group {
                label: None,
                choices: vec![crate::select::Choice {
                    id: 0,
                    label: "One".to_owned(),
                    disabled: false,
                }],
            }],
            selected: vec![0],
            multiple: false,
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
