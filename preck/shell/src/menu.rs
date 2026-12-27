// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The one menu as data (rules MN1 to MN13 of `docs/design/ux/menu.md`): its entries and groups,
//! the line about an update and the dot, and where the keys take the keyboard in it.
//!
//! The window draws what [`Menu::new`] makes and the accessibility tree is made from the same,
//! so that what is drawn and what is said cannot differ. Nothing here knows about Iced.

use crate::commands::Command;
use crate::strings::menu as words;

/// How many days a package waits before the button carries a dot (rule MN9). The number is the
/// updater's to fix; four is the figure of `docs/design/updater.md`, section 15.
pub const DOT_AFTER_DAYS: u32 = 4;

/// An entry of the menu, in the order of rule MN2.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Entry {
    NewTab,
    NewWindow,
    NewPrivateWindow,
    Bookmarks,
    History,
    Downloads,
    Zoom,
    Find,
    Print,
    Settings,
    About,
}

/// What choosing an entry does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    /// The command that the entry is the button of (rule MN3).
    Command(Command),
    /// Settings at its last category, which has no command of its own.
    About,
    /// The row of three buttons (rule MN6).
    Zoom,
}

impl Entry {
    pub const ALL: [Entry; 11] = [
        Entry::NewTab,
        Entry::NewWindow,
        Entry::NewPrivateWindow,
        Entry::Bookmarks,
        Entry::History,
        Entry::Downloads,
        Entry::Zoom,
        Entry::Find,
        Entry::Print,
        Entry::Settings,
        Entry::About,
    ];

    /// The group, from 1 to 4 (rule MN2).
    pub fn group(self) -> u8 {
        match self {
            Entry::NewTab | Entry::NewWindow | Entry::NewPrivateWindow => 1,
            Entry::Bookmarks | Entry::History | Entry::Downloads => 2,
            Entry::Zoom | Entry::Find | Entry::Print => 3,
            Entry::Settings | Entry::About => 4,
        }
    }

    /// What the entry does; `None` while its command is not built, which leaves it out of the
    /// menu (rule MN4).
    pub fn action(self) -> Option<Action> {
        Some(match self {
            Entry::NewTab => Action::Command(Command::NewTab),
            Entry::NewWindow => Action::Command(Command::NewWindow),
            Entry::NewPrivateWindow => Action::Command(Command::NewPrivateWindow),
            Entry::Bookmarks => Action::Command(Command::ShowBookmarks),
            Entry::History => Action::Command(Command::ShowHistory),
            Entry::Downloads => Action::Command(Command::OpenDownloads),
            Entry::Zoom => Action::Zoom,
            Entry::Find => Action::Command(Command::Find),
            Entry::Settings => Action::Command(Command::OpenSettings),
            Entry::About => Action::About,
            Entry::Print => return None,
        })
    }

    /// The words of the entry: those of its command, where it has one.
    pub fn label(self) -> &'static str {
        match (self.action(), self) {
            (Some(Action::Command(command)), _) => command.label(),
            (_, Entry::Print) => words::PRINT,
            (_, Entry::Zoom) => words::ZOOM,
            _ => words::ABOUT,
        }
    }
}

/// A control of the menu that can take the keyboard.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Stop {
    /// The button of the line about an update.
    Update,
    Entry(Entry),
    ZoomOut,
    /// The number: pressing it sets the zoom back to the default.
    ZoomReset,
    ZoomIn,
}

impl Stop {
    pub fn is_zoom(self) -> bool {
        matches!(self, Stop::ZoomOut | Stop::ZoomReset | Stop::ZoomIn)
    }

    /// The command that the stop is the button of, if it is one's.
    pub fn command(self) -> Option<Command> {
        match self {
            Stop::ZoomOut => Some(Command::ZoomOut),
            Stop::ZoomReset => Some(Command::ZoomReset),
            Stop::ZoomIn => Some(Command::ZoomIn),
            Stop::Entry(entry) => match entry.action() {
                Some(Action::Command(command)) => Some(command),
                _ => None,
            },
            Stop::Update => None,
        }
    }
}

