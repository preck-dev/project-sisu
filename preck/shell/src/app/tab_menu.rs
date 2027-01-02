// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with the menu of a tab (rule GR3 of `docs/design/ux/tab-groups.md`;
//! what is kept of it serves the menu of a group too, `group_menu.rs`):
//! opening and closing it, the keys inside it, and what choosing an entry does. What is in it is
//! [`crate::tab_menu`]'s to say.

use super::*;
use crate::group_row::Hit;
use crate::menu::Move as Step;
use crate::tab::group::GroupId;
use crate::tab_menu::{Stop, TabMenu};
use crate::tab_menu_view;

/// What a menu of the row of tabs is about.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum About {
    Tab(TabId),
    Group(GroupId),
}

/// What the window keeps of the menu of a tab or of a group while it is open. One is open at
/// most.
#[derive(Clone, Copy, Debug)]
pub(super) struct Open {
    pub(super) about: About,
    /// The tab that was shown when it opened: showing another one closes it.
    pub(super) shown: TabId,
    /// Where the keyboard was, and the tab it was on, if it was on one.
    pub(super) back: Focus,
    back_tab: Option<TabId>,
}

impl App {
    /// The menu of a tab, while one is open.
    pub(super) fn tab_menu_data(&self) -> Option<TabMenu> {
        let open = self.tab_menu?;
        match open.about {
            About::Tab(tab) if open.shown == self.tabs.active().id => {
                let menu = TabMenu::new(&self.tabs, tab)?.with_windows(&self.other_windows);
                let place = self.tabs.place_of(tab)?;
                Some(match self.pinnable(place) {
                    Some(_) => menu.with_pin(),
                    None => menu,
                })
            },
            _ => None,
        }
    }

    /// Opens the menu of the tab in this place. Opened from the keyboard it has the keyboard on
    /// its first entry, and with the pointer on none.
    pub(super) fn open_tab_menu(&mut self, index: usize, from_keyboard: bool) -> Task<Message> {
        let Some(tab) = self.tabs.get(index).map(|tab| tab.id) else {
            return Task::none();
        };
        self.keep_open(About::Tab(tab));
        let here = self
            .tab_menu_data()
            .and_then(|menu| menu.first())
            .filter(|_| from_keyboard);
        self.set_focus(Focus::TabMenu(here))
    }

    /// Closes what else is open and notes that the menu about this is open. From another menu
    /// of the row, the place the keyboard goes back to stays the one before that menu.
    pub(super) fn keep_open(&mut self, about: About) {
        let (back, back_tab) = match self.tab_menu.take() {
            Some(open) => (open.back, open.back_tab),
            None => {
                let back = self.access_state().focus;
                let back_tab = match back {
                    Focus::Tab(at) => self.tabs.get(at).map(|tab| tab.id),
                    _ => None,
                };
                (back, back_tab)
            },
        };
        self.leave_menu();
        self.site.close_panel();
        self.downloads_open = false;
        self.close_panel_of_field();
        self.tab_menu = Some(Open {
            about,
            shown: self.tabs.active().id,
            back,
            back_tab,
        });
    }

    /// Where the keyboard was before the menu opened: a tab is found again by its number, as it
    /// may have moved.
    pub(super) fn before_tab_menu(&self, open: Open) -> Focus {
        open.back_tab
            .and_then(|tab| self.tabs.place_of(tab))
            .map_or(open.back, Focus::Tab)
    }

    /// Closes the menu because a command of another part of the window runs: the keyboard
    /// counts as where it was, and the command says where it goes from there.
    pub(super) fn leave_tab_menu(&mut self) {
        if let Some(open) = self.tab_menu.take() &&
            matches!(self.focus, Focus::TabMenu(_) | Focus::GroupMenu(_))
        {
            self.focus = self.before_tab_menu(open);
        }
    }

    /// Closes the menu, with the keyboard back where it was.
    pub(super) fn close_tab_menu(&mut self) -> Task<Message> {
        match self.tab_menu.take() {
            Some(open) => {
                let back = self.before_tab_menu(open);
                self.set_focus(back)
            },
            None => Task::none(),
        }
    }

    /// The right button was pressed on the row: on a tab or a label, that opens its menu.
    pub(super) fn tabs_context(&mut self) -> Task<Message> {
        match self.pointed_at() {
            Some(Hit::Tab(index)) => self.open_tab_menu(index, false),
            Some(Hit::Label(group)) => self.open_group_menu(group, false),
            None => Task::none(),
        }
    }

