// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The window's side of dragging a tab or the label of a group along the row (rules TB7 of
//! `docs/design/ux/tabs.md` and GR5 to GR7 of `docs/design/ux/tab-groups.md`). Where the dragged
//! thing goes is `tab_drag.rs`'s to say; here the list and the engine's pages follow, and the
//! hold that marks what a tab is dropped onto is timed.

use iced::Task;

use super::address::after;
use super::{App, Message};
use crate::group_row::Hit;
use crate::strings;
use crate::tab::TabId;
use crate::tab::group::{Group, GroupId};
use crate::tab_drag::{HOLD, Pull, group_step, pull};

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
    /// The number of the hold that is being timed, so that an earlier one marks nothing.
    hold: u64,
    marked: bool,
}

impl App {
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

    /// The pointer moved to `x` over the row while something is held.
    pub(super) fn drag_to(&mut self, x: f32) -> Task<Message> {
        if !self.hand.dragging(x) {
            return Task::none();
        }
        let at = x + self.tab_scroll;
        match self.drag.held {
            Some(Held::Tab { tab, .. }) => self.drag_tab(tab, at),
            Some(Held::Group { group, .. }) => self.drag_group(group, at),
            None => Task::none(),
        }
    }

    fn drag_tab(&mut self, tab: TabId, at: f32) -> Task<Message> {
        let Some(from) = self.tabs.place_of(tab) else {
            return Task::none();
        };
        let own = self.tabs.get(from).and_then(|tab| tab.group);
        let tabs = &self.tabs;
        match pull(&self.strip_now(), at, from, own, |id| tabs.span(id)) {
            Pull::Stay => {
                self.let_go_of_onto();
                Task::none()
            },
            Pull::Put { place, group } => {
                self.let_go_of_onto();
                match self.tabs.put(from, place, group) {
                    Some((from, to)) => self.follow_move(from, to),
                    None => Task::none(),
                }
            },
            Pull::Onto(hit) => {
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
            },
        }
    }

    /// The pointer has stayed on a tab or a label for long enough.
    pub(super) fn tab_held(&mut self, hold: u64) {
        if hold == self.drag.hold && self.drag.onto.is_some() {
            self.drag.marked = true;
        }
    }

    fn drag_group(&mut self, group: GroupId, at: f32) -> Task<Message> {
        // A pointer that jumped passes more than one thing.
        for _ in 0..self.tabs.len() {
            let by = group_step(&self.strip_now(), at, group);
            if by == 0 || !self.shift_group(group, by) {
                break;
            }
        }
        Task::none()
    }

    /// Moves a group one step, with the engine's pages. The row does not scroll after the shown
    /// tab: it would move under the pointer. Says whether anything moved.
    fn shift_group(&mut self, group: GroupId, by: isize) -> bool {
        let moves = self.tabs.move_group(group, by);
        for &(from, to) in &moves {
            self.carry_move(from, to);
        }
        !moves.is_empty()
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
                    None => Task::none(),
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
                Task::none()
            },
        })
    }
}

#[cfg(test)]
mod tests;
