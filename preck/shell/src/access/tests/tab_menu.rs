// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The menu of a tab in the tree, and where the keyboard goes (rules GR3 and GR13 of
//! `docs/design/ux/tab-groups.md`).

use super::*;
use crate::tab::Tabs;
use crate::tab_menu::{Stop, TabMenu};

/// The window with the menu of its one tab open.
fn open(focus: Focus) -> State {
    let tabs = Tabs::default();
    let tab = tabs.iter().next().expect("a tab").id;
    State {
        tab_menu: TabMenu::new(&tabs, tab),
        focus,
        ..state()
    }
}

#[test]
fn gr13_the_menu_is_a_menu_of_menu_items() {
    let update = build(&open(Focus::TabMenu(None)), &layout());
    let node = |id: NodeId| {
        &update
            .nodes
            .iter()
            .find(|(other, _)| *other == id)
            .expect("the node")
            .1
    };
    let menu = node(TAB_MENU);
    assert_eq!(menu.role(), Role::Menu);
    assert_eq!(menu.label(), Some("Tab menu"));
    let said: Vec<(Role, Option<&str>)> = menu
        .children()
        .iter()
        .map(|id| (node(*id).role(), node(*id).label()))
        .collect();
    assert_eq!(
        said,
        [
            (Role::MenuItem, Some("Add to new group")),
            (Role::MenuItem, Some("Close tab")),
        ]
    );
    assert!(node(WINDOW).children().contains(&TAB_MENU));
    assert_eq!(update.focus, TAB_MENU);
}

#[test]
fn a_node_of_an_entry_is_read_back() {
    for stop in [
        Stop::NewGroup,
        Stop::Remove,
        Stop::Close,
        Stop::AddTo(7),
        Stop::MoveToNew,
        // These were nodes of the menu of a group, or of nothing.
        Stop::MoveTo(1),
        Stop::MoveTo(7),
        Stop::MoveTo(10_000),
        Stop::MoveTo(3_000_000),
    ] {
        let node = tab_menu_stop_node(stop);
        assert_eq!(tab_menu_stop_of(node), Some(stop));
        assert_eq!(focus_of(node, 1), Some(Focus::TabMenu(Some(stop))));
    }
}

#[test]
fn gr3_tab_stays_in_the_menu_and_a_menu_that_is_gone_leaves_the_keyboard_on_the_tab() {
    let (new, close) = (
        Focus::TabMenu(Some(Stop::NewGroup)),
        Focus::TabMenu(Some(Stop::Close)),
    );
    let state_open = open(new);
    assert_eq!(Focus::order(&state_open), [new, close]);
    assert_eq!(close.next(&state_open), new);
    assert_eq!(new.previous(&state_open), close);
    assert_eq!(
        Focus::TabMenu(None).settled(&state_open),
        Focus::TabMenu(None)
    );
    // An entry that is not offered gives way to the first one.
    assert_eq!(Focus::TabMenu(Some(Stop::Remove)).settled(&state_open), new);
    assert_eq!(new.settled(&state()), Focus::Tab(0));
}