    /// An entry was chosen: with the pointer, a key or an assistive tool.
    pub(super) fn tab_menu_press(&mut self, stop: Stop) -> Task<Message> {
        let (Some(open), Some(menu)) = (self.tab_menu, self.tab_menu_data()) else {
            return Task::none();
        };
        if !menu.stops().contains(&stop) {
            return Task::none();
        }
        let tab = menu.tab;
        let Some(index) = self.tabs.place_of(tab) else {
            return Task::none();
        };
        // With the keyboard in the menu, or in the row before it, it goes to the tab that was
        // acted on; a press with the pointer leaves it where it was.
        let follow = matches!(self.focus, Focus::TabMenu(Some(_))) ||
            matches!(open.back, Focus::Tab(_) | Focus::Group(_));
        self.tab_menu = None;
        let to = match stop {
            Stop::MoveToNew => Some(moved::To::New),
            Stop::MoveTo(window) => Some(moved::To::Window(window)),
            _ => None,
        };
        if let Some(to) = to {
            self.tab_move = Some(moved::Request::Menu { tab, to });
            let back = self.before_tab_menu(open);
            return self.set_focus(back);
        }
        if stop == Stop::Close {
            self.focus = self.before_tab_menu(open);
            let was_shown = index == self.tabs.active_index();
            let closed = self.close_tab(index);
            if follow {
                let shown = self.set_focus(Focus::Tab(self.tabs.active_index()));
                return closed.chain(shown);
            }
            // Closing the shown tab has put the keyboard where the coming page wants it.
            if was_shown {
                return closed;
            }
            let back = self.before_tab_menu(open);
            return closed.chain(self.set_focus(back));
        }
        if stop == Stop::Pin {
            self.pin_tab(index);
        }
        let done = crate::tab_menu::choose(&mut self.tabs, tab, stop);
        let moved = done
            .moved
            .map_or_else(Task::none, |(from, to)| self.follow_move(from, to));
        self.tabs_said = done.said;
        let target = if follow {
            self.tab_or_its_label(tab)
        } else {
            self.before_tab_menu(open)
        };
        // A group that was just made opens its menu, with the keyboard in the name (rule
        // GR3). From it the keyboard goes back to where it would have gone now.
        if let Some(group) = done.made {
            self.focus = target;
            let opened = self.open_group_menu(group, true);
            return moved.chain(opened);
        }
        let focused = self.set_focus(target);
        // The row is laid out anew: the tab, or the label it is folded behind, is brought into
        // sight.
        let seen = match self.tab_or_its_label(tab) {
            Focus::Group(id) => self.reveal_in_row(Hit::Label(id)),
            Focus::Tab(at) => self.reveal_in_row(Hit::Tab(at)),
            _ => Task::none(),
        };
        Task::batch([moved, focused, seen])
    }

    /// The tab with this number, or the label of the folded group that has it out of sight.
    fn tab_or_its_label(&self, tab: TabId) -> Focus {
        let Some(place) = self.tabs.place_of(tab) else {
            return Focus::Tab(self.tabs.active_index());
        };
        self.tabs
            .get(place)
            .and_then(|tab| tab.group)
            .filter(|id| self.tabs.group(*id).is_some_and(|group| group.folded))
            .map_or(Focus::Tab(place), Focus::Group)
    }

    /// The keys that open the menu of a tab, and those that the open menu takes for itself.
    pub(super) fn tab_menu_key(&mut self, shortcut: Shortcut) -> Option<Task<Message>> {
        if let Some(menu) = self.group_menu_data() {
            return self.group_menu_key(&menu, shortcut);
        }
        let Some(menu) = self.tab_menu_data() else {
            return match self.access_state().focus {
                Focus::Tab(index) if crate::tab_menu::opens(shortcut) => {
                    Some(self.open_tab_menu(index, true))
                },
                Focus::Group(group) if crate::tab_menu::opens(shortcut) => {
                    Some(self.open_group_menu(group, true))
                },
                _ => None,
            };
        };
        let Focus::TabMenu(here) = self.access_state().focus else {
            return None;
        };
        if shortcut.ctrl || shortcut.alt {
            return None;
        }
        let to = match (shortcut.shift, shortcut.key) {
            (false, Key::Down) => Step::Down,
            (false, Key::Up) => Step::Up,
            (false, Key::Home) => Step::First,
            (false, Key::End) => Step::Last,
            (false, Key::Tab) => Step::Tab,
            (true, Key::Tab) => Step::ShiftTab,
            (false, Key::Enter | Key::Space) => {
                return Some(match here {
                    Some(stop) => self.tab_menu_press(stop),
                    None => Task::none(),
                });
            },
            (false, Key::Escape) => return Some(self.close_tab_menu()),
            _ => return None,
        };
        let next = menu.step(here, to);
        let moved = self.set_focus(Focus::TabMenu(next));
        // A menu that is taller than the window scrolls to what has the keyboard.
        Some(match next {
            Some(stop) => {
                let id = tab_menu_view::stop_id(stop);
                moved.chain(widget::operate(reveal::Reveal::new(
                    id.clone(),
                    id,
                    widget::Id::new(tab_menu_view::SCROLL_ID),
                )))
            },
            None => moved,
        })
    }
}

#[cfg(test)]
mod tests;
