// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The window's wiring of dragging, on a window that has no engine: rules GR5 to GR7 of
//! `docs/design/ux/tab-groups.md`, with the messages that the row sends.

use std::time::{Duration, Instant};

use iced::Point;

use super::*;
use crate::cli::Options;
use crate::commands::{Key, Shortcut};
use crate::group_row::Entry;
use crate::tab::Tab;
use crate::{appearance, look};

/// A window with four tabs, the first of them shown and the two in the middle in a group.
fn window() -> (App, GroupId) {
    let system = look::System {
        dark: false,
        contrast: appearance::contrast(),
    };
    let options = Options {
        size: (1400, 800),
        ..Options::default()
    };
    let (mut app, _) = App::without_engine(options, system);
    for _ in 0..3 {
        app.tabs.open(Tab::default());
    }
    let ids: Vec<TabId> = app.tabs.iter().map(|tab| tab.id).collect();
    for id in &ids[1..] {
        app.permissions.open_tab(*id);
    }
    let (group, _) = app.tabs.new_group(1).expect("a second tab");
    app.tabs.add_to_group(2, group);
    (app, group)
}

fn state(app: &App) -> Vec<(TabId, Option<GroupId>)> {
    app.tabs.iter().map(|tab| (tab.id, tab.group)).collect()
}

/// The point this far across a tab or a label, as the row stands now.
fn at(app: &App, hit: Hit, part: f32) -> f32 {
    app.strip_now()
        .items
        .iter()
        .find(|placed| match placed.entry {
            Entry::Tab { index, .. } => hit == Hit::Tab(index),
            Entry::Label { group, .. } => hit == Hit::Label(group),
        })
        .map(|placed| placed.x + placed.width * part)
        .expect("in sight")
}

fn send(app: &mut App, message: Message) {
    let _ = app.update(message);
}

fn move_to(app: &mut App, x: f32) {
    send(app, Message::TabsMoved(Point::new(x, 10.0)));
}

fn press(app: &mut App, hit: Hit) {
    let x = at(app, hit, 0.5);
    move_to(app, x);
    send(app, Message::TabsPressed);
}

fn release(app: &mut App) {
    send(app, Message::TabsReleased);
    send(app, Message::PointerReleased);
}

fn escape(app: &mut App) {
    send(
        app,
        Message::Key(Shortcut {
            ctrl: false,
            alt: false,
            shift: false,
            key: Key::Escape,
        }),
    );
}

/// The hold that is being timed has run out.
fn wait(app: &mut App) {
    let hold = app.drag.hold;
    send(app, Message::TabHeld(hold));
}

#[test]
fn gr5_a_tab_held_on_another_is_marked_and_dropped_makes_a_group() {
    let (mut app, _) = window();
    let ids: Vec<TabId> = state(&app).iter().map(|tab| tab.0).collect();
    press(&mut app, Hit::Tab(0));
    let onto = at(&app, Hit::Tab(3), 0.5);
    // Coming from the left, past the group: the tab moves on the way, so go by the far end.
    let x = at(&app, Hit::Tab(3), 0.9);
    move_to(&mut app, x);
    assert_eq!(app.tabs.place_of(ids[0]), Some(3));
    // Back over part of the tab that is now before it.
    let back = at(&app, Hit::Tab(2), 1.1);
    assert!(back < onto);
    move_to(&mut app, back);
    assert_eq!(app.drag_mark(), None, "not before the half second");
    wait(&mut app);
    assert_eq!(app.drag_mark(), Some(Hit::Tab(2)));
    release(&mut app);
    let group = app.tabs.get(2).and_then(|tab| tab.group).expect("a group");
    assert_eq!(
        state(&app)[2..],
        [(ids[3], Some(group)), (ids[0], Some(group))]
    );
    assert_eq!(app.tabs_said.as_deref(), Some("Tab group Orange made."));
    assert_eq!(app.drag_mark(), None);
}

#[test]
fn gr5_letting_go_without_the_mark_groups_nothing() {
    let (mut app, _) = window();
    press(&mut app, Hit::Tab(3));
    let before = state(&app);
    let x = at(&app, Hit::Tab(2), 1.1);
    move_to(&mut app, x);
    release(&mut app);
    assert_eq!(state(&app), before);
    // The hold that ran out afterwards marks nothing.
    wait(&mut app);
    assert_eq!(app.drag_mark(), None);
}

