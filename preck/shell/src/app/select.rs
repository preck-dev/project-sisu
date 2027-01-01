// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with the drop-down list of a `<select>` (`docs/design/ux/select.md`):
//! opening it when the engine asks, the keys inside it, and answering. What is in it is
//! [`crate::select`]'s to say.
//!
//! The list has the keyboard while it is open ([`Focus::Select`]), and closes when the keyboard
//! goes anywhere else.

use iced::widget::scrollable::AbsoluteOffset;

use super::*;
use crate::engine::SelectAsk;
use crate::page_menu::{Action, Facts, entries};
use crate::select::{List, Outcome, Place};
use crate::select_view;

/// What the window keeps of the list while it is open.
#[derive(Clone, Debug)]
pub(super) struct Open {
    /// The engine's request that the list answers.
    number: u64,
    pub(super) list: List,
    /// Where the `<select>` is, in the page area's logical pixels.
    anchor: Place,
    /// The width at which the longest entry is whole, measured once.
    wanted: f32,
    /// How far the list is scrolled.
    pub(super) offset: f32,
    /// What the entries do, if this is the menu of the right mouse button.
    menu: Option<(Facts, Vec<Action>)>,
}

impl App {
    /// The list, while it is open.
    pub(super) fn select_data(&self) -> Option<List> {
        self.select.as_ref().map(|open| open.list.clone())
    }

    /// Where the open list stands in the page area.
    pub(super) fn select_place(&self) -> Option<Place> {
        let open = self.select.as_ref()?;
        let size = self.page_size?;
        Some(select_view::place(
            &open.list,
            open.anchor,
            open.wanted,
            size.width,
            size.height,
        ))
    }

    /// Opens the list that the shown page waits for, and closes the one that it no longer
    /// waits for.
    pub(super) fn follow_select(&mut self) -> Task<Message> {
        let asked = self.engine.as_ref().and_then(Engine::select_number);
        // With its options only for a list that is not open yet.
        let ask = match self.select {
            Some(_) => None,
            None => self.engine.as_ref().and_then(Engine::select_ask),
        };
        self.follow_select_of(asked, ask)
    }

    /// [`App::follow_select`], with what the engine said: the number that the shown tab waits
    /// with, and the request itself while no list is open.
    pub(super) fn follow_select_of(
        &mut self,
        asked: Option<u64>,
        ask: Option<SelectAsk>,
    ) -> Task<Message> {
        // A site's question is never covered by a page's words, and the box of a page's message
        // lies over its list.
        let may_show = self.tabs.active().content == Content::Web &&
            self.ours().is_none() &&
            self.permissions.question().is_none() &&
            self.page_message.is_none();
        if let Some(open) = &self.select {
            if Some(open.number) == asked && may_show {
                return Task::none();
            }
            return self.close_select(Outcome::Cancel);
        }
        let Some(ask) = ask else {
            return Task::none();
        };
        // A list that comes late does not take the keyboard from the address field, or from
        // wherever else the person has gone since the press.
        if !may_show || self.focus != Focus::Page {
            self.answer_select(ask.number, None);
            return Task::none();
        }
        let scale = self.pixel_scale();
        let (list, menu) = match ask.menu {
            Some(facts) => {
                let entries = entries(&facts, self.search_engine().name);
                let actions = entries.iter().map(|entry| entry.action).collect();
                (List::of_menu(&entries), Some((facts, actions)))
            },
            None => (List::new(&ask.groups, &ask.selected, ask.multiple), None),
        };
        let current = list.current;
        self.select = Some(Open {
            number: ask.number,
            wanted: select_view::wanted_width(&list),
            list,
            anchor: Place {
                x: ask.area.x / scale,
                y: ask.area.y / scale,
                width: ask.area.width / scale,
                height: ask.area.height / scale,
            },
            offset: 0.0,
            menu,
        });
        let focused = self.set_focus(Focus::Select(current));
        focused.chain(self.reveal_in_select())
    }

    fn answer_select(&self, number: u64, chosen: Option<Vec<usize>>) {
        if let Some(engine) = &self.engine {
            engine.dismiss_menu(number);
            engine.answer_select(number, chosen, self.zoom.ctrl);
        }
    }

    /// Closes the list with this end, with the keyboard back in the page if the list had it.
    pub(super) fn close_select(&mut self, outcome: Outcome) -> Task<Message> {
        if outcome == Outcome::Stay {
            return Task::none();
        }
        let Some(open) = self.select.take() else {
            return Task::none();
        };
        let chosen = match outcome {
            Outcome::Choose(chosen) => Some(chosen),
            _ => None,
        };
        // An entry of the menu is done once the keyboard is back in the page: what it opens may
        // take the keyboard elsewhere.
        let entry = open.menu.as_ref().and_then(|(facts, actions)| {
            let at = *chosen.as_ref()?.first()?;
            Some((*actions.get(at)?, facts.clone()))
        });
        if entry.is_none() {
            self.answer_select(open.number, chosen);
        }
        let focused = if matches!(self.focus, Focus::Select(_)) {
            self.set_focus(Focus::Page)
        } else {
            Task::none()
        };
        match entry {
            Some((action, facts)) => focused.chain(self.run_page_menu(open.number, action, &facts)),
            None => focused,
        }
    }

