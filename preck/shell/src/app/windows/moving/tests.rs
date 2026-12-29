// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::*;
use crate::group_row::{Entry, Hit};
use crate::tab_menu::Stop;
use crate::window_kind::WindowKind;

const SYSTEM: look::System = look::System {
    dark: false,
    contrast: None,
};

fn show(app: &mut App, address: &str) {
    let tab = app.tabs.active_mut();
    tab.content = Content::Web;
    tab.address = address.to_owned();
    tab.page.url = Some(address.to_owned());
}

/// Two windows without an engine: the first with a tab for each of `first`, the second with one
/// for each of `second`, the last of each shown.
fn windows(first: &[&str], second: &[&str]) -> Windows {
    windows_of([WindowKind::Ordinary; 2], first, second)
}

/// [`windows`] with windows of these kinds.
fn windows_of(kinds: [WindowKind; 2], first: &[&str], second: &[&str]) -> Windows {
    let (mut a, _) = App::without_engine_as(Options::default(), SYSTEM, kinds[0]);
    let mut b = App::window_as(a.program.clone(), Options::default(), SYSTEM, kinds[1]);
    for (app, addresses) in [(&mut a, first), (&mut b, second)] {
        for (number, address) in addresses.iter().enumerate() {
            if number > 0 {
                let place = app.tabs.open(Tab::default());
                let id = app.tabs.get(place).expect("the tab").id;
                app.permissions.open_tab(id);
                let _ = app.show_tab(place);
            }
            show(app, address);
        }
    }
    let ids = [window::Id::unique(), window::Id::unique()];
    Windows {
        open: vec![(ids[0], a), (ids[1], b)],
        stack: vec![ids[0]],
        ended: false,
        check: None,
        tabs_check: None,
        private_check: None,
    }
}

fn addresses(app: &App) -> Vec<String> {
    app.tabs.iter().map(|tab| tab.address.clone()).collect()
}

fn tab(windows: &Windows, window: usize, place: usize) -> TabId {
    windows.open[window].1.tabs.get(place).expect("the tab").id
}

/// Rule WN6: a tab never crosses between an ordinary and a private window, by the menu or by a
/// drag; a drop there puts it back.
#[test]
fn a_tab_moves_only_between_windows_of_one_kind() {
    use WindowKind::{Ordinary, Private};
    for (from, to, goes) in [
        (Ordinary, Ordinary, true),
        (Private, Private, true),
        (Ordinary, Private, false),
        (Private, Ordinary, false),
    ] {
        let mut windows = windows_of([from, to], &["a", "b"], &["c"]);
        let number = windows.open[1].1.number;
        let moving = tab(&windows, 0, 0);
        windows.tell_of_others(0);
        assert_eq!(
            !windows.open[0].1.other_windows.is_empty(),
            goes,
            "{from:?} to {to:?}: what the menu offers"
        );
        // The menu, also when it was open before the kinds were known.
        windows.open[0].1.tab_move = Some(moved::Request::Menu {
            tab: moving,
            to: moved::To::Window(number),
        });
        let _ = windows.move_asked();
        let expected: &[&[&str]] = if goes {
            &[&["b"], &["c", "a"]]
        } else {
            &[&["a", "b"], &["c"]]
        };
        assert_eq!(
            addresses(&windows.open[0].1),
            expected[0],
            "{from:?} {to:?}"
        );
        assert_eq!(
            addresses(&windows.open[1].1),
            expected[1],
            "{from:?} {to:?}"
        );

        // A drag: the tab was first put after "b" on the row, then let go on the other window.
        let mut windows = windows_of([from, to], &["a", "b"], &["c"]);
        let ids = [windows.open[0].0, windows.open[1].0];
        let moving = tab(&windows, 0, 0);
        let _ = windows.open[0].1.move_tab(0, 1);
        // Just inside the first tab of the other row, which in a private window begins after
        // the mark.
        let x = row_left(&windows.open[1].1) + 4.0;
        let scale = windows.open[1].1.text_scale;
        let _ = windows.dropped(
            ids[0],
            moved::Request::Drag {
                tab: moving,
                at: Point::new(3000.0 / scale + x, 10.0),
                place: 0,
                group: None,
            },
            &[
                (ids[0], Some(Point::ORIGIN), 1.0),
                (ids[1], Some(Point::new(3000.0, 0.0)), 1.0),
            ],
        );
        let expected: &[&[&str]] = if goes {
            &[&["b"], &["a", "c"]]
        } else {
            &[&["a", "b"], &["c"]]
        };
        assert_eq!(
            addresses(&windows.open[0].1),
            expected[0],
            "{from:?} {to:?}"
        );
        assert_eq!(
            addresses(&windows.open[1].1),
            expected[1],
            "{from:?} {to:?}"
        );
    }
}

