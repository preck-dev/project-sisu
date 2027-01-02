// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where a tab or a group that is dragged along the row goes (rules GR5 to GR7 of
//! `docs/design/ux/tab-groups.md`) and where it is drawn while it is held (rule TB7 of
//! `tabs.md`). It reads the row as `group_row.rs` laid it out and answers one change at a time.
//! It has no window in it.

use std::time::Duration;

use crate::group_row::{Entry, Hit, Placed, Strip};
use crate::tab::group::GroupId;

/// How long a dragged tab is held on another tab or a label before that one is marked.
pub const HOLD: Duration = Duration::from_millis(500);

/// How near an end of the row, in logical pixels, a held thing makes a full row scroll.
const SCROLL_ZONE: f32 = 40.0;

/// How fast the row scrolls with the pointer at its end or beyond, in logical pixels a second.
const SCROLL_SPEED: f32 = 900.0;

/// How far, in logical pixels, lies between the front edge that passes a middle one way and the
/// one that passes it back, half of it on each side, so that nothing flickers. Also how far the
/// hand has to come back before it counts as going the other way.
const GIVE: f32 = 8.0;

/// Which way the hand is going, by the left edge of what it holds. A tremble does not turn it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Heading {
    farthest: f32,
    leftward: bool,
}

impl Heading {
    pub fn new(left: f32) -> Heading {
        Heading {
            farthest: left,
            leftward: false,
        }
    }

    /// Takes note of where the hand is now and answers whether it is going to the right.
    pub fn follow(&mut self, left: f32) -> bool {
        let back = if self.leftward {
            left - self.farthest
        } else {
            self.farthest - left
        };
        if back > GIVE {
            self.leftward = !self.leftward;
            self.farthest = left;
        } else if back < 0.0 {
            self.farthest = left;
        }
        !self.leftward
    }
}

/// What a dragged tab does where the hand has it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pull {
    /// It stays as it is.
    Stay,
    /// It takes this place in the list, in this group.
    Put {
        place: usize,
        group: Option<GroupId>,
    },
    /// It covers another tab or a label without having passed it. Held there, it joins that.
    Onto(Hit),
}

/// What is held, or stands in the row: its left edge from that of the whole row, and its width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub x: f32,
    pub width: f32,
}

impl Span {
    fn middle(self) -> f32 {
        self.x + self.width / 2.0
    }

    /// Whether what is held has passed `other`, which stands to that side of it, and whether it
    /// is onto it without having passed it. It has passed when its front edge, the one towards
    /// the other, has passed the middle of the other. It is onto the other from where that edge
    /// is a quarter of the narrower of the two over its face.
    fn against(self, other: Span, rightward: bool) -> (bool, bool) {
        let near = self.width.min(other.width) / 4.0;
        if rightward {
            let front = self.x + self.width;
            let passed = front >= other.middle() + GIVE / 2.0;
            (passed, !passed && front >= other.x + near)
        } else {
            let passed = self.x <= other.middle() - GIVE / 2.0;
            (passed, !passed && self.x <= other.x + other.width - near)
        }
    }
}

fn face(placed: &Placed) -> Span {
    Span {
        x: placed.x,
        width: placed.width,
    }
}

/// Where the face of the tab in this place is, if it is in sight.
pub fn tab_span(strip: &Strip, place: usize) -> Option<Span> {
    strip
        .items
        .iter()
        .find(|placed| matches!(placed.entry, Entry::Tab { index, .. } if index == place))
        .map(face)
}

/// What the group takes of the row, from its label to its last tab in sight.
pub fn group_span(strip: &Strip, group: GroupId) -> Option<Span> {
    if let Some(band) = strip.bands.iter().find(|band| band.group == group) {
        return Some(Span {
            x: band.left,
            width: band.right - band.left,
        });
    }
    strip
        .items
        .iter()
        .find(|placed| matches!(placed.entry, Entry::Label { group: own, .. } if own == group))
        .map(face)
}

/// Where a held thing is drawn when the hand has its left edge at `left`: there, but not beyond
/// what is seen of the row, nor beyond the first and the last thing in it. One that is wider
/// than what is seen moves for as long as it covers all of that.
pub fn held_at(strip: &Strip, left: f32, width: f32, scroll: f32) -> f32 {
    // The room before the first face, or before the band that it stands on.
    let pad = strip.items.first().map_or(0.0, |first| {
        strip
            .bands
            .iter()
            .map(|band| band.left)
            .fold(first.x, f32::min)
    });
    let least = scroll.max(pad);
    let most = (scroll + strip.room()).min(strip.content_width() - pad) - width;
    left.clamp(least.min(most), least.max(most))
}