    /// What the open list ends with if the person goes elsewhere now.
    pub(super) fn select_leaving(&self) -> Option<Outcome> {
        self.select.as_ref().map(|open| open.list.leave())
    }

    /// Closes the list because the person went somewhere else: a press beside it, a new size of
    /// the window, the keyboard taken away. A list of several keeps what was marked.
    pub(super) fn leave_select(&mut self) -> Task<Message> {
        match self.select_leaving() {
            Some(outcome) => self.close_select(outcome),
            None => Task::none(),
        }
    }

    /// An option was pressed: with the pointer or an assistive tool.
    pub(super) fn select_press(&mut self, option: usize) -> Task<Message> {
        let Some(open) = self.select.as_mut() else {
            return Task::none();
        };
        match open.list.press(option) {
            Outcome::Stay => {
                let current = open.list.current;
                self.set_focus(Focus::Select(current))
            },
            outcome => self.close_select(outcome),
        }
    }

    /// The keys of the open list. `None` for a key that is the window's: it closes the list and
    /// then does what it does.
    pub(super) fn select_key(&mut self, shortcut: Shortcut) -> Option<Task<Message>> {
        let open = self.select.as_mut()?;
        let outcome = if shortcut.ctrl || shortcut.alt {
            None
        } else {
            open.list.key(shortcut.key, Instant::now())
        };
        let Some(outcome) = outcome else {
            // The command that the key stands for runs; what it moves the keyboard to stays.
            let _closed = self.leave_select();
            return None;
        };
        // The same press comes to the page as well, maybe after this: it is not the page's.
        self.select_took = Some(shortcut);
        Some(match outcome {
            Outcome::Stay => {
                let current = open.list.current;
                let focused = self.set_focus(Focus::Select(current));
                focused.chain(self.reveal_in_select())
            },
            outcome => self.close_select(outcome),
        })
    }

    /// Scrolls the list to the entry that the keys are on.
    fn reveal_in_select(&mut self) -> Task<Message> {
        let Some(place) = self.select_place() else {
            return Task::none();
        };
        let Some(open) = self.select.as_mut() else {
            return Task::none();
        };
        let Some(row) = open
            .list
            .current
            .and_then(|option| open.list.row_of(option))
        else {
            return Task::none();
        };
        // The words of the group over its first option are seen with it.
        let from = select_view::scrolled_to(
            open.offset,
            row.saturating_sub(1),
            open.list.rows.len(),
            place.height,
        );
        open.offset = select_view::scrolled_to(from, row, open.list.rows.len(), place.height);
        operation::scroll_to(
            widget::Id::new(select_view::SCROLL_ID),
            AbsoluteOffset {
                x: None,
                y: Some(open.offset),
            },
        )
    }

    /// The list was scrolled with the wheel or its bar.
    pub(super) fn select_scrolled(&mut self, offset: f32) -> Task<Message> {
        match self.select.as_mut() {
            Some(open) => open.offset = offset,
            None => return Task::none(),
        }
        // The rows that are built have other places now.
        if self.watched() {
            self.survey()
        } else {
            Task::none()
        }
    }

    /// The keyboard was put on an option, by a key, a press or an assistive tool: Enter takes
    /// that one.
    pub(super) fn select_moved_to(&mut self, option: usize) {
        if let Some(open) = self.select.as_mut() {
            open.list.current = Some(option);
        }
    }

    /// Whether the open list keeps this key event from the page: all presses while it is open,
    /// and the press that it took last, which may come here after it has closed.
    pub(super) fn select_keeps(&mut self, event: &keyboard::Event) -> bool {
        match event {
            keyboard::Event::KeyPressed { key, modifiers, .. } => {
                let taken = self.select_took.is_some() &&
                    self.select_took == keys::shortcut(key, *modifiers);
                if taken {
                    self.select_took = None;
                }
                taken || self.select.is_some()
            },
            keyboard::Event::KeyReleased { .. } => {
                self.select_took = None;
                false
            },
            _ => false,
        }
    }

    /// The list over the page area, while it is open.
    pub(super) fn select_layer(&self, focus: Focus) -> Option<Element<'_, Message>> {
        let open = self.select.as_ref()?;
        let place = self.select_place()?;
        let mut list = open.list.clone();
        if let Focus::Select(current) = focus {
            list.current = current;
        }
        Some(select_view::layer(
            self.paint,
            &list,
            place,
            open.offset,
            self.pixel_scale(),
            select_view::Handlers {
                press: Message::SelectPressed,
                scrolled: Message::SelectScrolled,
                inside: Message::InMenu,
                outside: Message::LeaveSelect,
            },
        ))
    }
}

#[cfg(test)]
#[path = "select_tests.rs"]
mod tests;
