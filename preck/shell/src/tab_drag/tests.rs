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
}

impl Row {
    fn new(count: usize) -> Row {
        let mut tabs = Tabs::default();
        for _ in 1..count {
            tabs.open(Tab::default());
        }
        let ids = tabs.iter().map(|tab| tab.id).collect();
        Row { tabs, ids }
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

    /// Where the left edge of a held tab is when its middle is this far across a face.
    fn over(&self, hit: Hit, part: f32) -> f32 {
        let face = self.face(hit);
        let width = lay_out(&self.tabs).tab_width;
        face.x + face.width * part - width / 2.0
    }

    /// Holds the tab with this number with its left edge at `left`, until it moves no more.
    fn drag(&mut self, number: usize, left: f32) -> Option<Hit> {
        for _ in 0..24 {
            let from = self.tabs.place_of(self.ids[number]).expect("a tab");
            let own = self.tabs.get(from).and_then(|tab| tab.group);
            let tabs = &self.tabs;
            match pull(&lay_out(tabs), left, from, own, |id| tabs.span(id)) {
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
fn tb7_a_neighbour_slides_aside_when_the_middle_passes_its_middle() {
    let mut row = Row::new(3);
    let start = row.state();
    let second = row.face(Hit::Tab(1));
    let width = second.width;
    // The held tab's middle, a pixel short of the neighbour's.
    assert_eq!(
        row.drag(0, second.middle() - width / 2.0 - 1.0),
        Some(Hit::Tab(1))
    );
    assert_eq!(row.state(), start, "nothing has moved");
    assert_eq!(row.drag(0, second.middle() - width / 2.0 + 1.0), None);
    let swapped = [(1, None), (0, None), (2, None)];
    assert_eq!(row.state(), swapped);
    // The neighbour stands on the other side now: a pointer that trembles moves nothing.
    for by in [-3.0, 3.0, -3.0, 0.0] {
        row.drag(0, second.middle() - width / 2.0 + by);
        assert_eq!(row.state(), swapped, "{by}");
    }
    // And back, when the middle passes it again.
    let first = row.face(Hit::Tab(0));
    row.drag(0, first.middle() - width / 2.0 + 2.0);
    assert_eq!(row.state(), swapped);
    row.drag(0, first.middle() - width / 2.0 - 1.0);
    assert_eq!(row.state(), start);
}

#[test]
fn tb7_a_tab_gets_to_both_ends_of_the_row() {
    let mut row = Row::new(4);
    let group = row.group(0..=0);
    row.tabs.select(1);
    row.tabs.toggle_folded(group).expect("folds");
    // As far to the left as it is drawn: it passes a folded label, which is narrower than it.
    let strip = lay_out(&row.tabs);
    let left = held_at(&strip, -500.0, strip.tab_width, 0.0);
    row.drag(3, left);
    assert_eq!(row.state()[0], (3, None));
    let strip = lay_out(&row.tabs);
    let right = held_at(&strip, 5000.0, strip.tab_width, 0.0);
    row.drag(3, right);
    assert_eq!(row.state()[3], (3, None));
}

#[test]
fn gr5_a_tab_that_covers_another_is_onto_it() {
    let mut row = Row::new(3);
    let second = row.face(Hit::Tab(1));
    // From short of its face to short of its middle.
    assert_eq!(row.drag(0, second.x - second.width / 2.0 - 2.0), None);
    for part in [0.01, 0.25, 0.49] {
        assert_eq!(
            row.drag(0, row.over(Hit::Tab(1), part)),
            Some(Hit::Tab(1)),
            "{part}"
        );
    }
}

#[test]
fn gr6_an_open_group_is_joined_between_its_label_and_its_first_tab() {
    let mut row = Row::new(3);
    let group = row.group(1..=2);
    let start = row.state();
    let label = row.face(Hit::Label(group));
    let width = lay_out(&row.tabs).tab_width;
    // The leading part of the tab, as wide as the label, is what passes the label.
    let leading = |middle: f32| middle + label.width / 2.0 - width;
    assert_eq!(
        row.drag(0, leading(label.middle() - 2.0)),
        Some(Hit::Label(group))
    );
    assert_eq!(row.state(), start);
    // Past the label it is in the group, in the same place in the list.
    row.drag(0, leading(label.middle() + 2.0));
    assert_eq!(
        row.state(),
        [(0, Some(group)), (1, Some(group)), (2, Some(group))]
    );
    // And leaves it to the left again when it has passed the label that way.
    let label = row.face(Hit::Label(group));
    row.drag(0, label.x + 2.0);
    assert_eq!(row.state()[0], (0, Some(group)));
    row.drag(0, label.x - 1.0);
    assert_eq!(row.state(), start);
}

#[test]
fn gr6_a_tab_leaves_its_group_at_the_outer_edge_of_the_band() {
    let mut row = Row::new(4);
    let group = row.group(1..=2);
    let band = lay_out(&row.tabs).bands[0];
    let half = lay_out(&row.tabs).tab_width / 2.0;
    // Its middle within the band, it stays.
    assert_eq!(row.drag(2, band.right - half - 1.0), None);
    assert_eq!(row.state()[2], (2, Some(group)));
    // Past the edge it leaves, and stands right beside the group.
    row.drag(2, band.right - half + 1.0);
    assert_eq!(
        row.state(),
        [(0, None), (1, Some(group)), (2, None), (3, None)]
    );
    // The first of the group leaves before the label.
    let label = row.face(Hit::Label(group));
    row.drag(1, label.x - 1.0);
    assert_eq!(row.state(), [(0, None), (1, None), (2, None), (3, None)]);
}

#[test]
fn gr6_a_tab_put_between_two_tabs_of_a_group_joins_it() {
    let mut row = Row::new(3);
    let group = row.group(0..=1);
    // From the right, past the middle of the last tab of the group.
    row.drag(2, row.over(Hit::Tab(1), 0.45));
    assert_eq!(
        row.state(),
        [(0, Some(group)), (2, Some(group)), (1, Some(group))]
    );
}

#[test]
fn gr5_a_tab_of_the_same_group_is_not_marked() {
    let mut row = Row::new(3);
    row.group(0..=2);
    assert_eq!(row.drag(0, row.over(Hit::Tab(1), 0.25)), None);
}

#[test]
fn gr5_a_folded_group_is_marked_on_its_label_and_passed_whole() {
    let mut row = Row::new(4);
    let group = row.group(1..=2);
    // The shown tab is the first, so the group folds.
    row.tabs.toggle_folded(group).expect("folds");
    let label = row.face(Hit::Label(group));
    let width = lay_out(&row.tabs).tab_width;
    let right_edge_at = |x: f32| x - width;
    assert_eq!(
        row.drag(0, right_edge_at(label.x + label.width * 0.75)),
        Some(Hit::Label(group))
    );
    row.drag(0, right_edge_at(label.x + label.width + 1.0));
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
fn gr7_a_group_passes_what_stands_beside_it_at_its_middle() {
    let mut row = Row::new(5);
    let group = row.group(1..=1);
    let other = row.group(2..=3);
    row.tabs.colour_group(other, Colour::Teal);
    let strip = lay_out(&row.tabs);
    let held = group_span(&strip, group).expect("in the row");
    let first = row.face(Hit::Tab(0));
    // The group is wider than the tab: it has passed once it covers it.
    assert_eq!(group_step(&strip, first.x + 2.0, group), 0);
    assert_eq!(group_step(&strip, first.x, group), -1);
    // The other group is wider: the middle of the held one has to pass its middle.
    let beside = group_span(&strip, other).expect("in the row");
    let at = beside.middle() - held.width / 2.0;
    assert_eq!(group_step(&strip, at - 1.0, group), 0);
    assert_eq!(group_step(&strip, at + 1.0, group), 1);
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