#[test]
fn gr5_a_hold_that_was_left_marks_nothing() {
    let (mut app, _) = window();
    press(&mut app, Hit::Tab(3));
    let x = at(&app, Hit::Tab(2), 1.1);
    move_to(&mut app, x);
    let first = app.drag.hold;
    // Off it, and back: the time starts again.
    let x = at(&app, Hit::Tab(3), 0.5);
    move_to(&mut app, x);
    let x = at(&app, Hit::Tab(2), 1.1);
    move_to(&mut app, x);
    send(&mut app, Message::TabHeld(first));
    assert_eq!(app.drag_mark(), None);
    wait(&mut app);
    assert_eq!(app.drag_mark(), Some(Hit::Tab(2)));
    send(&mut app, Message::TabsLeft);
    assert_eq!(app.drag_mark(), None);
}

#[test]
fn gr5_a_tab_dropped_on_a_folded_label_joins_the_group_and_opens_it() {
    let (mut app, group) = window();
    let ids: Vec<TabId> = state(&app).iter().map(|tab| tab.0).collect();
    let _ = app.toggle_group(group);
    press(&mut app, Hit::Tab(3));
    // Part of the tab lies over the label: short of the middle, seen from the right.
    let half = app.strip_now().tab_width / 2.0;
    let x = at(&app, Hit::Label(group), 0.6) + half;
    move_to(&mut app, x);
    wait(&mut app);
    assert_eq!(app.drag_mark(), Some(Hit::Label(group)));
    release(&mut app);
    assert!(!app.tabs.group(group).expect("stays").folded);
    assert_eq!(app.tabs.place_of(ids[3]), Some(3));
    assert_eq!(app.tabs.get(3).and_then(|tab| tab.group), Some(group));
}

#[test]
fn gr5_escape_puts_back_the_place_and_the_group_that_the_drag_took_apart() {
    let (mut app, group) = window();
    app.tabs.rename_group(group, "Research");
    let _ = app.tabs.remove_from_group(2);
    let _ = app.show_tab(1);
    let before = state(&app);
    let named = app.tabs.group(group).cloned();
    press(&mut app, Hit::Tab(1));
    let x = at(&app, Hit::Tab(3), 0.9);
    move_to(&mut app, x);
    assert_eq!(app.tabs.group(group), None, "its only tab left");
    escape(&mut app);
    assert_eq!(state(&app), before);
    assert_eq!(app.tabs.group(group).cloned(), named);
    // The drag is over.
    let x = at(&app, Hit::Tab(3), 0.9);
    move_to(&mut app, x);
    assert_eq!(state(&app), before);
}

#[test]
fn gr7_a_dragged_label_moves_its_group_and_folds_nothing() {
    let (mut app, group) = window();
    let ids: Vec<TabId> = state(&app).iter().map(|tab| tab.0).collect();
    press(&mut app, Hit::Label(group));
    move_to(&mut app, 0.0);
    assert_eq!(app.tabs.span(group), Some((0, 1)));
    assert_eq!(app.tabs.active().id, ids[0], "the shown tab is the same");
    release(&mut app);
    assert!(!app.tabs.group(group).expect("stays").folded);
    // To the far end, past two tabs at once, and Escape brings it home.
    press(&mut app, Hit::Label(group));
    move_to(&mut app, 1390.0);
    assert_eq!(app.tabs.span(group), Some((2, 3)));
    escape(&mut app);
    assert_eq!(app.tabs.span(group), Some((0, 1)));
    release(&mut app);
    assert!(!app.tabs.group(group).expect("stays").folded);
}

#[test]
fn gr8_a_press_on_a_label_that_hardly_moves_still_folds() {
    let (mut app, group) = window();
    press(&mut app, Hit::Label(group));
    let x = at(&app, Hit::Label(group), 0.5);
    move_to(&mut app, x + 2.0);
    release(&mut app);
    assert!(app.tabs.group(group).expect("stays").folded);
}

/// Where the left edge of the dragged tab is drawn, from that of the row.
fn drawn_at(app: &App) -> f32 {
    let strip = app.strip_now();
    let lifted = app.lifted(&strip).expect("something is held");
    let place = app.held_tab().expect("a tab");
    crate::tab_drag::tab_span(&strip, place)
        .expect("in sight")
        .x +
        lifted.by
}

#[test]
fn tb7_the_dragged_tab_is_drawn_under_the_pointer_where_it_was_taken() {
    let (mut app, _) = window();
    // Taken a quarter across.
    let x = at(&app, Hit::Tab(0), 0.25);
    let taken = x - at(&app, Hit::Tab(0), 0.0);
    move_to(&mut app, x);
    send(&mut app, Message::TabsPressed);
    move_to(&mut app, x + 3.0);
    assert_eq!(app.lifted(&app.strip_now()), None, "a click so far");
    // At every step, wherever the row has put its place by then.
    for step in 0..80 {
        let pointer = x + 4.0 + step as f32 * 7.0;
        move_to(&mut app, pointer);
        assert!(
            (drawn_at(&app) - (pointer - taken)).abs() < 0.01,
            "{pointer}"
        );
    }
    assert_ne!(app.tabs.active_index(), 0);
    release(&mut app);
    assert_eq!(app.lifted(&app.strip_now()), None);
}