/// The window that a tab gets of its own is of the kind of the one that it left, by the menu
/// and by a drag (rule WN6).
#[test]
fn a_new_window_for_a_tab_is_of_the_same_kind() {
    for kind in [WindowKind::Ordinary, WindowKind::Private] {
        for by_drag in [false, true] {
            let mut windows = windows_of([kind; 2], &["a", "b"], &["c"]);
            let id = windows.open[0].0;
            let moving = tab(&windows, 0, 0);
            if by_drag {
                let _ = windows.dropped(
                    id,
                    moved::Request::Drag {
                        tab: moving,
                        at: Point::new(300.0, 300.0),
                        place: 0,
                        group: None,
                    },
                    &[],
                );
            } else {
                windows.open[0].1.tab_move = Some(moved::Request::Menu {
                    tab: moving,
                    to: moved::To::New,
                });
                let _ = windows.move_asked();
            }
            assert_eq!(windows.open.len(), 3, "{kind:?}, drag: {by_drag}");
            assert_eq!(windows.open[2].1.kind, kind, "drag: {by_drag}");
            assert_eq!(addresses(&windows.open[2].1), ["a"], "{kind:?}");
            assert_eq!(addresses(&windows.open[0].1), ["b"], "{kind:?}");
        }
    }
}

/// The tab is shown where it arrives, and a window whose last tab leaves is closed, with what
/// it kept of the tab gone with it.
#[test]
fn a_window_whose_last_tab_leaves_is_closed() {
    let mut windows = windows(&["a"], &["c"]);
    let number = windows.open[1].1.number;
    let id = windows.open[0].0;
    let moving = tab(&windows, 0, 0);
    windows.open[0].1.tab_move = Some(moved::Request::Menu {
        tab: moving,
        to: moved::To::Window(number),
    });
    let _ = windows.move_asked();
    assert_eq!(windows.open.len(), 1);
    assert_eq!(addresses(&windows.open[0].1), ["c", "a"]);
    assert_eq!(windows.open[0].1.tabs.active().address, "a");
    assert_eq!(windows.stack.last(), Some(&windows.open[0].0));
    // The window's event of closing comes afterwards and changes nothing.
    let _ = windows.closed(id, address::after);
    assert_eq!(windows.open.len(), 1);
    assert!(!windows.ended);
}

/// A tab that is behind leaves, and the shown one stays shown. The moved tab is not offered to
/// be opened again in the window it left.
#[test]
fn a_tab_behind_leaves_the_shown_one_shown() {
    let mut windows = windows(&["a", "b", "c"], &["d"]);
    let number = windows.open[1].1.number;
    let moving = tab(&windows, 0, 0);
    windows.open[0].1.tab_move = Some(moved::Request::Menu {
        tab: moving,
        to: moved::To::Window(number),
    });
    let _ = windows.move_asked();
    assert_eq!(addresses(&windows.open[0].1), ["b", "c"]);
    assert_eq!(windows.open[0].1.tabs.active().address, "c");
    assert_eq!(windows.open[0].1.tabs.closed_count(), 0);
    assert_eq!(windows.open[1].1.tabs.active().address, "a");
}

/// 0.7.0 does not move a tab between windows (`moved::BETWEEN_WINDOWS`): the menu does not offer
/// it, also with another window open, and an assistive tool that asks for the entry gets nothing.
#[test]
fn the_menu_offers_no_move_and_does_none() {
    for kind in BOTH_KINDS {
        for tabs in [&["a"][..], &["a", "b"]] {
            let mut windows = windows_of([kind; 2], tabs, &["c"]);
            let id = windows.open[0].0;
            let number = windows.open[1].1.number;
            windows.tell_of_others(0);
            assert!(!windows.open[0].1.other_windows.is_empty());
            for stop in [Stop::MoveToNew, Stop::MoveTo(number)] {
                let _ = windows.open[0].1.open_tab_menu(0, true);
                let menu = windows.open[0].1.tab_menu_data().expect("the menu");
                let labels: Vec<&str> = menu.items().map(|item| item.label.as_str()).collect();
                assert_eq!(labels, ["Add to new group", "Close tab"], "{kind:?}");
                assert_eq!(menu.sections.len(), 2, "{kind:?}");
                let _ = windows.one(id, Message::TabMenuPressed(stop));
                assert!(windows.open[0].1.tab_move.is_none());
                assert_eq!(windows.open.len(), 2, "{kind:?}, {stop:?}");
                assert_eq!(addresses(&windows.open[0].1), tabs, "{kind:?}, {stop:?}");
                assert_eq!(addresses(&windows.open[1].1), ["c"], "{kind:?}, {stop:?}");
            }
        }
    }
}