/// How the keyboard is moved in the menu (rule MN10).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Move {
    Down,
    Up,
    First,
    Last,
    Tab,
    ShiftTab,
    Left,
    Right,
}

/// Which line about an update there is (`docs/design/updater.md`, section 13).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateKind {
    Waiting,
    Urgent,
    Metered,
    MeteredUrgent,
    NotDownloaded,
    NotDownloadedUrgent,
    Failed,
    HeldBack,
    WentBack,
    TwoAnswers,
    CannotInstall,
}

/// The button beside the line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineButton {
    RestartNow,
    DownloadNow,
}

impl LineButton {
    pub fn label(self) -> &'static str {
        match self {
            LineButton::RestartNow => words::RESTART_NOW,
            LineButton::DownloadNow => words::DOWNLOAD_NOW,
        }
    }
}

/// What the updater has to say. There is no updater yet, so nothing but a test makes one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Update {
    pub kind: UpdateKind,
    /// The one line that is shown, in the updater's words.
    pub line: String,
    /// For how many days a package has waited.
    pub days_waiting: u32,
}

impl Update {
    pub fn button(&self) -> Option<LineButton> {
        use UpdateKind::*;
        match self.kind {
            Waiting | Urgent => Some(LineButton::RestartNow),
            Metered | MeteredUrgent | NotDownloaded | NotDownloadedUrgent | HeldBack | WentBack => {
                Some(LineButton::DownloadNow)
            },
            Failed | TwoAnswers | CannotInstall => None,
        }
    }

    /// Whether the menu button carries the dot (rule MN9): a package that has waited a few
    /// days, or at once a flaw that is being attacked. A line that says that something went
    /// wrong has none.
    pub fn dot(&self) -> bool {
        use UpdateKind::*;
        match self.kind {
            Waiting | Metered => self.days_waiting >= DOT_AFTER_DAYS,
            Urgent | MeteredUrgent | NotDownloadedUrgent => true,
            NotDownloaded | Failed | HeldBack | WentBack | TwoAnswers | CannotInstall => false,
        }
    }
}

/// What the menu needs to know.
#[derive(Clone, Copy, Debug)]
pub struct Facts<'a> {
    pub update: Option<&'a Update>,
    /// Whether the page that is shown can be searched (rule MN5).
    pub find: bool,
    /// The zoom of the page that is shown, in percent; `None` for a page that cannot be zoomed.
    pub zoom: Option<u32>,
}

/// One entry, as it is drawn and said.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Item {
    pub entry: Entry,
    /// The key at the right end (rule MN3).
    pub keys: Option<String>,
    pub enabled: bool,
}

/// The open menu.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Menu {
    /// The line about an update and its button, above the first group (rule MN8).
    pub line: Option<(String, Option<LineButton>)>,
    /// The entries that are built, a list for each group that has one (rule MN4).
    pub groups: Vec<Vec<Item>>,
    /// The number of the zoom row.
    pub zoom: u32,
    pub zoomable: bool,
}

