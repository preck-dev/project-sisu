// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::*;
use crate::group_row::{Sizes, entries};
use crate::tab::group::Colour;
use crate::tab::{Tab, TabId, Tabs};

const SIZES: Sizes = Sizes {
    room: 4000.0,
    pad: 4.0,
    inside: 2.0,
    least: 96.0,
    most: 220.0,
};

fn lay_out_in(tabs: &Tabs, room: f32) -> Strip {
    Strip::new(
        &entries(tabs.iter().map(|tab| tab.group), |id| {
            tabs.group(id).map(|group| (60.0, group.folded))
        }),
        Sizes { room, ..SIZES },
    )
}

fn lay_out(tabs: &Tabs) -> Strip {
    lay_out_in(tabs, SIZES.room)
}

/// A list of tabs, and the numbers that they had in the order they were opened.
struct Row {
    tabs: Tabs,
    ids: Vec<TabId>,
    heading: Heading,
}

impl Row {
    fn new(count: usize) -> Row {
        let mut tabs = Tabs::default();
        for _ in 1..count {
            tabs.open(Tab::default());
        }
        let ids = tabs.iter().map(|tab| tab.id).collect();
        Row {
            tabs,
            ids,
            heading: Heading::default(),
        }
    }

    /// The tab with this number is taken, where it stands.
    fn take(&mut self, number: usize) -> f32 {
        let from = self.tabs.place_of(self.ids[number]).expect("a tab");
        let left = self.face(Hit::Tab(from)).x;
        self.heading = Heading::new(left);
        left
    }

    fn group(&mut self, places: std::ops::RangeInclusive<usize>) -> GroupId {
        let (id, _) = self.tabs.new_group(*places.start()).expect("a tab");
        for place in places.skip(1) {
            self.tabs.add_to_group(place, id);
        }
        id
    }

    /// The tabs as they stand, by the order they were opened in, and the group of each.
    fn state(&self) -> Vec<(usize, Option<GroupId>)> {
        self.tabs
            .iter()
            .map(|tab| {
                let number = self.ids.iter().position(|id| *id == tab.id).expect("ours");
                (number, tab.group)
            })
            .collect()
    }

    fn face(&self, hit: Hit) -> Span {
        let strip = lay_out(&self.tabs);
        strip
            .items
            .iter()
            .find(|placed| match placed.entry {
                Entry::Tab { index, .. } => hit == Hit::Tab(index),
                Entry::Label { group, .. } => hit == Hit::Label(group),
            })
            .map(face)
            .expect("in sight")
    }

    /// Where the left edge of a held tab is when its right edge is this far across a face.
    fn over(&self, hit: Hit, part: f32) -> f32 {
        let face = self.face(hit);
        let width = lay_out(&self.tabs).tab_width;
        face.x + face.width * part - width
    }

    /// Holds the tab with this number with its left edge at `left`, until it moves no more.
    fn drag(&mut self, number: usize, left: f32) -> Option<Hit> {
        let rightward = self.heading.follow(left);
        for _ in 0..24 {
            let from = self.tabs.place_of(self.ids[number]).expect("a tab");
            let own = self.tabs.get(from).and_then(|tab| tab.group);
            let tabs = &self.tabs;
            match pull(&lay_out(tabs), left, rightward, from, own, |id| {
                tabs.span(id)
            }) {
                Pull::Stay => return None,
                Pull::Onto(hit) => return Some(hit),
                Pull::Put { place, group } => {
                    if (place, group) == (from, own) {
                        return None;
                    }
                    self.tabs.put(from, place, group);
                },
            }
        }
        panic!("the row never settles at {left}: {:?}", self.state());
    }

    fn side_by_side(&self) {
        let groups: Vec<Option<GroupId>> = self.tabs.iter().map(|tab| tab.group).collect();
        for (at, group) in groups.iter().enumerate() {
            if let Some(group) = group {
                let (first, last) = self.tabs.span(*group).expect("has tabs");
                assert!(
                    groups[first..=last]
                        .iter()
                        .all(|other| *other == Some(*group)),
                    "{at}: {groups:?}"
                );
            }
        }
    }
}

