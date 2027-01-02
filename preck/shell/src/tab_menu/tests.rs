// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The menu of a tab without the window: rule GR3.

use super::*;
use crate::tab::Tab;

/// Four tabs: the second and the third are in a group, which has no name and is blue.
fn four() -> (Tabs, Vec<TabId>, GroupId) {
    let mut tabs = Tabs::default();
    for _ in 0..3 {
        tabs.open(Tab::default());
    }
    let (group, _) = tabs.new_group(1).expect("a second tab");
    tabs.add_to_group(2, group);
    let ids = tabs.iter().map(|tab| tab.id).collect();
    (tabs, ids, group)
}

fn labels(menu: &TabMenu) -> Vec<Vec<&str>> {
    menu.sections
        .iter()
        .map(|section| section.iter().map(|item| item.label.as_str()).collect())
        .collect()
}

fn order(tabs: &Tabs) -> Vec<TabId> {
    tabs.iter().map(|tab| tab.id).collect()
}

#[test]
fn gr3_a_tab_in_no_group_can_start_one_or_join_one() {
    let (tabs, ids, _) = four();
    let menu = TabMenu::new(&tabs, ids[0]).expect("a tab");
    assert_eq!(
        labels(&menu),
        [
            vec!["Add to new group", "Add to group \u{201c}Blue\u{201d}"],
            vec!["Move to a new window"],
            vec!["Close tab"],
        ]
    );
}

#[test]
fn gr3_a_tab_in_a_group_can_leave_it_and_is_not_offered_its_own() {
    let (tabs, ids, _) = four();
    let menu = TabMenu::new(&tabs, ids[1]).expect("a tab");
    assert_eq!(
        labels(&menu),
        [
            vec!["Add to new group", "Remove from group"],
            vec!["Move to a new window"],
            vec!["Close tab"],
        ]
    );
}

#[test]
fn gr3_each_other_group_is_offered_once_in_the_order_of_the_row() {
    let (mut tabs, ids, blue) = four();
    let (orange, _) = tabs.new_group(3).expect("a fourth tab");
    let menu = TabMenu::new(&tabs, ids[0]).expect("a tab");
    assert_eq!(
        menu.stops(),
        [
            Stop::NewGroup,
            Stop::AddTo(blue),
            Stop::AddTo(orange),
            Stop::MoveToNew,
            Stop::Close
        ]
    );
}

#[test]
fn gr3_a_tab_added_to_a_group_moves_to_its_end() {
    let (mut tabs, ids, group) = four();
    let done = choose(&mut tabs, ids[0], Stop::AddTo(group));
    assert_eq!(done.moved, Some((0, 2)));
    assert_eq!(done.said, None);
    assert_eq!(order(&tabs), [ids[1], ids[2], ids[0], ids[3]]);
    assert_eq!(tabs.tabs_of(group), [ids[1], ids[2], ids[0]]);
}

#[test]
fn gr3_a_removed_tab_moves_to_just_after_the_group() {
    let (mut tabs, ids, group) = four();
    let done = choose(&mut tabs, ids[1], Stop::Remove);
    assert_eq!(done.moved, Some((1, 2)));
    assert_eq!(order(&tabs), [ids[0], ids[2], ids[1], ids[3]]);
    assert_eq!(tabs.tabs_of(group), [ids[2]]);
}

#[test]
fn gr13_a_group_that_is_made_is_said() {
    let (mut tabs, ids, _) = four();
    let done = choose(&mut tabs, ids[3], Stop::NewGroup);
    assert_eq!(done.moved, None);
    assert_eq!(done.said.as_deref(), Some("Tab group Orange made."));
    assert!(tabs.get(3).and_then(|tab| tab.group).is_some());
}

#[test]
fn gr3_the_keys_go_round_the_entries() {
    let (tabs, ids, _) = four();
    let menu = TabMenu::new(&tabs, ids[1]).expect("a tab");
    let (new, remove, close) = (Stop::NewGroup, Stop::Remove, Stop::Close);
    for (here, to, there) in [
        (None, Step::Down, new),
        (None, Step::Up, close),
        (None, Step::Tab, new),
        (None, Step::ShiftTab, close),
        (Some(new), Step::Down, remove),
        (Some(close), Step::Down, new),
        (Some(new), Step::Up, close),
        (Some(remove), Step::First, new),
        (Some(remove), Step::Last, close),
        (Some(remove), Step::Left, remove),
    ] {
        assert_eq!(menu.step(here, to), Some(there), "{here:?} {to:?}");
    }
}

#[test]
fn gr3_shift_f10_and_the_menu_key_open_it_and_nothing_else_does() {
    let key = |ctrl, alt, shift, key| Shortcut {
        ctrl,
        alt,
        shift,
        key,
    };
    assert!(opens(key(false, false, true, Key::F10)));
    assert!(opens(key(false, false, false, Key::Menu)));
    for other in [
        key(false, false, false, Key::F10),
        key(true, false, true, Key::F10),
        key(false, true, false, Key::Menu),
        key(false, false, false, Key::Enter),
    ] {
        assert!(!opens(other), "{other:?}");
    }
}

#[test]
fn the_entry_that_pins_stands_above_close() {
    let (tabs, ids, _) = four();
    let menu = TabMenu::new(&tabs, ids[0]).expect("a tab").with_pin();
    assert_eq!(
        labels(&menu).last(),
        Some(&vec!["Pin to the new tab page", "Close tab"])
    );
}
