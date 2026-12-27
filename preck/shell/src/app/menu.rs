// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with the menu (`docs/design/ux/menu.md`): opening and closing it, the
//! keys inside it, and what choosing an entry does. What is in it is `crate::menu`'s to say.

use super::*;
use crate::menu::{Action, Facts, LineButton, Menu, Move, Stop as MenuStop};
use crate::menu_view;

/// What the window keeps of the menu.
#[derive(Default)]
pub(super) struct MenuState {
    /// The tab that the menu was opened on, while it is open: leaving the tab closes it.
    pub(super) on: Option<TabId>,
    /// What the updater has to say. There is no updater yet: nothing sets it.
    pub(super) update: Option<crate::menu::Update>,
}

impl App {
    pub(super) fn menu_is_open(&self) -> bool {
        self.menu.on == Some(self.tabs.active().id)
    }

    /// The menu, while it is open.
    pub(super) fn open_menu_data(&self) -> Option<Menu> {
        if !self.menu_is_open() {
            return None;
        }
        let keys = |command: Command| {
            // The keys that the person gave the command, or else its own (rule MN3).
            match self.loaded.borrow().profile.keys.get(command.name()) {
                Some(own) => own.first().cloned(),
                None => command.shortcuts().first().map(|key| key.describe()),
            }
        };
        Some(Menu::new(
            &Facts {
                update: self.menu.update.as_ref(),
                find: self.page_can_be_searched(),
                zoom: self.zoom_percent(),
            },
            keys,
        ))
    }

    /// The menu button was pressed: the menu opens, or closes if it was open. Opened from the
    /// keyboard it has the keyboard on its first entry, and with the pointer on none (MN11).
    pub(super) fn toggle_menu(&mut self, from_keyboard: bool) -> Task<Message> {
        if self.menu_is_open() {
            return self.close_menu();
        }
        self.site.close_panel();
        self.downloads_open = false;
        self.close_panel_of_field();
        self.tab_menu = None;
        self.menu.on = Some(self.tabs.active().id);
        let here = self
            .open_menu_data()
            .and_then(|menu| menu.opened(from_keyboard));
        self.set_focus(Focus::Menu(here))
    }

    /// Closes the menu, with the keyboard back on its button.
    pub(super) fn close_menu(&mut self) -> Task<Message> {
        self.menu.on = None;
        self.set_focus(Focus::MenuButton)
    }

    /// Closes the menu because the person went somewhere else, which says itself where the
    /// keyboard goes; until it does, the keyboard counts as on the menu button.
    pub(super) fn leave_menu(&mut self) {
        if self.menu.on.take().is_some() && matches!(self.focus, Focus::Menu(_)) {
            self.focus = Focus::MenuButton;
        }
    }

    /// Before a command runs, whatever sent it: a command of another part of the window closes
    /// the menu ([`crate::menu::stays_open`]).
    pub(super) fn menu_gives_way(&mut self, command: Command) {
        if !crate::menu::stays_open(command) {
            self.leave_menu();
            self.leave_tab_menu();
        }
    }

    /// A control of the menu was pressed: with the pointer, a key or an assistive tool.
    pub(super) fn menu_press(&mut self, stop: MenuStop) -> Task<Message> {
        let Some(menu) = self.open_menu_data() else {
            return Task::none();
        };
        if !menu.stops().contains(&stop) {
            return Task::none();
        }
        if stop.is_zoom() {
            let Some(command) = stop.command() else {
                return Task::none();
            };
            let moved = self.set_focus(Focus::Menu(Some(stop)));
            return Task::batch([moved, self.run(command)]);
        }
        let closed = self.close_menu();
        let done = match stop {
            MenuStop::Update => {
                if let Some((_, Some(LineButton::RestartNow))) = menu.line {
                    // The dot goes when the person has pressed it (rule MN9). There is no
                    // updater to restart for: the line goes with it.
                    self.menu.update = None;
                }
                Task::none()
            },
            MenuStop::Entry(entry) => match entry.action() {
                Some(Action::Command(command)) => self.run(command),
                Some(Action::About) => self.open_settings(OpenAt::About),
                Some(Action::Zoom) | None => Task::none(),
            },
            MenuStop::ZoomOut | MenuStop::ZoomReset | MenuStop::ZoomIn => Task::none(),
        };
        closed.chain(done)
    }

    /// The keys that the open menu takes for itself (rules MN10 and MN11).
    pub(super) fn menu_key(&mut self, shortcut: Shortcut) -> Option<Task<Message>> {
        let menu = self.open_menu_data()?;
        let here = match self.access_state().focus {
            Focus::Menu(here) => here,
            _ => return None,
        };
        if shortcut.ctrl || shortcut.alt {
            return None;
        }
        let to = match (shortcut.shift, shortcut.key) {
            (false, Key::Down) => Move::Down,
            (false, Key::Up) => Move::Up,
            (false, Key::Home) => Move::First,
            (false, Key::End) => Move::Last,
            (false, Key::Left) => Move::Left,
            (false, Key::Right) => Move::Right,
            (false, Key::Tab) => Move::Tab,
            (true, Key::Tab) => Move::ShiftTab,
            (false, Key::Enter | Key::Space) => {
                return Some(match here {
                    Some(stop) => self.menu_press(stop),
                    None => Task::none(),
                });
            },
            (false, Key::Escape) => return Some(self.close_menu()),
            _ => return None,
        };
        let next = menu.step(here, to);
        let moved = self.set_focus(Focus::Menu(next));
        // A menu that is taller than the window scrolls to what has the keyboard.
        Some(match next {
            Some(stop) => {
                let id = menu_view::stop_id(stop);
                moved.chain(widget::operate(reveal::Reveal::new(
                    id.clone(),
                    id,
                    widget::Id::new(menu_view::SCROLL_ID),
                )))
            },
            None => moved,
        })
    }
}