#[test]
fn tb7_a_neighbour_makes_room_once_the_front_edge_passes_its_middle() {
    let mut row = Row::new(3);
    let start = row.state();
    let taken = row.take(0);
    let width = row.face(Hit::Tab(0)).width;
    // The front edge 3 pixels past the neighbour's middle.
    let there = row.over(Hit::Tab(1), 0.5);
    assert_eq!(row.drag(0, there + 3.0), Some(Hit::Tab(1)));
    assert_eq!(row.state(), start, "nothing has moved");
    assert_eq!(row.drag(0, there + 5.0), None);
    let swapped = [(1, None), (0, None), (2, None)];
    assert_eq!(row.state(), swapped);
    assert!(
        there + 5.0 - taken < 0.6 * width,
        "after about half a tab of travel"
    );
    // The neighbour stands on the other side now: a hand that trembles moves nothing.
    for by in [1.0, 8.0, 1.0, 8.0, 5.0] {
        row.drag(0, there + by);
        assert_eq!(row.state(), swapped, "{by}");
    }
    // And back, when the other edge passes the neighbour's middle in its new place.
    let first = row.face(Hit::Tab(0));
    row.drag(0, first.middle() - 3.0);
    assert_eq!(row.state(), swapped);
    row.drag(0, first.middle() - 5.0);
    assert_eq!(row.state(), start);
}

#[test]
fn tb7_a_tab_gets_to_both_ends_of_the_row_past_a_narrower_label() {
    for (folded_at, dragged) in [(0, 3), (3, 0)] {
        let mut row = Row::new(4);
        let group = row.group(folded_at..=folded_at);
        row.tabs.select(1);
        row.tabs.toggle_folded(group).expect("folds");
        row.take(dragged);
        // As far as it is drawn, to the end where the folded label is and back to the other.
        for far in if folded_at == 0 {
            [-500.0, 5000.0]
        } else {
            [5000.0, -500.0]
        } {
            let strip = lay_out(&row.tabs);
            row.drag(dragged, held_at(&strip, far, strip.tab_width, 0.0));
            let end = if far < 0.0 { 0 } else { 3 };
            assert_eq!(row.state()[end], (dragged, None), "{far}");
        }
    }
}

#[test]
fn gr5_a_tab_a_quarter_over_another_is_onto_it() {
    let mut row = Row::new(3);
    row.take(0);
    assert_eq!(row.drag(0, row.over(Hit::Tab(1), 0.2)), None);
    for part in [0.26, 0.4, 0.5] {
        assert_eq!(
            row.drag(0, row.over(Hit::Tab(1), part)),
            Some(Hit::Tab(1)),
            "{part}"
        );
    }
}

#[test]
fn gr5_a_tab_that_was_just_passed_is_not_marked_until_the_hand_comes_back() {
    let mut row = Row::new(3);
    row.take(0);
    let past = row.over(Hit::Tab(1), 0.5) + 7.0;
    // It lies half over the one that it has passed.
    assert_eq!(row.drag(0, past), None);
    assert_eq!(row.drag(0, past), None);
    assert_eq!(row.drag(0, past - 7.0), None, "a tremble");
    assert_eq!(row.drag(0, past - 9.0), Some(Hit::Tab(0)));
    assert_eq!(row.state()[0], (1, None), "not passed back");
}

#[test]
fn gr6_an_open_group_is_joined_between_its_label_and_its_first_tab() {
    let mut row = Row::new(3);
    let group = row.group(1..=2);
    let start = row.state();
    row.take(0);
    let there = row.over(Hit::Label(group), 0.5);
    assert_eq!(row.drag(0, there + 3.0), Some(Hit::Label(group)));
    assert_eq!(row.state(), start);
    // Past the label it is in the group, in the same place in the list.
    row.drag(0, there + 5.0);
    assert_eq!(
        row.state(),
        [(0, Some(group)), (1, Some(group)), (2, Some(group))]
    );
    // And leaves it to the left again when it has passed the label that way.
    let label = row.face(Hit::Label(group));
    row.drag(0, label.middle() - 3.0);
    assert_eq!(row.state()[0], (0, Some(group)));
    row.drag(0, label.middle() - 5.0);
    assert_eq!(row.state(), start);
}