/// How fast the row scrolls while a thing is held with the pointer at `x` of the row as it is
/// seen: below nothing towards the start, faster the nearer to an end, and not at all away from
/// both ends or in a row that is not full.
pub fn scroll_speed(strip: &Strip, x: f32) -> f32 {
    if !strip.scrolls() {
        return 0.0;
    }
    let zone = SCROLL_ZONE.min(strip.room() / 4.0).max(1.0);
    let near = |distance: f32| ((zone - distance) / zone).clamp(0.0, 1.0);
    SCROLL_SPEED * (near(strip.room() - x) - near(x))
}

/// What the tab in the place `from`, in the group `own`, does when the hand has its left edge at
/// `left`, counted from the left edge of the whole row, and is going to the right or not
/// (`rightward`): it is only onto what stands that way, so that what it has just passed, and
/// still lies half over, is not marked. `span` answers the first and the last place of the tabs
/// of a group.
pub fn pull(
    strip: &Strip,
    left: f32,
    rightward: bool,
    from: usize,
    own: Option<GroupId>,
    span: impl Fn(GroupId) -> Option<(usize, usize)>,
) -> Pull {
    let Some(me) = strip
        .items
        .iter()
        .position(|placed| matches!(placed.entry, Entry::Tab { index, .. } if index == from))
    else {
        return Pull::Stay;
    };
    let held = Span {
        x: left,
        width: strip.items[me].width,
    };
    // Past the right edge of its own band the tab leaves the group (rule GR6). To the left it
    // leaves by passing the label.
    if let Some(own) = own &&
        let Some(band) = strip.bands.iter().find(|band| band.group == own) &&
        held.middle() > band.right &&
        let Some((_, last)) = span(own)
    {
        return Pull::Put {
            place: last,
            group: None,
        };
    }
    let mut onto = None;
    for (beside, on_right) in [(me.checked_sub(1), false), (Some(me + 1), true)] {
        let Some(placed) = beside.and_then(|at| strip.items.get(at)) else {
            continue;
        };
        let (passed, covers) = held.against(face(placed), on_right);
        let covers = covers && on_right == rightward;
        match placed.entry {
            Entry::Tab { index, group } => {
                if passed {
                    return Pull::Put {
                        place: index,
                        group,
                    };
                }
                if covers && (group.is_none() || group != own) {
                    onto = Some(Hit::Tab(index));
                }
            },
            Entry::Label { group, folded, .. } => {
                let Some((first, last)) = span(group) else {
                    continue;
                };
                if passed {
                    // A folded group is passed whole. An open one is entered between its label
                    // and its first tab, from the left, and left to the left of the label.
                    let (place, group) = match (on_right, folded) {
                        (true, true) => (last, None),
                        (true, false) => (first - 1, Some(group)),
                        (false, _) => (first, None),
                    };
                    return Pull::Put { place, group };
                }
                if covers && own != Some(group) {
                    onto = Some(Hit::Label(group));
                }
            },
        }
    }
    onto.map_or(Pull::Stay, Pull::Onto)
}

/// Which way the group whose label is dragged moves when the hand has its left edge at `left`:
/// -1, 1 or not at all. It moves when its front edge passes the middle of what stands beside it,
/// which is a tab in no group or another group whole (rule GR7).
pub fn group_step(strip: &Strip, left: f32, dragged: GroupId) -> isize {
    let of = |placed: &Placed| match placed.entry {
        Entry::Label { group, .. } => Some(group),
        Entry::Tab { group, .. } => group,
    };
    let own = |placed: &Placed| of(placed) == Some(dragged);
    let (Some(first), Some(width)) = (
        strip.items.iter().position(own),
        group_span(strip, dragged).map(|span| span.width),
    ) else {
        return 0;
    };
    let last = strip.items.iter().rposition(own).unwrap_or(first);
    let held = Span { x: left, width };
    let passes = |at: usize, rightward: bool| {
        strip.items.get(at).is_some_and(|placed| {
            let whole = of(placed)
                .and_then(|group| group_span(strip, group))
                .unwrap_or_else(|| face(placed));
            held.against(whole, rightward).0
        })
    };
    if first.checked_sub(1).is_some_and(|at| passes(at, false)) {
        -1
    } else if passes(last + 1, true) {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests;