/// Where the row of a window begins, in the window's coordinates: a private one has its mark
/// before it.
fn row_left(app: &App) -> f32 {
    look::GAP + app.mark_room()
}

/// The place and width of a tab or a label in the row's coordinates.
fn placed(app: &App, hit: Hit) -> (f32, f32) {
    app.strip_now()
        .items
        .iter()
        .find(|placed| match placed.entry {
            Entry::Tab { index, .. } => hit == Hit::Tab(index),
            Entry::Label { group, .. } => hit == Hit::Label(group),
        })
        .map(|placed| (placed.x, placed.width))
        .expect("in sight")
}

/// Presses the left button at `x` of the row, as the row tells it.
fn press(app: &mut App, x: f32) {
    let _ = app.update(Message::TabsMoved(Point::new(x, 10.0)));
    let _ = app.update(Message::TabsPressed);
}

const BOTH_KINDS: [WindowKind; 2] = [WindowKind::Ordinary, WindowKind::Private];

/// 0.7.0 does not move a tab between windows (`moved::BETWEEN_WINDOWS`): a tab that is dragged
/// along the row, pulled out of it and let go there, or on another window, stays in its window
/// where the row has put it. The window is told directly: `Windows::one` would take what it asks
/// for and wait for the system to say where the windows are, which no test does.
#[test]
fn a_tab_let_go_outside_the_row_stays() {
    for kind in BOTH_KINDS {
        for along in [false, true] {
            for at in [Point::new(300.0, 300.0), Point::new(3000.0, 10.0)] {
                let mut windows = windows_of([kind; 2], &["a", "b"], &["c"]);
                let app = &mut windows.open[0].1;
                let (first, width) = placed(app, Hit::Tab(0));
                let (second, _) = placed(app, Hit::Tab(1));
                press(app, first + width / 2.0);
                if along {
                    let onto = Point::new(second + width - 2.0, 10.0);
                    let _ = app.update(Message::TabsMoved(onto));
                }
                let _ = app.update(Message::PointerAt(at));
                let _ = app.update(Message::PointerReleased);
                let app = &windows.open[0].1;
                assert!(!app.hand.is_down());
                assert!(app.tab_move.is_none(), "{kind:?}, {along}, {at:?}");
                assert_eq!(windows.open.len(), 2, "{kind:?}, {along}, {at:?}");
                let expected = if along { ["b", "a"] } else { ["a", "b"] };
                assert_eq!(addresses(app), expected, "{kind:?}, {along}, {at:?}");
                assert_eq!(addresses(&windows.open[1].1), ["c"], "{kind:?}");
            }
        }
    }
}

/// A press that the pointer hardly moves in is a press (rule TB7), also with the window's own
/// report of where the pointer is: on a label it folds the group.
#[test]
fn a_press_on_a_label_that_jitters_still_folds() {
    for kind in BOTH_KINDS {
        for by in [-1.0, 1.0] {
            let mut windows = windows_of([kind; 2], &["a", "b"], &["c"]);
            let app = &mut windows.open[0].1;
            let (group, _) = app.tabs.new_group(0).expect("a group");
            let (x, width) = placed(app, Hit::Label(group));
            let x = x + width / 2.0;
            press(app, x);
            let _ = app.update(Message::PointerAt(Point::new(row_left(app) + x + by, 10.0)));
            assert!(!app.hand.is_moving(), "{kind:?} {by}");
            let _ = app.update(Message::TabsReleased);
            let _ = app.update(Message::PointerReleased);
            assert!(
                app.tabs.group(group).expect("stays").folded,
                "{kind:?} {by}"
            );
            assert!(app.tab_move.is_none());
        }
    }
}