#[test]
fn gr6_a_tab_leaves_its_group_at_the_outer_edge_of_the_band() {
    let mut row = Row::new(4);
    let group = row.group(1..=2);
    let band = lay_out(&row.tabs).bands[0];
    let half = lay_out(&row.tabs).tab_width / 2.0;
    row.take(2);
    // Its middle within the band, it stays.
    assert_eq!(row.drag(2, band.right - half - 1.0), Some(Hit::Tab(3)));
    assert_eq!(row.state()[2], (2, Some(group)));
    // Past the edge it leaves, and stands right beside the group.
    row.drag(2, band.right - half + 1.0);
    assert_eq!(
        row.state(),
        [(0, None), (1, Some(group)), (2, None), (3, None)]
    );
    // The first of the group leaves before the label.
    row.take(1);
    let label = row.face(Hit::Label(group));
    row.drag(1, label.x - 1.0);
    assert_eq!(row.state(), [(0, None), (1, None), (2, None), (3, None)]);
}

#[test]
fn gr6_a_tab_put_between_two_tabs_of_a_group_joins_it() {
    let mut row = Row::new(3);
    let group = row.group(0..=1);
    row.take(2);
    // From the right, past the middle of the last tab of the group.
    row.drag(2, row.face(Hit::Tab(1)).middle() - 5.0);
    assert_eq!(
        row.state(),
        [(0, Some(group)), (2, Some(group)), (1, Some(group))]
    );
}

#[test]
fn gr5_a_tab_of_the_same_group_is_not_marked() {
    let mut row = Row::new(3);
    row.group(0..=2);
    row.take(0);
    assert_eq!(row.drag(0, row.over(Hit::Tab(1), 0.4)), None);
}

#[test]
fn gr5_a_folded_group_is_marked_on_its_label_and_passed_whole() {
    let mut row = Row::new(4);
    let group = row.group(1..=2);
    // The shown tab is the first, so the group folds.
    row.tabs.toggle_folded(group).expect("folds");
    row.take(0);
    assert_eq!(
        row.drag(0, row.over(Hit::Label(group), 0.5)),
        Some(Hit::Label(group))
    );
    row.drag(0, row.over(Hit::Label(group), 1.0));
    assert_eq!(
        row.state(),
        [(1, Some(group)), (2, Some(group)), (0, None), (3, None)]
    );
    let label = row.face(Hit::Label(group));
    row.drag(0, label.x - 1.0);
    assert_eq!(
        row.state(),
        [(0, None), (1, Some(group)), (2, Some(group)), (3, None)]
    );
}

/// A row with an open group, a folded one and one at the end.
fn mixed_row() -> Row {
    let mut row = Row::new(8);
    row.group(1..=3);
    let folded = row.group(4..=4);
    row.tabs.toggle_folded(folded).expect("folds");
    row.group(6..=7);
    row
}

/// Wherever the hand jumps, the row settles (no tab goes to and fro under a still hand) and the
/// tabs of every group stay side by side.
#[test]
fn any_drag_settles_and_keeps_the_groups_together() {
    let mut seed: u32 = 1;
    let mut random = |most: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) as usize % most
    };
    for _ in 0..400 {
        let mut row = mixed_row();
        for _ in 0..20 {
            let shown: Vec<usize> = lay_out(&row.tabs)
                .items
                .iter()
                .filter_map(|placed| match placed.entry {
                    Entry::Tab { index, .. } => Some(index),
                    Entry::Label { .. } => None,
                })
                .collect();
            let place = shown[random(shown.len())];
            let id = row.tabs.get(place).expect("a tab").id;
            let number = row.ids.iter().position(|other| *other == id).expect("ours");
            let width = lay_out(&row.tabs).content_width() as usize;
            row.take(number);
            row.drag(number, random(width + 200) as f32 - 200.0);
            row.side_by_side();
        }
    }
}

/// A hand that trembles by a pixel, anywhere along the row, does not make it flicker.
#[test]
fn a_trembling_hand_makes_nothing_flicker() {
    for number in [0, 2, 5, 7] {
        let mut row = mixed_row();
        row.take(number);
        let width = lay_out(&row.tabs).content_width() as i32;
        let there = (-150..width).step_by(3);
        for left in there.clone().chain(there.rev()) {
            let left = left as f32;
            row.drag(number, left);
            let seen: Vec<_> = [1.0, 0.0, 1.0, 0.0, 1.0]
                .iter()
                .map(|by| {
                    row.drag(number, left + by);
                    row.state()
                })
                .collect();
            assert!(
                seen.windows(2).all(|pair| pair[0] == pair[1]),
                "tab {number} at {left}: {seen:?}"
            );
        }
    }
}

