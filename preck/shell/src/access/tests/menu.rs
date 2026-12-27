// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The menu button and the menu in the tree, and where the keyboard goes (rules MN1, MN8, MN9,
//! MN11 and MN13 of `docs/design/ux/menu.md`).

use super::*;
use crate::menu::{Entry, Facts as MenuFacts, Menu, Stop, Update, UpdateKind};
use crate::strings::menu as words;

fn menu_of(update: Option<&Update>, find: bool, zoom: Option<u32>) -> Menu {
    Menu::new(&MenuFacts { update, find, zoom }, |command| {
        command.shortcuts().first().map(|key| key.describe())
    })
}

fn waiting() -> Update {
    Update {
        kind: UpdateKind::Waiting,
        line: words::about_waiting("1.4.3"),
        days_waiting: 4,
    }
}

/// The window with the menu open on a page of the web.
fn open(update: Option<&Update>) -> State {
    State {
        menu: Some(menu_of(update, true, Some(100))),
        menu_dot: update.is_some_and(Update::dot),
        focus: Focus::Menu(None),
        ..state()
    }
}

#[test]
fn mn1_the_menu_button_is_the_last_of_the_toolbar_on_every_page() {
    for address in [
        "http://example.org/",
        "about:blank",
        "about:settings",
        "about:bookmarks",
        "about:history",
        "about:downloads",
    ] {
        let mut state = state();
        state.address = address.to_owned();
        state.can_go_back = false;
        state.can_reload = false;
        let update = build(&state, &layout());
        let toolbar = update
            .nodes
            .iter()
            .find(|(id, _)| *id == TOOLBAR)
            .expect("the toolbar");
        assert_eq!(toolbar.1.children().last(), Some(&MENU_BUTTON), "{address}");
        let button = node_named(&update, Role::Button, "Menu");
        assert!(!button.is_disabled());
        assert!(button.supports_action(Action::Click));
        assert_eq!(button.is_expanded(), Some(false));
        assert_eq!(button.description(), None);
        assert!(Focus::order(&state).contains(&Focus::MenuButton));
    }
}

#[test]
fn mn9_and_mn13_the_button_says_that_the_menu_is_open_and_why_it_has_a_dot() {
    let waiting = waiting();
    let update = build(&open(Some(&waiting)), &layout());
    let button = node_named(&update, Role::Button, "Menu");
    assert_eq!(button.is_expanded(), Some(true));
    assert_eq!(button.description(), Some("An update is waiting."));
}

#[test]
fn mn8_and_mn13_the_tree_of_the_open_menu() {
    let waiting = waiting();
    let text = outline(&build(&open(Some(&waiting)), &layout()));
    let from = text.find("  Menu \"Menu\"").expect("the menu");
    let tree: Vec<&str> = text[from..]
        .lines()
        .enumerate()
        .take_while(|(index, line)| *index == 0 || line.starts_with("    "))
        .map(|(_, line)| line)
        .collect();
    assert_eq!(
        tree,
        [
            "  Menu \"Menu\"",
            "    Label value=\"Version 1.4.3 has been downloaded. It is installed when you next \
             start the browser.\"",
            "    Button \"Restart now\"",
            "    MenuItem \"Open a new tab\"",
            "    MenuItem \"New window\"",
            "    MenuItem \"New private window\"",
            "    MenuItem \"Bookmarks\"",
            "    MenuItem \"History\"",
            "    MenuItem \"Downloads\"",
            "    Group \"Zoom\"",
            "      Button \"Zoom out\"",
            "      Button \"Reset the zoom\"",
            "      Button \"Zoom in\"",
            "    MenuItem \"Find in page\"",
            "    MenuItem \"Settings\"",
            "    MenuItem \"About\"",
        ],
        "{text}"
    );
}

#[test]
fn mn13_an_entry_has_its_key_and_the_number_its_value() {
    let update = build(&open(None), &layout());
    let entry = node_named(&update, Role::MenuItem, "Bookmarks");
    assert_eq!(entry.keyboard_shortcut(), Some("Ctrl+Shift+O"));
    assert!(entry.supports_action(Action::Click));
    assert!(entry.supports_action(Action::Focus));
    assert_eq!(
        node_named(&update, Role::MenuItem, "About").keyboard_shortcut(),
        None
    );
    assert_eq!(
        node_named(&update, Role::Button, "Reset the zoom").description(),
        Some("100%")
    );
}

#[test]
fn mn5_an_entry_that_cannot_be_used_is_disabled_in_the_tree() {
    let mut state = open(None);
    state.menu = Some(menu_of(None, false, None));
    let update = build(&state, &layout());
    for (role, name) in [
        (Role::MenuItem, "Find in page"),
        (Role::Button, "Zoom out"),
        (Role::Button, "Reset the zoom"),
        (Role::Button, "Zoom in"),
    ] {
        let node = node_named(&update, role, name);
        assert!(node.is_disabled(), "{name}");
        assert!(!node.supports_action(Action::Click), "{name}");
    }
}

#[test]
fn every_control_of_the_menu_has_a_node_that_finds_it_again() {
    let waiting = waiting();
    let mut state = open(Some(&waiting));
    for focus in [Focus::MenuButton, Focus::Menu(None)]
        .into_iter()
        .chain(Focus::order(&state))
    {
        let node = node_of(focus);
        assert_eq!(focus_of(node, state.tabs.len()), Some(focus));
        state.focus = focus;
        let tree = build(&state, &layout());
        if focus != Focus::MenuButton {
            assert_eq!(tree.focus, node, "{focus:?}");
        }
        assert!(tree.nodes.iter().any(|(id, _)| *id == node), "{focus:?}");
        read(&state, &layout());
    }
    for entry in Entry::ALL {
        let stop = Stop::Entry(entry);
        assert_eq!(menu_stop_of(menu_stop_node(stop)), Some(stop));
    }
}

#[test]
fn mn11_tab_stays_inside_the_menu() {
    let mut state = open(None);
    let stops = state.menu.as_ref().expect("a menu").stops();
    let order = Focus::order(&state);
    assert_eq!(
        order,
        stops
            .iter()
            .map(|stop| Focus::Menu(Some(*stop)))
            .collect::<Vec<_>>()
    );
    // Opened with the pointer, the keyboard is on nothing; Tab goes to the first and Shift+Tab
    // to the last, and from the last Tab goes to the first.
    assert_eq!(state.focus.settled(&state), Focus::Menu(None));
    assert_eq!(state.focus.next(&state), order[0]);
    assert_eq!(state.focus.previous(&state), order[order.len() - 1]);
    state.focus = order[order.len() - 1];
    assert_eq!(state.focus.next(&state), order[0]);
}

#[test]
fn mn11_the_keyboard_goes_back_to_the_button_when_the_menu_has_gone() {
    let mut state = open(None);
    state.focus = Focus::Menu(Some(Stop::Entry(Entry::History)));
    state.menu = None;
    assert_eq!(state.focus.settled(&state), Focus::MenuButton);
    // F6 from the button, as from any control of the toolbar, is to the page.
    state.focus = Focus::MenuButton;
    assert_eq!(
        crate::focus::after(Command::SwitchPane, &state),
        Some(Focus::Page)
    );
}