impl Menu {
    /// The menu. `keys` gives the first key of a command as a tooltip writes it.
    pub fn new(facts: &Facts<'_>, keys: impl Fn(Command) -> Option<String>) -> Menu {
        let mut groups: Vec<Vec<Item>> = Vec::new();
        let mut last = 0;
        for entry in Entry::ALL {
            let Some(action) = entry.action() else {
                continue;
            };
            if entry.group() != last {
                last = entry.group();
                groups.push(Vec::new());
            }
            let item = Item {
                entry,
                keys: match action {
                    Action::Command(command) => keys(command),
                    Action::About | Action::Zoom => None,
                },
                enabled: match entry {
                    Entry::Find => facts.find,
                    Entry::Zoom => facts.zoom.is_some(),
                    _ => true,
                },
            };
            if let Some(group) = groups.last_mut() {
                group.push(item);
            }
        }
        Menu {
            line: facts
                .update
                .map(|update| (update.line.clone(), update.button())),
            groups,
            zoom: facts.zoom.unwrap_or(100),
            zoomable: facts.zoom.is_some(),
        }
    }

    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.groups.iter().flatten()
    }

    /// Every control that can be used, in the order drawn: the order of Tab (rule MN10).
    pub fn stops(&self) -> Vec<Stop> {
        let mut stops = Vec::new();
        if matches!(self.line, Some((_, Some(_)))) {
            stops.push(Stop::Update);
        }
        for item in self.items().filter(|item| item.enabled) {
            match item.entry {
                Entry::Zoom => stops.extend([Stop::ZoomOut, Stop::ZoomReset, Stop::ZoomIn]),
                entry => stops.push(Stop::Entry(entry)),
            }
        }
        stops
    }

    /// The entries that Down and Up go through: the zoom row is one of them, taken at its first
    /// button, and the button of the line about an update is none.
    fn entries(&self) -> Vec<Stop> {
        self.stops()
            .into_iter()
            .filter(|stop| !matches!(stop, Stop::Update | Stop::ZoomReset | Stop::ZoomIn))
            .collect()
    }

    /// The first entry that can be used, where the keyboard lands (rule MN11).
    pub fn first(&self) -> Option<Stop> {
        self.entries().first().copied()
    }

    /// Where the keyboard is when the menu has just opened (rule MN11): on the first entry
    /// that can be used if it was opened from the keyboard, and on none if with the pointer.
    pub fn opened(&self, from_keyboard: bool) -> Option<Stop> {
        self.first().filter(|_| from_keyboard)
    }

    /// Where a key takes the keyboard from `here`, which is `None` when it is on no control of
    /// the menu (it was opened with the pointer).
    pub fn step(&self, here: Option<Stop>, to: Move) -> Option<Stop> {
        let round = |order: &[Stop], at: Option<usize>, forward: bool| {
            let count = order.len();
            if count == 0 {
                return None;
            }
            let next = match at {
                Some(at) if forward => (at + 1) % count,
                Some(at) => (at + count - 1) % count,
                None if forward => 0,
                None => count - 1,
            };
            Some(order[next])
        };
        match to {
            Move::First => self.entries().first().copied(),
            Move::Last => self.entries().last().copied(),
            Move::Tab | Move::ShiftTab => {
                let stops = self.stops();
                let at = stops.iter().position(|stop| Some(*stop) == here);
                round(&stops, at, to == Move::Tab)
            },
            Move::Down | Move::Up => {
                let entries = self.entries();
                // Any of the three of the zoom row is the row.
                let row = here.map(|stop| if stop.is_zoom() { Stop::ZoomOut } else { stop });
                let at = entries.iter().position(|stop| Some(*stop) == row);
                round(&entries, at, to == Move::Down)
            },
            Move::Left | Move::Right => match here {
                Some(stop) if stop.is_zoom() => {
                    let three = [Stop::ZoomOut, Stop::ZoomReset, Stop::ZoomIn];
                    let at = three.iter().position(|other| *other == stop);
                    round(&three, at, to == Move::Right)
                },
                _ => here,
            },
        }
    }

    /// The words of the zoom's number.
    pub fn zoom_words(&self) -> String {
        format!("{}%", self.zoom)
    }
}

/// Whether a command leaves the menu open (rules MN6 and MN11): the three of the zoom row, and
/// the ones that move the keyboard or press what has it, which in the menu are the menu's own.
/// Every other command closes it.
pub fn stays_open(command: Command) -> bool {
    matches!(
        command,
        Command::ZoomIn |
            Command::ZoomOut |
            Command::ZoomReset |
            Command::NextControl |
            Command::PreviousControl |
            Command::PressFocused
    )
}

/// How wide the menu is in a window `window` wide with `margin` to leave at each side (rule
/// MN12): as wide as the design draws it, and never wider than the window.
pub fn width(wanted: f32, window: f32, margin: f32) -> f32 {
    wanted.min(window - 2.0 * margin).max(0.0)
}

#[cfg(test)]
mod tests;