#[test]
fn gr7_a_group_passes_what_stands_beside_it_at_its_front_edge() {
    let mut row = Row::new(5);
    let group = row.group(1..=1);
    let other = row.group(2..=3);
    row.tabs.colour_group(other, Colour::Teal);
    let strip = lay_out(&row.tabs);
    let held = group_span(&strip, group).expect("in the row");
    // The group is wider than the tab on its left.
    let first = row.face(Hit::Tab(0));
    assert_eq!(group_step(&strip, first.middle() - 3.0, group), 0);
    assert_eq!(group_step(&strip, first.middle() - 5.0, group), -1);
    // And narrower than the group on its right.
    let beside = group_span(&strip, other).expect("in the row");
    let at = beside.middle() - held.width;
    assert_eq!(group_step(&strip, at + 3.0, group), 0);
    assert_eq!(group_step(&strip, at + 5.0, group), 1);
}

#[test]
fn gr7_a_wide_group_gets_to_both_ends_and_does_not_flicker() {
    let mut row = Row::new(5);
    let group = row.group(1..=3);
    let folded = row.group(4..=4);
    row.tabs.select(0);
    row.tabs.toggle_folded(folded).expect("folds");
    // As far as it is drawn, past a tab and past a folded label, both narrower than it.
    for (far, first) in [(-500.0, 0), (5000.0, 2), (-500.0, 0)] {
        for _ in 0..4 {
            let strip = lay_out(&row.tabs);
            let width = group_span(&strip, group).expect("in the row").width;
            let by = group_step(&strip, held_at(&strip, far, width, 0.0), group);
            if by != 0 {
                row.tabs.move_group(group, by);
            }
        }
        assert_eq!(row.tabs.span(group).expect("has tabs").0, first, "{far}");
        let strip = lay_out(&row.tabs);
        let width = group_span(&strip, group).expect("in the row").width;
        assert_eq!(
            group_step(&strip, held_at(&strip, far, width, 0.0), group),
            0
        );
    }
}

#[test]
fn tb7_what_is_held_is_drawn_under_the_hand_and_within_the_row() {
    let row = Row::new(3);
    let strip = lay_out(&row.tabs);
    let width = strip.tab_width;
    assert_eq!(held_at(&strip, 100.5, width, 0.0), 100.5);
    assert_eq!(held_at(&strip, -40.0, width, 0.0), 4.0);
    let end = strip.content_width() - 4.0 - width;
    assert_eq!(held_at(&strip, 4000.0, width, 0.0), end);

    // In a row that scrolls, within what is seen.
    let many = Row::new(20);
    let strip = lay_out_in(&many.tabs, 500.0);
    let width = strip.tab_width;
    assert_eq!(held_at(&strip, 0.0, width, 300.0), 300.0);
    assert_eq!(held_at(&strip, 2000.0, width, 300.0), 800.0 - width);
    // What is wider than what is seen still moves.
    assert_eq!(held_at(&strip, 200.0, 700.0, 300.0), 200.0);
    assert_eq!(held_at(&strip, 500.0, 700.0, 300.0), 300.0);
}

#[test]
fn a_full_row_scrolls_faster_the_nearer_to_an_end() {
    let many = Row::new(20);
    let strip = lay_out_in(&many.tabs, 500.0);
    assert_eq!(scroll_speed(&strip, 250.0), 0.0);
    assert_eq!(scroll_speed(&strip, SCROLL_ZONE), 0.0);
    assert_eq!(scroll_speed(&strip, 500.0 - SCROLL_ZONE), 0.0);
    assert!(scroll_speed(&strip, 30.0) < 0.0);
    assert!(scroll_speed(&strip, 10.0) < scroll_speed(&strip, 30.0));
    assert!(scroll_speed(&strip, 490.0) > scroll_speed(&strip, 470.0));
    assert_eq!(scroll_speed(&strip, -50.0), -SCROLL_SPEED);
    assert_eq!(scroll_speed(&strip, 600.0), SCROLL_SPEED);
    // A row that is not full stays.
    assert_eq!(scroll_speed(&lay_out_in(&many.tabs, 4000.0), 0.0), 0.0);
}
