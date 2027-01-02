// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The window's side of dragging a tab or the label of a group along the row (rules TB7 of
//! `docs/design/ux/tabs.md` and GR5 to GR7 of `docs/design/ux/tab-groups.md`). Where the dragged
//! thing goes and where it is drawn is `tab_drag.rs`'s to say; here the list and the engine's
//! pages follow, the row scrolls, and the hold that marks what a tab is dropped onto is timed.

use std::time::{Duration, Instant};

use iced::Task;
use iced::widget::operation::{self, AbsoluteOffset};

use super::address::after;
use super::moved::out_of_row;
use super::{App, Message};
use crate::group_row::{Hit, Strip};
use crate::tab::TabId;
use crate::tab::group::{Group, GroupId};
use crate::tab_drag::{
    HOLD, Heading, Pull, group_span, group_step, held_at, pull, scroll_speed, tab_span,
};
use crate::tab_view::{Lifted, Taken};
use crate::{strings, tab_view};

/// The longest time that one step of the row's own scrolling counts for, so that a picture that
/// came late does not make the row jump.
const LONGEST_STEP: Duration = Duration::from_millis(50);

/// What was pressed, and what it was like then, which Escape puts back.
enum Held {
    Tab {
        tab: TabId,
        place: usize,
        group: Option<Group>,
    },
    Group {
        group: GroupId,
        first: usize,
    },
}

/// What the dragged tab is held on.
#[derive(Clone, Copy, PartialEq)]
enum Onto {
    Tab(TabId),
    Group(GroupId),
}

/// The drag that is going on, if one is. It counts only while the button is down (`Hand`).
#[derive(Default)]
pub(super) struct Drag {
    held: Option<Held>,
    onto: Option<Onto>,
    /// Where the pointer is in the window while the button is down (`app/moved.rs`).
    pub(super) at: Option<iced::Point>,
    /// Where the pointer is along the row as it is seen.
    x: f32,
    /// How far right of the left edge of what is held it was taken.
    grab: f32,
    /// Which way the hand is taking it, which says what it may be dropped onto.
    heading: Heading,
    /// When the row last scrolled by itself.
    scrolled: Option<Instant>,
    /// The number of the hold that is being timed, so that an earlier one marks nothing.
    hold: u64,
    marked: bool,
}

impl App {
    /// Takes note of where `hit`, about to be pressed with the pointer at `x`, is taken hold
    /// of. To be asked before the press shows the tab, which may scroll the row.
    pub(super) fn take_hold_of(&mut self, hit: Hit, x: f32) {
        let strip = self.strip_now();
        let face = match hit {
            Hit::Label(group) => group_span(&strip, group),
            Hit::Tab(place) => tab_span(&strip, place),
        };
        self.drag.x = x;
        let left = face.map_or(0.0, |face| face.x);
        self.drag.grab = x + self.tab_scroll - left;
        self.drag.heading = Heading::new(left);
        self.drag.scrolled = None;
    }

    /// A tab was pressed, the one in this place.
    pub(super) fn hold_tab(&mut self, place: usize, x: f32) {
        self.hand.press(x);
        self.drag.at = None;
        self.let_go_of_onto();
        self.drag.held = self.tabs.get(place).map(|tab| Held::Tab {
            tab: tab.id,
            place,
            group: tab.group.and_then(|id| self.tabs.group(id)).cloned(),
        });
    }

    /// The label of a group was pressed.
    pub(super) fn hold_group(&mut self, group: GroupId, x: f32) {
        self.hand.press(x);
        self.drag.at = None;
        self.let_go_of_onto();
        self.drag.held = self
            .tabs
            .span(group)
            .map(|(first, _)| Held::Group { group, first });
    }

    /// The pointer is no longer on what the dragged tab was held on.
    pub(super) fn let_go_of_onto(&mut self) {
        self.drag.onto = None;
        self.drag.marked = false;
    }

    /// The tab or the label that is marked: letting go now joins the dragged tab to it.
    pub(super) fn drag_mark(&self) -> Option<Hit> {
        if !self.drag.marked || !self.hand.is_down() {
            return None;
        }
        match self.drag.onto? {
            Onto::Tab(tab) => self.tabs.place_of(tab).map(Hit::Tab),
            Onto::Group(group) => Some(Hit::Label(group)),
        }
    }

    /// The pointer moved to `x` along the row while something is held.
    pub(super) fn drag_to(&mut self, x: f32) -> Task<Message> {
        if !self.hand.dragging(x) {
            return Task::none();
        }
        self.drag.x = x;
        self.drag_on()
    }

    /// Where the hand has the left edge of what is held, from that of the whole row.
    fn hand_left(&self) -> f32 {
        self.drag.x + self.tab_scroll - self.drag.grab
    }