/// A tab that is dropped on another window's row lands at the tab under the pointer, up to
/// that tab's edges.
#[test]
fn a_dropped_tab_lands_where_the_pointer_is() {
    for kind in BOTH_KINDS {
        for target in 0..2 {
            for from_left in [true, false] {
                let mut windows = windows_of([kind; 2], &["a", "b"], &["c", "d", "e"]);
                let ids = [windows.open[0].0, windows.open[1].0];
                let moving = tab(&windows, 0, 0);
                let onto = &windows.open[1].1;
                let (x, width) = placed(onto, Hit::Tab(target));
                let x = row_left(onto) + x + if from_left { 1.0 } else { width - 1.0 };
                let scale = onto.text_scale;
                let _ = windows.dropped(
                    ids[0],
                    moved::Request::Drag {
                        tab: moving,
                        at: Point::new(3000.0 / scale + x, 10.0),
                        place: 0,
                        group: None,
                    },
                    &[
                        (ids[0], Some(Point::ORIGIN), 1.0),
                        (ids[1], Some(Point::new(3000.0, 0.0)), 1.0),
                    ],
                );
                assert_eq!(
                    addresses(&windows.open[1].1)[target],
                    "a",
                    "{kind:?}, tab {target}, from the left: {from_left}"
                );
            }
        }
    }
}

#[test]
fn a_tab_let_go_is_on_a_row_only_outside_its_own_window() {
    let pane = |number, x| Pane {
        number,
        corner: Some(Point::new(x, 100.0)),
        size: Size::new(800.0, 600.0),
        scale: 2.0,
    };
    let source = pane(1, 0.0);
    let others = [pane(2, 1700.0), pane(3, 1700.0), pane(4, 100.0)];
    let at = |x, y| dropped_on(source, &others, Point::new(x, y));
    // Screen pixels are the window's times its scale: the first of the two that lie there.
    assert_eq!(at(855.0, 5.0), Drop::Row(2, 5.0));
    assert_eq!(at(855.0, moved::row_height() + 1.0), Drop::Elsewhere);
    // Over its own window, also where another lies under it.
    assert_eq!(at(60.0, 5.0), Drop::Elsewhere);
    // On no window.
    assert_eq!(at(855.0, -200.0), Drop::Elsewhere);
    let unplaced = Pane {
        corner: None,
        ..source
    };
    assert_eq!(
        dropped_on(unplaced, &others, Point::new(855.0, 5.0)),
        Drop::Elsewhere
    );
}

/// Adds a window with a tab that shows `address`.
fn add_window(windows: &mut Windows, address: &str) -> window::Id {
    let program = windows.open[0].1.program.clone();
    let mut app = App::window(program, Options::default(), SYSTEM);
    show(&mut app, address);
    let id = window::Id::unique();
    windows.open.push((id, app));
    id
}

/// Drags the first tab of the first window and lets it go at `at` of the screen, in the
/// screen's pixels, with the windows at these corners and monitor scales, its own first.
fn drop_at(windows: &mut Windows, at: Point, places: &[moving::Place]) {
    let from = windows.open[0].0;
    let moving = tab(windows, 0, 0);
    let (_, corner, scale) = places[0];
    let corner = corner.expect("the source's corner");
    let text = windows.open[0].1.text_scale;
    let at = Point::new(
        (at.x - corner.x * scale) / (scale * text),
        (at.y - corner.y * scale) / (scale * text),
    );
    let _ = windows.dropped(
        from,
        moved::Request::Drag {
            tab: moving,
            at,
            place: 0,
            group: None,
        },
        places,
    );
}

/// Where two windows overlap, the drop goes to the one that had the keyboard last, not to the
/// one that was opened last.
#[test]
fn a_drop_goes_to_the_window_that_lies_on_top() {
    for focused in [1, 2] {
        let mut windows = windows(&["a", "b"], &["c"]);
        add_window(&mut windows, "d");
        let ids: Vec<window::Id> = windows.open.iter().map(|(id, _)| *id).collect();
        // The other one of the two, then this one, then the source.
        for window in [3 - focused, focused, 0] {
            let _ = windows.one(ids[window], Message::WindowFocused);
        }
        let other = Some(Point::new(3000.0, 0.0));
        drop_at(
            &mut windows,
            Point::new(3100.0, 10.0),
            &[
                (ids[0], Some(Point::ORIGIN), 1.0),
                (ids[1], other, 1.0),
                (ids[2], other, 1.0),
            ],
        );
        assert!(
            addresses(&windows.open[focused].1).contains(&"a".to_owned()),
            "window {focused} on top"
        );
    }
}