#[test]
fn tb7_the_dragged_tab_follows_a_pointer_just_above_the_row() {
    let (mut app, _) = window();
    let ids: Vec<TabId> = state(&app).iter().map(|tab| tab.0).collect();
    press(&mut app, Hit::Tab(0));
    let x = at(&app, Hit::Tab(3), 0.9) + look::GAP;
    send(&mut app, Message::TabsLeft);
    send(&mut app, Message::PointerAt(Point::new(x, -2.0)));
    assert_eq!(app.tabs.place_of(ids[0]), Some(3));
}

#[test]
fn tb7_a_late_position_does_not_take_the_tab_back() {
    let (mut app, _) = window();
    let ids: Vec<TabId> = state(&app).iter().map(|tab| tab.0).collect();
    press(&mut app, Hit::Tab(0));
    let early = at(&app, Hit::Tab(0), 0.5) + look::GAP;
    let x = at(&app, Hit::Tab(3), 0.9);
    move_to(&mut app, x);
    assert_eq!(app.tabs.place_of(ids[0]), Some(3));
    // The same moves come a second time, later, also the old ones.
    send(&mut app, Message::PointerAt(Point::new(early, 10.0)));
    assert_eq!(app.tabs.place_of(ids[0]), Some(3));
}

#[test]
fn tb7_a_late_position_of_an_earlier_drag_leaves_a_click_a_click() {
    let (mut app, _) = window();
    press(&mut app, Hit::Tab(3));
    let before = state(&app);
    send(&mut app, Message::PointerAt(Point::new(20.0, 10.0)));
    assert_eq!(app.lifted(&app.strip_now()), None);
    assert_eq!(state(&app), before);
}

/// A drag of the last tab onto the one before it, with the pointer then just above the row.
fn held_above(app: &mut App) -> f32 {
    press(app, Hit::Tab(3));
    let x = at(app, Hit::Tab(2), 1.1);
    move_to(app, x);
    send(app, Message::TabsLeft);
    let x = x + look::GAP;
    send(app, Message::PointerAt(Point::new(x, -2.0)));
    wait(app);
    assert_eq!(app.drag_mark(), Some(Hit::Tab(2)));
    x
}

#[test]
fn gr5_a_marked_tab_takes_the_one_let_go_just_above_the_row() {
    let (mut app, _) = window();
    held_above(&mut app);
    send(&mut app, Message::PointerReleased);
    let group = app.tabs.get(2).and_then(|tab| tab.group);
    assert!(group.is_some());
    assert_eq!(app.tabs.get(3).and_then(|tab| tab.group), group);
}

#[test]
fn gr5_a_hold_is_over_once_the_tab_is_pulled_out_of_the_row() {
    let (mut app, _) = window();
    let x = held_above(&mut app);
    // Marked, and then out: nothing is marked, and the hold that ran marks nothing.
    send(&mut app, Message::PointerAt(Point::new(x, -200.0)));
    assert_eq!(app.drag_mark(), None);
    wait(&mut app);
    assert_eq!(app.drag_mark(), None);
}

#[test]
fn tb7_a_full_row_scrolls_by_itself_while_a_tab_is_held_near_its_end() {
    let (mut app, _) = window();
    for _ in 0..30 {
        let place = app.tabs.open(Tab::default());
        let id = app.tabs.get(place).expect("opened").id;
        app.permissions.open_tab(id);
    }
    let _ = app.show_tab(0);
    app.tab_scroll = 0.0;
    let room = app.strip_now().room();
    press(&mut app, Hit::Tab(0));
    move_to(&mut app, room / 2.0);
    assert!(!app.drag_scrolls());
    move_to(&mut app, room - 1.0);
    assert!(app.drag_scrolls());
    let before = app.held_tab().expect("held");
    let start = Instant::now();
    for picture in 0..20 {
        send(
            &mut app,
            Message::DragScroll(start + Duration::from_millis(40 * picture)),
        );
    }
    assert!(app.tab_scroll > 300.0, "{}", app.tab_scroll);
    assert!(app.held_tab().expect("held") > before, "it goes with it");
    escape(&mut app);
    assert!(!app.drag_scrolls());
    assert_eq!(app.tabs.active_index(), 0);
}