    /// Puts what is held where the hand has it now, after the pointer or the row moved. The row
    /// does not scroll after the shown tab: it would move under the pointer.
    pub(super) fn drag_on(&mut self) -> Task<Message> {
        if !self.hand.is_moving() {
            return Task::none();
        }
        let left = self.hand_left();
        match self.drag.held {
            Some(Held::Tab { tab, .. }) => self.drag_tab(tab, left),
            Some(Held::Group { group, .. }) => self.drag_group(group, left),
            None => Task::none(),
        }
    }

    fn drag_tab(&mut self, tab: TabId, left: f32) -> Task<Message> {
        let rightward = self.drag.heading.follow(left);
        // A pointer that jumped passes more than one thing.
        for _ in 0..2 * self.tabs.len() {
            let Some(from) = self.tabs.place_of(tab) else {
                break;
            };
            let own = self.tabs.get(from).and_then(|tab| tab.group);
            let tabs = &self.tabs;
            let strip = self.strip_now();
            match pull(&strip, left, rightward, from, own, |id| tabs.span(id)) {
                Pull::Stay => break,
                Pull::Put { place, group } => {
                    if (place, group) == (from, own) {
                        break;
                    }
                    if let Some((from, to)) = self.tabs.put(from, place, group) {
                        self.carry_move(from, to);
                    }
                },
                Pull::Onto(hit) => return self.hold_onto(hit),
            }
        }
        self.let_go_of_onto();
        Task::none()
    }

    /// The dragged tab covers `hit`: the time until that is marked starts, if it was not
    /// running.
    fn hold_onto(&mut self, hit: Hit) -> Task<Message> {
        let onto = match hit {
            Hit::Tab(index) => self.tabs.get(index).map(|tab| Onto::Tab(tab.id)),
            Hit::Label(group) => Some(Onto::Group(group)),
        };
        if self.drag.onto == onto {
            return Task::none();
        }
        self.drag.onto = onto;
        self.drag.marked = false;
        self.drag.hold += 1;
        let hold = self.drag.hold;
        Task::perform(after(HOLD), move |()| Message::TabHeld(hold))
    }

    /// The pointer has stayed on a tab or a label for long enough.
    pub(super) fn tab_held(&mut self, hold: u64) {
        if hold == self.drag.hold && self.drag.onto.is_some() {
            self.drag.marked = true;
        }
    }

    fn drag_group(&mut self, group: GroupId, left: f32) -> Task<Message> {
        // A pointer that jumped passes more than one thing.
        for _ in 0..self.tabs.len() {
            let by = group_step(&self.strip_now(), left, group);
            if by == 0 || !self.shift_group(group, by) {
                break;
            }
        }
        Task::none()
    }

    /// Moves a group one step, with the engine's pages. The row does not scroll after the shown
    /// tab. Says whether anything moved.
    fn shift_group(&mut self, group: GroupId, by: isize) -> bool {
        let moves = self.tabs.move_group(group, by);
        for &(from, to) in &moves {
            self.carry_move(from, to);
        }
        !moves.is_empty()
    }

    /// The place of the tab that is dragged, which is the one the pointer is on however the row
    /// lies under it.
    pub(super) fn held_tab(&self) -> Option<usize> {
        match self.drag.held {
            Some(Held::Tab { tab, .. }) if self.hand.is_moving() => self.tabs.place_of(tab),
            _ => None,
        }
    }

    /// What is drawn under the pointer, above the row: nothing until the press is a drag.
    pub(super) fn lifted(&self, strip: &Strip) -> Option<Lifted> {
        if !self.hand.is_moving() {
            return None;
        }
        let (what, face) = match self.drag.held.as_ref()? {
            Held::Tab { tab, .. } => (
                Taken::Tab(*tab),
                tab_span(strip, self.tabs.place_of(*tab)?)?,
            ),
            Held::Group { group, .. } => (Taken::Group(*group), group_span(strip, *group)?),
        };
        let at = held_at(strip, self.hand_left(), face.width, self.tab_scroll);
        Some(Lifted {
            what,
            by: at - face.x,
        })
    }

    /// Whether the row is to scroll by itself: something is held near an end of it, and there
    /// is more of the row that way.
    pub(super) fn drag_scrolls(&self) -> bool {
        self.drag_scroll_speed() != 0.0
    }