/// A window that asks whether it may close, or is closing, takes no tab: by the menu or by a
/// drag the tab stays where it was, also when another window lies under that one.
#[test]
fn a_tab_does_not_move_into_a_window_that_is_closing() {
    for asks in [true, false] {
        for by_drag in [false, true] {
            let mut windows = windows(&["a", "b"], &["c"]);
            let under = add_window(&mut windows, "d");
            let ids = [windows.open[0].0, windows.open[1].0, under];
            if asks {
                windows.open[1].1.close_question = Some(crate::close_question::Stop::Keep);
            } else {
                let _ = windows.open[1].1.request_close();
            }
            let _ = windows.one(ids[1], Message::WindowFocused);
            windows.tell_of_others(0);
            let number = windows.open[1].1.number;
            let offered = &windows.open[0].1.other_windows;
            assert_eq!(offered.len(), 1, "{asks}");
            assert_ne!(offered[0].0, number, "{asks}");
            if by_drag {
                let other = Some(Point::new(3000.0, 0.0));
                drop_at(
                    &mut windows,
                    Point::new(3100.0, 10.0),
                    &[
                        (ids[0], Some(Point::ORIGIN), 1.0),
                        (ids[1], other, 1.0),
                        (ids[2], other, 1.0),
                    ],
                );
            } else {
                windows.open[0].1.tab_move = Some(moved::Request::Menu {
                    tab: tab(&windows, 0, 0),
                    to: moved::To::Window(number),
                });
                let _ = windows.move_asked();
            }
            assert_eq!(windows.open.len(), 3, "{asks}, drag: {by_drag}");
            for (window, expected) in [&["a", "b"][..], &["c"], &["d"]].iter().enumerate() {
                assert_eq!(
                    addresses(&windows.open[window].1),
                    *expected,
                    "{asks}, drag: {by_drag}"
                );
            }
        }
    }
}

/// The question before closing that is answered with "Keep" leaves a window that takes tabs
/// again; "Cancel download and close" does not.
#[test]
fn a_window_that_was_kept_open_takes_tabs_again() {
    use crate::close_question::Stop as Answer;
    for (answer, closing) in [(Answer::Keep, false), (Answer::Cancel, true)] {
        let mut windows = windows(&["a"], &["c"]);
        windows.open[1].1.close_question = Some(Answer::Keep);
        let _ = windows.open[1].1.answer_close_question(answer);
        assert_eq!(windows.open[1].1.is_closing(), closing, "{answer:?}");
    }
}

/// Monitors with different scales: a window's corner comes in the logical pixels of its own
/// monitor, and its row is as high as that monitor makes it.
#[test]
fn a_drop_lands_where_the_pointer_is_across_monitors_of_different_scales() {
    // The source is on a monitor of scale 1 at the left, the other on one of scale 2, and
    // begins at 2000 of the screen's pixels.
    for (at, goes) in [
        (Point::new(2100.0, 10.0), true),
        // Below a row of scale 1, on one of scale 2.
        (Point::new(2100.0, 1.5 * moved::row_height()), true),
        (Point::new(2100.0, 2.5 * moved::row_height()), false),
        // Left of the window, though right of 1000, which is its corner's number.
        (Point::new(1500.0, 10.0), false),
    ] {
        let mut windows = windows(&["a", "b"], &["c"]);
        let ids = [windows.open[0].0, windows.open[1].0];
        drop_at(
            &mut windows,
            at,
            &[
                (ids[0], Some(Point::ORIGIN), 1.0),
                (ids[1], Some(Point::new(1000.0, 0.0)), 2.0),
            ],
        );
        let arrived = addresses(&windows.open[1].1).contains(&"a".to_owned());
        assert_eq!(arrived, goes, "{at:?}");
    }
    // And the source on the monitor of scale 2.
    let mut windows = windows(&["a", "b"], &["c"]);
    let ids = [windows.open[0].0, windows.open[1].0];
    drop_at(
        &mut windows,
        Point::new(100.0, 10.0),
        &[
            (ids[0], Some(Point::new(1000.0, 0.0)), 2.0),
            (ids[1], Some(Point::ORIGIN), 1.0),
        ],
    );
    assert!(addresses(&windows.open[1].1).contains(&"a".to_owned()));
}
