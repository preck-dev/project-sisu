// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The menu of a tab as data (rule GR3 of `docs/design/ux/tab-groups.md`): its entries, where
//! the keys take the keyboard in it, and what an entry does to the list of tabs.
//!
//! The window draws what [`TabMenu::new`] makes and the accessibility tree is made from the
//! same. Nothing here knows about Iced or the engine.

use crate::commands::{Key, Shortcut};
use crate::menu::Move as Step;
use crate::strings;
use crate::tab::group::{GroupId, Move};
use crate::tab::{TabId, Tabs};

/// An entry of the menu.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Stop {
    NewGroup,
    AddTo(GroupId),
    Remove,
    /// "Pin to the new tab page" (issue #2662).
    Pin,
    /// "Move to a new window" (rule WN5 of `docs/design/ux/windows.md`).
    MoveToNew,
    /// "Move to window: ...", the window with this number.
    MoveTo(u64),
    Close,
}

/// An entry, as it is drawn and said.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Item {
    pub stop: Stop,
    pub label: String,
}

/// The open menu of a tab.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabMenu {
    /// The tab that the menu is about.
    pub tab: TabId,
    /// The entries, with a line between the lists.
    pub sections: Vec<Vec<Item>>,
}

/// Whether these keys open the menu of the tab that has the keyboard: Shift+F10 and the Menu key.
pub fn opens(shortcut: Shortcut) -> bool {
    !shortcut.ctrl &&
        !shortcut.alt &&
        matches!(
            (shortcut.shift, shortcut.key),
            (true, Key::F10) | (false, Key::Menu)
        )
}

impl TabMenu {
    /// The menu of a tab; `None` when there is no such tab.
    pub fn new(tabs: &Tabs, tab: TabId) -> Option<TabMenu> {
        let own = tabs.get(tabs.place_of(tab)?)?.group;
        let item = |stop, label: &str| Item {
            stop,
            label: label.to_owned(),
        };
        let mut about_groups = vec![item(Stop::NewGroup, strings::TAB_MENU_NEW_GROUP)];
        // The other groups, in the order of the row.
        let mut seen: Vec<GroupId> = Vec::new();
        for id in tabs.iter().filter_map(|tab| tab.group) {
            if Some(id) == own || seen.contains(&id) {
                continue;
            }
            seen.push(id);
            if let Some(group) = tabs.group(id) {
                about_groups.push(item(
                    Stop::AddTo(id),
                    &strings::tab_menu_add_to(group.label()),
                ));
            }
        }
        if own.is_some() {
            about_groups.push(item(Stop::Remove, strings::TAB_MENU_REMOVE));
        }
        let mut sections = vec![about_groups];
        // A window's only tab has a window of its own already (rule WN5).
        if tabs.len() > 1 {
            sections.push(vec![item(Stop::MoveToNew, strings::TAB_MENU_MOVE_TO_NEW)]);
        }
        sections.push(vec![item(Stop::Close, strings::TAB_MENU_CLOSE)]);
        Some(TabMenu { tab, sections })
    }

    /// The menu with an entry for each other window that the tab may move to, each given with
    /// its number and the name of its shown tab.
    pub fn with_windows(mut self, windows: &[(u64, String)]) -> TabMenu {
        if windows.is_empty() {
            return self;
        }
        // The lists are the groups, then moving if it has an entry, then closing.
        if self.sections.len() < 3 {
            self.sections.insert(1, Vec::new());
        }
        self.sections[1].extend(windows.iter().map(|(number, name)| Item {
            stop: Stop::MoveTo(*number),
            label: strings::tab_menu_move_to(name),
        }));
        self
    }

    /// The menu with the entry that pins the tab's page, above "Close tab".
    pub fn with_pin(mut self) -> TabMenu {
        if let Some(last) = self.sections.last_mut() {
            last.insert(
                0,
                Item {
                    stop: Stop::Pin,
                    label: strings::TAB_MENU_PIN.to_owned(),
                },
            );
        }
        self
    }

    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.sections.iter().flatten()
    }

    /// The entries in the order drawn.
    pub fn stops(&self) -> Vec<Stop> {
        self.items().map(|item| item.stop).collect()
    }

    pub fn first(&self) -> Option<Stop> {
        self.items().next().map(|item| item.stop)
    }

    /// Where a key takes the keyboard from `here`, which is `None` when it is on no entry (the
    /// menu was opened with the pointer). Down, Up and Tab come round.
    pub fn step(&self, here: Option<Stop>, to: Step) -> Option<Stop> {
        step_in(&self.stops(), here, to)
    }
}

/// Where a key takes the keyboard from `here` among the controls of a menu of the row of tabs.
pub(crate) fn step_in<T: Copy + PartialEq>(stops: &[T], here: Option<T>, to: Step) -> Option<T> {
    let count = stops.len();
    let at = stops.iter().position(|stop| Some(*stop) == here);
    let next = match to {
        Step::First => 0,
        Step::Last => count.checked_sub(1)?,
        Step::Down | Step::Tab => at.map_or(0, |at| (at + 1) % count.max(1)),
        Step::Up | Step::ShiftTab => {
            at.map_or(count.checked_sub(1)?, |at| (at + count - 1) % count)
        },
        Step::Left | Step::Right => return here,
    };
    stops.get(next).copied()
}

/// What choosing an entry has done to the list.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Done {
    /// The tab that moved, which the engine's pages have to follow.
    pub moved: Option<Move>,
    /// What the status says (rule GR13).
    pub said: Option<String>,
    /// The group that was just made, whose menu opens (rule GR3).
    pub made: Option<GroupId>,
}

/// Does to the list what an entry says. "Close tab" is not the list's alone to do (the last tab
/// closes the window), so it does nothing here.
pub fn choose(tabs: &mut Tabs, tab: TabId, stop: Stop) -> Done {
    let Some(index) = tabs.place_of(tab) else {
        return Done::default();
    };
    match stop {
        Stop::NewGroup => {
            let Some((id, moved)) = tabs.new_group(index) else {
                return Done::default();
            };
            Done {
                moved,
                said: tabs
                    .group(id)
                    .map(|group| strings::group_made(group.label())),
                made: Some(id),
            }
        },
        Stop::AddTo(id) => Done {
            moved: tabs.add_to_group(index, id),
            ..Done::default()
        },
        Stop::Remove => Done {
            moved: tabs.remove_from_group(index),
            ..Done::default()
        },
        // Another window and the new tab page are not the list's to reach (`app/windows.rs`,
        // `app/sites.rs`).
        Stop::Pin | Stop::MoveToNew | Stop::MoveTo(_) | Stop::Close => Done::default(),
    }
}

#[cfg(test)]
mod tests;