    fn drag_scroll_speed(&self) -> f32 {
        let out = self
            .drag
            .at
            .is_some_and(|at| out_of_row(at, self.window_width));
        if !self.hand.is_moving() || self.drag.held.is_none() || out {
            return 0.0;
        }
        let strip = self.strip_now();
        let speed = scroll_speed(&strip, self.drag.x);
        let end = if speed < 0.0 { 0.0 } else { strip.farthest() };
        if (end - self.tab_scroll).abs() < 0.5 {
            0.0
        } else {
            speed
        }
    }

    /// A picture was made at `now` while the row scrolls by itself.
    pub(super) fn drag_scroll(&mut self, now: Instant) -> Task<Message> {
        let speed = self.drag_scroll_speed();
        if speed == 0.0 {
            self.drag.scrolled = None;
            return Task::none();
        }
        let Some(last) = self.drag.scrolled.replace(now) else {
            // The first picture only starts the clock, and asks for the next.
            return self.scroll_row(self.tab_scroll);
        };
        let seconds = now
            .saturating_duration_since(last)
            .min(LONGEST_STEP)
            .as_secs_f32();
        let farthest = self.strip_now().farthest();
        let to = (self.tab_scroll + speed * seconds).clamp(0.0, farthest);
        let scroll = self.scroll_row(to);
        Task::batch([scroll, self.drag_on()])
    }

    fn scroll_row(&mut self, to: f32) -> Task<Message> {
        self.tab_scroll = to;
        operation::scroll_to(
            tab_view::scroll_id(),
            AbsoluteOffset {
                x: Some(to),
                y: None,
            },
        )
    }

    /// The button was let go over the row: a marked tab or label takes the dragged tab (rule
    /// GR5). Says whether there was a drag, so that the release is not also a press on a label.
    pub(super) fn drop_held(&mut self) -> (bool, Task<Message>) {
        let dragged = self.hand.is_moving();
        let mark = self.drag_mark();
        self.hand.release();
        let held = self.drag.held.take();
        self.let_go_of_onto();
        let task = match (held, mark) {
            (Some(Held::Tab { tab, .. }), Some(mark)) => self.join(tab, mark),
            // What was dropped may be partly out of sight, after the row has scrolled.
            (Some(Held::Tab { .. }), None) if dragged => self.reveal_active(),
            _ => Task::none(),
        };
        (dragged, task)
    }

    fn join(&mut self, tab: TabId, onto: Hit) -> Task<Message> {
        let mut moves = Vec::new();
        let group = match onto {
            Hit::Label(group) => group,
            Hit::Tab(index) => match self.tabs.get(index).map(|tab| tab.group) {
                Some(Some(group)) => group,
                Some(None) => {
                    let Some((group, moved)) = self.tabs.new_group(index) else {
                        return Task::none();
                    };
                    moves.extend(moved);
                    self.tabs_said = self
                        .tabs
                        .group(group)
                        .map(|group| strings::group_made(group.label()));
                    group
                },
                None => return Task::none(),
            },
        };
        if let Some(from) = self.tabs.place_of(tab) {
            moves.extend(self.tabs.add_to_group(from, group));
        }
        let tasks: Vec<Task<Message>> = moves
            .into_iter()
            .map(|(from, to)| self.follow_move(from, to))
            .collect();
        Task::batch(tasks)
    }

    /// Ends the drag of a tab that leaves the window: the tab, with the place and the group it
    /// had at the press. Nothing for the drag of a group.
    pub(super) fn take_held_tab(&mut self) -> Option<(TabId, usize, Option<Group>)> {
        self.let_go_of_onto();
        match self.drag.held.take()? {
            Held::Tab { tab, place, group } => Some((tab, place, group)),
            held @ Held::Group { .. } => {
                self.drag.held = Some(held);
                None
            },
        }
    }

    /// Escape while something is dragged puts everything back as it was at the press (rules TB7
    /// and GR5). Says whether there was a drag to end.
    pub(super) fn cancel_drag(&mut self) -> Option<Task<Message>> {
        if !self.hand.cancel() {
            return None;
        }
        self.label_pressed = None;
        self.let_go_of_onto();
        Some(match self.drag.held.take()? {
            Held::Tab { tab, place, group } => {
                let Some(from) = self.tabs.place_of(tab) else {
                    return Some(Task::none());
                };
                match self.tabs.put_home(from, place, group) {
                    Some((from, to)) => self.follow_move(from, to),
                    None => self.reveal_active(),
                }
            },
            Held::Group { group, first } => {
                for _ in 0..self.tabs.len() {
                    let by = match self.tabs.span(group) {
                        Some((now, _)) if now > first => -1,
                        Some((now, _)) if now < first => 1,
                        _ => break,
                    };
                    if !self.shift_group(group, by) {
                        break;
                    }
                }
                self.reveal_in_row(Hit::Label(group))
            },
        })
    }
}

#[cfg(test)]
mod tests;
