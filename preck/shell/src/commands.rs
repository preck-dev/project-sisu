// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The commands of the window, in one list, each with its label and its keys.
//!
//! A button, a key and the self-check all send the same [`Command`], so there is one place that
//! says what "go back" does and which keys do it. The keys are the ones Firefox and Chrome
//! publish for the same actions. This file has no window in it, so its tests need neither Iced
//! nor the engine.

use crate::strings;

/// Something a person can ask the window to do.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Command {
    Back,
    Forward,
    Reload,
    /// Load what is in the address field.
    GoToAddress,
    /// Put the cursor in the address field, with all of it selected.
    FocusAddress,
    /// Put back the address of the page, if the field has been edited.
    ///
    /// Browsers also stop loading on this key. Servo's embedding API has no call to stop a load,
    /// so that half is not there (`docs/shell.md`).
    Cancel,
    /// Move the keyboard to the next control of the window (Tab), after the last one to the
    /// first.
    NextControl,
    /// Move the keyboard to the previous control (Shift+Tab).
    PreviousControl,
    /// Move the keyboard between the interface and the page (F6).
    SwitchPane,
    /// Press the button that has the keyboard (Space; Enter does the same, and is also
    /// [`Command::GoToAddress`] in the address field).
    PressFocused,
    /// Open the site button's panel, or close it if it is open (rule SB11 and section 9.1 of
    /// `docs/design/ux/site-button.md`). The button sends it. It has no key of its own: none is
    /// proposed there, and Enter or Space on the button does the same.
    ShowSiteInformation,
    /// Turn blocking off for this site, or on again (rules SW1 and SW3): what the switch of the
    /// panel does. It has no key of its own either.
    ToggleBlocking,
    /// Open the page of settings in this tab (`docs/design/ux/settings.md`, rule EL1). It has no
    /// key of its own until the person gives it one on the page (rule EK2).
    OpenSettings,
    /// Keep the page on screen as a bookmark, or open its bookmark to edit if it is kept
    /// (`docs/design/ux/bookmarks.md`, rules BK1 to BK3). The star in the address field sends it.
    BookmarkPage,
    /// Open the bookmarks page (`about:bookmarks`) in this tab (rule BK5).
    ShowBookmarks,
    /// Open the history page (`about:history`) in this tab (`docs/design/ux/history.md`, rule
    /// HI4).
    ShowHistory,
    /// Open the history page with the form that clears browsing data open (`docs/design/ux/history.md`,
    /// rule CL1).
    ClearBrowsingData,
    /// Open a new tab, after the last, and show it (`docs/design/ux/tabs.md`, rule TB4).
    NewTab,
    /// Close the tab that is shown (rule TB5).
    CloseTab,
    /// Show the next tab, and from the last the first (rule TB6).
    NextTab,
    /// Show the previous tab, and from the first the last (rule TB6).
    PreviousTab,
    /// Open the tab that was closed last, in its place (rule TB8).
    ReopenTab,
    /// Move the tab that is shown one place to the left, or one to the right (rule TB7): the
    /// keys that do what dragging does.
    MoveTabLeft,
    MoveTabRight,
    /// Show the tab with this number, from 1 to 8 (rule TB6).
    GoToTab(u8),
    /// Show the last tab, whatever its number (rule TB6).
    GoToLastTab,
    /// Open the find bar for the page that is shown (`docs/design/ux/find-and-zoom.md`, rule
    /// FP1).
    Find,
    /// Go to the next match of the find bar, or to the previous one (rule FP5). Either opens the
    /// bar if it is closed.
    FindNext,
    FindPrevious,
    /// Close the find bar (rule FP6). Escape in its field does the same and is the field's own.
    FindClose,
    /// Zoom the page in or out by one step, or back to the default (rules PZ1 and PZ4).
    ZoomIn,
    ZoomOut,
    ZoomReset,
    /// Open the page of all downloads in this tab (`docs/design/ux/downloads.md`, rule DL7). The
    /// downloads button and the panel's "Show all downloads" send it too.
    OpenDownloads,
    /// Open another window over the same profile (`docs/design/ux/windows.md`, rule WN1).
    NewWindow,
    /// Close this window, with its tabs (rule WN7).
    CloseWindow,
    /// Open a private window (rule WN9).
    NewPrivateWindow,
}

/// A key that is not a letter or a digit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    /// A letter, in lower case.
    Char(char),
    Left,
    Right,
    /// The arrow keys that move up and down. They are no command of the window: the page of its own
    /// that has a group of choices (the report page) reads them, as any group does.
    Up,
    Down,
    /// Home and End, which the menu reads.
    Home,
    End,
    Enter,
    Escape,
    Tab,
    Space,
    F3,
    F4,
    F5,
    F6,
    /// Shift+F10 and the Menu key open the menu of a tab; they are no command.
    F10,
    Menu,
    PageUp,
    PageDown,
    Delete,
}

/// A key with the modifiers that must be held down with it, and only those: Ctrl+L is not
/// Ctrl+Shift+L.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: Key,
}

const fn plain(key: Key) -> Shortcut {
    Shortcut {
        ctrl: false,
        alt: false,
        shift: false,
        key,
    }
}

const fn ctrl(key: Key) -> Shortcut {
    Shortcut {
        ctrl: true,
        alt: false,
        shift: false,
        key,
    }
}

const fn alt(key: Key) -> Shortcut {
    Shortcut {
        ctrl: false,
        alt: true,
        shift: false,
        key,
    }
}

const fn ctrl_shift(key: Key) -> Shortcut {
    Shortcut {
        ctrl: true,
        alt: false,
        shift: true,
        key,
    }
}

const fn shift(key: Key) -> Shortcut {
    Shortcut {
        ctrl: false,
        alt: false,
        shift: true,
        key,
    }
}

const BACK_KEYS: [Shortcut; 1] = [alt(Key::Left)];
const FORWARD_KEYS: [Shortcut; 1] = [alt(Key::Right)];
const RELOAD_KEYS: [Shortcut; 2] = [plain(Key::F5), ctrl(Key::Char('r'))];
const GO_KEYS: [Shortcut; 1] = [plain(Key::Enter)];
const FOCUS_KEYS: [Shortcut; 2] = [ctrl(Key::Char('l')), alt(Key::Char('d'))];
const CANCEL_KEYS: [Shortcut; 1] = [plain(Key::Escape)];
const NEXT_KEYS: [Shortcut; 1] = [plain(Key::Tab)];
const PREVIOUS_KEYS: [Shortcut; 1] = [shift(Key::Tab)];
const SWITCH_KEYS: [Shortcut; 1] = [plain(Key::F6)];
const PRESS_KEYS: [Shortcut; 1] = [plain(Key::Space)];
/// Settings has Ctrl+comma, the key that the specification of the settings page gives it in its
/// examples (`docs/design/ux/settings.md`, section 5.5); neither Firefox nor Chrome lists one on
/// Windows or on Linux, so no other command is made to give one up (note 9 of the table).
const SETTINGS_KEYS: [Shortcut; 1] = [ctrl(Key::Char(','))];
/// The commands of the site button have no key of their own (section 9.1 of its specification).
const NO_KEYS: [Shortcut; 0] = [];
/// Ctrl+D, which Firefox and Chrome both have for "Bookmark this page"
/// (`docs/design/ux/commands.md`, section 5).
const BOOKMARK_KEYS: [Shortcut; 1] = [ctrl(Key::Char('d'))];
/// Ctrl+Shift+O, which opens the place where bookmarks are managed in both.
const SHOW_BOOKMARKS_KEYS: [Shortcut; 1] = [ctrl_shift(Key::Char('o'))];
/// Ctrl+H, which opens the history in both Firefox and Chrome (`docs/design/ux/commands.md`,
/// note 19).
const SHOW_HISTORY_KEYS: [Shortcut; 1] = [ctrl(Key::Char('h'))];
/// Ctrl+Shift+Delete, which clears browsing data in both Firefox and Chrome
/// (`docs/design/ux/commands.md`, note 20).
const CLEAR_KEYS: [Shortcut; 1] = [ctrl_shift(Key::Delete)];
// The keys of the tabs are the ones that Firefox and Chrome both list for Windows (and Chrome
// for Linux): `docs/design/ux/commands.md`, section 2, and the notes there.
const NEW_TAB_KEYS: [Shortcut; 1] = [ctrl(Key::Char('t'))];
const CLOSE_TAB_KEYS: [Shortcut; 2] = [ctrl(Key::Char('w')), ctrl(Key::F4)];
const NEXT_TAB_KEYS: [Shortcut; 2] = [ctrl(Key::Tab), ctrl(Key::PageDown)];
const PREVIOUS_TAB_KEYS: [Shortcut; 2] = [ctrl_shift(Key::Tab), ctrl(Key::PageUp)];
const REOPEN_TAB_KEYS: [Shortcut; 1] = [ctrl_shift(Key::Char('t'))];
const MOVE_LEFT_KEYS: [Shortcut; 1] = [ctrl_shift(Key::PageUp)];
const MOVE_RIGHT_KEYS: [Shortcut; 1] = [ctrl_shift(Key::PageDown)];
static GO_TO_TAB_KEYS: [[Shortcut; 1]; 8] = [
    [ctrl(Key::Char('1'))],
    [ctrl(Key::Char('2'))],
    [ctrl(Key::Char('3'))],
    [ctrl(Key::Char('4'))],
    [ctrl(Key::Char('5'))],
    [ctrl(Key::Char('6'))],
    [ctrl(Key::Char('7'))],
    [ctrl(Key::Char('8'))],
];
const LAST_TAB_KEYS: [Shortcut; 1] = [ctrl(Key::Char('9'))];
// The keys of find in the page: the ones that Firefox, Chrome and Edge list
// (`docs/design/ux/find-and-zoom.md`, section 6). F3 does not open the bar, as it does in Chrome:
// it is Firefox's "next match".
const FIND_KEYS: [Shortcut; 1] = [ctrl(Key::Char('f'))];
const FIND_NEXT_KEYS: [Shortcut; 2] = [plain(Key::F3), ctrl(Key::Char('g'))];
const FIND_PREVIOUS_KEYS: [Shortcut; 2] = [shift(Key::F3), ctrl_shift(Key::Char('g'))];
// Zoom: Ctrl+Plus, and Ctrl+= for a keyboard where a plus needs Shift (the Shift that types a
// plus is not counted: `keys::shortcut`), Ctrl+Minus and Ctrl+0.
const ZOOM_IN_KEYS: [Shortcut; 2] = [ctrl(Key::Char('+')), ctrl(Key::Char('='))];
const ZOOM_OUT_KEYS: [Shortcut; 1] = [ctrl(Key::Char('-'))];
const ZOOM_RESET_KEYS: [Shortcut; 1] = [ctrl(Key::Char('0'))];
/// Downloads has Ctrl+J, the key that both Firefox (on Windows) and Chrome list for it
/// (`docs/design/ux/commands.md`, note 16).
const DOWNLOADS_KEYS: [Shortcut; 1] = [ctrl(Key::Char('j'))];
// The keys of windows (`docs/design/ux/windows.md`, rule WN9).
const NEW_WINDOW_KEYS: [Shortcut; 1] = [ctrl(Key::Char('n'))];
const CLOSE_WINDOW_KEYS: [Shortcut; 1] = [ctrl_shift(Key::Char('w'))];
/// Chrome's key and Firefox's: a person who presses the key of their old browser must not end up
/// typing into an ordinary window.
const NEW_PRIVATE_WINDOW_KEYS: [Shortcut; 2] =
    [ctrl_shift(Key::Char('n')), ctrl_shift(Key::Char('p'))];

/// How many tabs have a command of their own by number: the first eight (rule TB6). The last tab
/// has one more.
pub const NUMBERED_TABS: u8 = 8;

impl Command {
    /// Every command, in the order the document lists them.
    pub const ALL: [Command; 44] = [
        Command::Back,
        Command::Forward,
        Command::Reload,
        Command::GoToAddress,
        Command::FocusAddress,
        Command::Cancel,
        Command::NextControl,
        Command::PreviousControl,
        Command::SwitchPane,
        Command::PressFocused,
        Command::ShowSiteInformation,
        Command::ToggleBlocking,
        Command::OpenSettings,
        Command::BookmarkPage,
        Command::ShowBookmarks,
        Command::ShowHistory,
        Command::ClearBrowsingData,
        Command::NewTab,
        Command::CloseTab,
        Command::NextTab,
        Command::PreviousTab,
        Command::ReopenTab,
        Command::MoveTabLeft,
        Command::MoveTabRight,
        Command::GoToTab(1),
        Command::GoToTab(2),
        Command::GoToTab(3),
        Command::GoToTab(4),
        Command::GoToTab(5),
        Command::GoToTab(6),
        Command::GoToTab(7),
        Command::GoToTab(8),
        Command::GoToLastTab,
        Command::Find,
        Command::FindNext,
        Command::FindPrevious,
        Command::FindClose,
        Command::ZoomIn,
        Command::ZoomOut,
        Command::ZoomReset,
        Command::OpenDownloads,
        Command::NewWindow,
        Command::CloseWindow,
        Command::NewPrivateWindow,
    ];

    /// The name the code uses, which is also the name of the control that sends it.
    pub fn name(self) -> &'static str {
        match self {
            Command::Back => "navigation.back",
            Command::Forward => "navigation.forward",
            Command::Reload => "navigation.reload",
            Command::GoToAddress => "address.go",
            Command::FocusAddress => "address.focus",
            Command::Cancel => "address.cancel",
            Command::NextControl => "focus.next",
            Command::PreviousControl => "focus.previous",
            Command::SwitchPane => "focus.switch",
            Command::PressFocused => "focus.press",
            Command::ShowSiteInformation => "site.information",
            Command::ToggleBlocking => "site.blocking",
            Command::OpenSettings => "settings.open",
            Command::BookmarkPage => "bookmark.add",
            Command::ShowBookmarks => "bookmark.show",
            Command::ShowHistory => "history.show",
            Command::ClearBrowsingData => "history.clear",
            Command::NewTab => "tabs.new",
            Command::CloseTab => "tabs.close",
            Command::NextTab => "tabs.next",
            Command::PreviousTab => "tabs.previous",
            Command::ReopenTab => "tabs.reopen",
            Command::MoveTabLeft => "tabs.move_left",
            Command::MoveTabRight => "tabs.move_right",
            Command::GoToTab(1) => "tabs.go_to_1",
            Command::GoToTab(2) => "tabs.go_to_2",
            Command::GoToTab(3) => "tabs.go_to_3",
            Command::GoToTab(4) => "tabs.go_to_4",
            Command::GoToTab(5) => "tabs.go_to_5",
            Command::GoToTab(6) => "tabs.go_to_6",
            Command::GoToTab(7) => "tabs.go_to_7",
            Command::GoToTab(8) => "tabs.go_to_8",
            // A number that has no command: none is made (`Command::ALL`).
            Command::GoToTab(_) => "tabs.go_to_none",
            Command::GoToLastTab => "tabs.go_to_last",
            Command::Find => "find.open",
            Command::FindNext => "find.next",
            Command::FindPrevious => "find.previous",
            Command::FindClose => "find.close",
            Command::ZoomIn => "zoom.in",
            Command::ZoomOut => "zoom.out",
            Command::ZoomReset => "zoom.reset",
            Command::OpenDownloads => "downloads.open",
            Command::NewWindow => "window.new",
            Command::CloseWindow => "window.close",
            Command::NewPrivateWindow => "window.new_private",
        }
    }

    /// The words a person reads on the button or in the tooltip.
    pub fn label(self) -> &'static str {
        match self {
            Command::Back => strings::BACK,
            Command::Forward => strings::FORWARD,
            Command::Reload => strings::RELOAD,
            Command::GoToAddress => strings::GO,
            Command::FocusAddress => strings::FOCUS_ADDRESS,
            Command::Cancel => strings::CANCEL,
            Command::NextControl => strings::NEXT_CONTROL,
            Command::PreviousControl => strings::PREVIOUS_CONTROL,
            Command::SwitchPane => strings::SWITCH_PANE,
            Command::PressFocused => strings::PRESS_FOCUSED,
            Command::ShowSiteInformation => strings::SHOW_SITE_INFORMATION,
            Command::ToggleBlocking => strings::TOGGLE_BLOCKING,
            Command::OpenSettings => strings::OPEN_SETTINGS,
            Command::BookmarkPage => strings::bookmarks::BOOKMARK_PAGE,
            Command::ShowBookmarks => strings::bookmarks::SHOW_BOOKMARKS,
            Command::ShowHistory => strings::history::SHOW_HISTORY,
            Command::ClearBrowsingData => strings::history::CLEAR_COMMAND,
            Command::NewTab => strings::NEW_TAB_COMMAND,
            Command::CloseTab => strings::CLOSE_TAB_COMMAND,
            Command::NextTab => strings::NEXT_TAB_COMMAND,
            Command::PreviousTab => strings::PREVIOUS_TAB_COMMAND,
            Command::ReopenTab => strings::REOPEN_TAB_COMMAND,
            Command::MoveTabLeft => strings::MOVE_TAB_LEFT_COMMAND,
            Command::MoveTabRight => strings::MOVE_TAB_RIGHT_COMMAND,
            Command::GoToTab(number) => strings::go_to_tab(number),
            Command::GoToLastTab => strings::GO_TO_LAST_TAB_COMMAND,
            Command::Find => strings::find::OPEN_COMMAND,
            Command::FindNext => strings::find::NEXT,
            Command::FindPrevious => strings::find::PREVIOUS,
            Command::FindClose => strings::find::CLOSE,
            Command::ZoomIn => strings::find::ZOOM_IN,
            Command::ZoomOut => strings::find::ZOOM_OUT,
            Command::ZoomReset => strings::find::ZOOM_RESET,
            Command::OpenDownloads => strings::OPEN_DOWNLOADS,
            Command::NewWindow => strings::menu::NEW_WINDOW,
            Command::CloseWindow => strings::CLOSE_WINDOW_COMMAND,
            Command::NewPrivateWindow => strings::menu::NEW_PRIVATE_WINDOW,
        }
    }

    /// The keys that send it.
    pub fn shortcuts(self) -> &'static [Shortcut] {
        match self {
            Command::Back => &BACK_KEYS,
            Command::Forward => &FORWARD_KEYS,
            Command::Reload => &RELOAD_KEYS,
            Command::GoToAddress => &GO_KEYS,
            Command::FocusAddress => &FOCUS_KEYS,
            Command::Cancel => &CANCEL_KEYS,
            Command::NextControl => &NEXT_KEYS,
            Command::PreviousControl => &PREVIOUS_KEYS,
            Command::SwitchPane => &SWITCH_KEYS,
            Command::PressFocused => &PRESS_KEYS,
            Command::ShowSiteInformation | Command::ToggleBlocking => &NO_KEYS,
            Command::OpenSettings => &SETTINGS_KEYS,
            Command::BookmarkPage => &BOOKMARK_KEYS,
            Command::ShowBookmarks => &SHOW_BOOKMARKS_KEYS,
            Command::ShowHistory => &SHOW_HISTORY_KEYS,
            Command::ClearBrowsingData => &CLEAR_KEYS,
            Command::NewTab => &NEW_TAB_KEYS,
            Command::CloseTab => &CLOSE_TAB_KEYS,
            Command::NextTab => &NEXT_TAB_KEYS,
            Command::PreviousTab => &PREVIOUS_TAB_KEYS,
            Command::ReopenTab => &REOPEN_TAB_KEYS,
            Command::MoveTabLeft => &MOVE_LEFT_KEYS,
            Command::MoveTabRight => &MOVE_RIGHT_KEYS,
            Command::GoToTab(number) => {
                match usize::from(number)
                    .checked_sub(1)
                    .and_then(|index| GO_TO_TAB_KEYS.get(index))
                {
                    Some(keys) => keys,
                    None => &NO_KEYS,
                }
            },
            Command::GoToLastTab => &LAST_TAB_KEYS,
            Command::Find => &FIND_KEYS,
            Command::FindNext => &FIND_NEXT_KEYS,
            Command::FindPrevious => &FIND_PREVIOUS_KEYS,
            Command::FindClose => &NO_KEYS,
            Command::ZoomIn => &ZOOM_IN_KEYS,
            Command::ZoomOut => &ZOOM_OUT_KEYS,
            Command::ZoomReset => &ZOOM_RESET_KEYS,
            Command::OpenDownloads => &DOWNLOADS_KEYS,
            Command::NewWindow => &NEW_WINDOW_KEYS,
            Command::CloseWindow => &CLOSE_WINDOW_KEYS,
            Command::NewPrivateWindow => &NEW_PRIVATE_WINDOW_KEYS,
        }
    }

    /// The command a key sends, if any.
    pub fn for_shortcut(shortcut: Shortcut) -> Option<Command> {
        Command::ALL
            .into_iter()
            .find(|command| command.shortcuts().contains(&shortcut))
    }

    /// Whether a key of this command is the window's when the keyboard is on the page of the web
    /// (issue #331), and not the page's. Every key of the table is, except those that do nothing
    /// from the page: Enter and Space belong to the page (Enter sends a form, Space types a space
    /// or scrolls), and so does Escape, unless it has something to do (`escape_has_work`: the
    /// address field was edited, or the window said something about the address, and Escape puts
    /// the address back). A command that is added has to be placed here: there is no `_`.
    pub fn kept_from_page(self, escape_has_work: bool) -> bool {
        match self {
            Command::GoToAddress | Command::PressFocused => false,
            Command::Cancel => escape_has_work,
            Command::Back |
            Command::Forward |
            Command::Reload |
            Command::FocusAddress |
            Command::NextControl |
            Command::PreviousControl |
            Command::SwitchPane |
            Command::ShowSiteInformation |
            Command::ToggleBlocking |
            Command::OpenSettings |
            Command::BookmarkPage |
            Command::ShowBookmarks |
            Command::ShowHistory |
            Command::ClearBrowsingData |
            Command::NewTab |
            Command::CloseTab |
            Command::NextTab |
            Command::PreviousTab |
            Command::ReopenTab |
            Command::MoveTabLeft |
            Command::MoveTabRight |
            Command::GoToTab(_) |
            Command::GoToLastTab |
            Command::Find |
            Command::FindNext |
            Command::FindPrevious |
            Command::FindClose |
            Command::ZoomIn |
            Command::ZoomOut |
            Command::ZoomReset => true,
            Command::OpenDownloads |
            Command::NewWindow |
            Command::CloseWindow |
            Command::NewPrivateWindow => true,
        }
    }

    /// The label and the first key, for a tooltip: `Back (Alt+Left)`.
    pub fn hint(self) -> String {
        match self.shortcuts().first() {
            Some(shortcut) => format!("{} ({})", self.label(), shortcut.describe()),
            None => self.label().to_string(),
        }
    }
}

impl Shortcut {
    /// How a person writes the key: `Ctrl+L`, `Alt+Left`, `F5`.
    pub fn describe(self) -> String {
        let key = match self.key {
            // A plus and a minus are written as words: the table joins the keys with a plus.
            Key::Char('+') => "Plus".to_string(),
            Key::Char('-') => "Minus".to_string(),
            Key::Char(letter) => letter.to_ascii_uppercase().to_string(),
            Key::Left => "Left".to_string(),
            Key::Right => "Right".to_string(),
            Key::Up => "Up".to_string(),
            Key::Down => "Down".to_string(),
            Key::Home => "Home".to_string(),
            Key::End => "End".to_string(),
            Key::Enter => "Enter".to_string(),
            Key::Escape => "Escape".to_string(),
            Key::Tab => "Tab".to_string(),
            Key::Space => "Space".to_string(),
            Key::F3 => "F3".to_string(),
            Key::F4 => "F4".to_string(),
            Key::F5 => "F5".to_string(),
            Key::F6 => "F6".to_string(),
            Key::F10 => "F10".to_string(),
            Key::Menu => "Menu".to_string(),
            Key::PageUp => "Page Up".to_string(),
            Key::PageDown => "Page Down".to_string(),
            Key::Delete => "Delete".to_string(),
        };
        let mut text = String::new();
        if self.ctrl {
            text.push_str("Ctrl+");
        }
        if self.alt {
            text.push_str("Alt+");
        }
        if self.shift {
            text.push_str("Shift+");
        }
        text.push_str(&key);
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page that says what each command is, its keys, and the keys of Firefox and Chrome. It
    /// is part of the test: the page and the table above cannot differ.
    const PAGE: &str = include_str!("../../../docs/design/ux/commands.md");

    /// The first key that two entries have, or one entry has twice: the key and the two names.
    fn first_key_used_twice<T: PartialEq + Copy>(
        entries: &[(String, Vec<T>)],
    ) -> Option<(T, String, String)> {
        let mut seen: Vec<(T, &str)> = Vec::new();
        for (name, keys) in entries {
            for key in keys {
                if let Some((_, other)) = seen.iter().find(|(seen_key, _)| seen_key == key) {
                    return Some((*key, other.to_string(), name.clone()));
                }
                seen.push((*key, name.as_str()));
            }
        }
        None
    }

    /// How a person writes a key: `Ctrl+L`, `Alt+Left`, `F5`. Modifiers may come in any order.
    fn parse_shortcut(text: &str) -> Result<Shortcut, String> {
        let mut parts: Vec<&str> = text.split('+').collect();
        let key = parts.pop().unwrap_or_default();
        let mut shortcut = plain(match key {
            "Left" => Key::Left,
            "Right" => Key::Right,
            "Enter" => Key::Enter,
            "Escape" => Key::Escape,
            "Tab" => Key::Tab,
            "Space" => Key::Space,
            "F3" => Key::F3,
            "F4" => Key::F4,
            "F5" => Key::F5,
            "F6" => Key::F6,
            "Page Up" => Key::PageUp,
            "Page Down" => Key::PageDown,
            "Delete" => Key::Delete,
            "," => Key::Char(','),
            "Plus" => Key::Char('+'),
            "Minus" => Key::Char('-'),
            "=" => Key::Char('='),
            digit if digit.len() == 1 && digit.chars().all(|c| c.is_ascii_digit()) => {
                Key::Char(digit.chars().next().unwrap())
            },
            letter if letter.len() == 1 && letter.chars().all(|c| c.is_ascii_uppercase()) => {
                Key::Char(letter.to_ascii_lowercase().chars().next().unwrap())
            },
            _ => return Err(format!("{text:?} has no key that the window knows")),
        });
        for modifier in parts {
            let held = match modifier {
                "Ctrl" => &mut shortcut.ctrl,
                "Alt" => &mut shortcut.alt,
                "Shift" => &mut shortcut.shift,
                _ => return Err(format!("{text:?}: {modifier:?} is not a modifier")),
            };
            if *held {
                return Err(format!("{text:?} names {modifier} twice"));
            }
            *held = true;
        }
        Ok(shortcut)
    }

    fn parse_shortcuts(cell: &str) -> Result<Vec<Shortcut>, String> {
        // A command with no key says so: the commands of the site button (its section 9.1).
        if cell == "None" {
            return Ok(Vec::new());
        }
        cell.split(", ").map(parse_shortcut).collect()
    }

    /// The rows of the table in section 2 of the page, each as its cells.
    fn page_rows() -> Vec<Vec<&'static str>> {
        let start = PAGE.find("## 2. The table").expect("section 2 of the page");
        let rows: Vec<Vec<&str>> = PAGE[start..]
            .lines()
            .skip(1)
            .skip_while(|line| !line.starts_with('|'))
            .take_while(|line| line.starts_with('|'))
            // The heading of the columns, and the line under it.
            .skip(2)
            .map(|line| {
                line.trim()
                    .trim_matches('|')
                    .split('|')
                    .map(str::trim)
                    .collect()
            })
            .collect();
        for row in &rows {
            assert_eq!(row.len(), 7, "a row of the table has 7 cells: {row:?}");
        }
        rows
    }

    fn code_entries() -> Vec<(String, Vec<Shortcut>)> {
        Command::ALL
            .into_iter()
            .map(|command| (command.name().to_string(), command.shortcuts().to_vec()))
            .collect()
    }

    #[test]
    fn no_two_commands_share_a_key() {
        if let Some((key, first, second)) = first_key_used_twice(&code_entries()) {
            panic!("{key:?} is the key of {first} and of {second}");
        }
    }

    #[test]
    fn a_key_used_twice_is_found() {
        let table = |a: &[Shortcut], b: &[Shortcut]| {
            vec![
                ("one".to_string(), a.to_vec()),
                ("two".to_string(), b.to_vec()),
            ]
        };
        let reload = ctrl(Key::Char('r'));
        assert_eq!(
            first_key_used_twice(&table(&[reload], &[plain(Key::F5)])),
            None
        );
        // The same key in two commands, and twice in one.
        assert_eq!(
            first_key_used_twice(&table(&[plain(Key::F5), reload], &[reload])),
            Some((reload, "one".to_string(), "two".to_string()))
        );
        assert_eq!(
            first_key_used_twice(&table(&[reload, reload], &[])),
            Some((reload, "one".to_string(), "one".to_string()))
        );
    }

    #[test]
    fn every_key_is_written_and_read_the_same_way() {
        for command in Command::ALL {
            for shortcut in command.shortcuts() {
                assert_eq!(parse_shortcut(&shortcut.describe()), Ok(*shortcut));
            }
        }
        assert_eq!(parse_shortcut("Alt+Ctrl+L"), parse_shortcut("Ctrl+Alt+L"));
        for wrong in [
            "",
            "Ctrl+",
            "Ctrl+Ctrl+L",
            "Super+L",
            "ctrl+L",
            "Ctrl+l",
            "Ctrl+F7",
        ] {
            assert!(parse_shortcut(wrong).is_err(), "{wrong:?} was read");
        }
    }

    #[test]
    fn the_page_and_the_code_agree() {
        let rows = page_rows();
        let names: Vec<&str> = rows.iter().map(|row| row[0]).collect();
        let expected: Vec<String> = Command::ALL
            .iter()
            .map(|command| format!("`{}`", command.name()))
            .collect();
        assert_eq!(
            names, expected,
            "the rows of docs/design/ux/commands.md must be the commands of Command::ALL, in order"
        );
        for (command, row) in Command::ALL.into_iter().zip(&rows) {
            let name = command.name();
            assert_eq!(row[1], command.label(), "{name}: the label");
            for (column, system) in [(2, "Windows"), (3, "Linux")] {
                let on_page = parse_shortcuts(row[column])
                    .unwrap_or_else(|message| panic!("{name}, {system}: {message}"));
                assert_eq!(
                    on_page,
                    command.shortcuts(),
                    "{name}: the keys on {system}, page against code"
                );
            }
        }
    }

    #[test]
    fn no_two_rows_of_the_page_share_a_key() {
        for (column, system) in [(2, "Windows"), (3, "Linux")] {
            let entries: Vec<(String, Vec<Shortcut>)> = page_rows()
                .iter()
                .map(|row| {
                    let keys = parse_shortcuts(row[column]).expect("keys that can be read");
                    (row[0].to_string(), keys)
                })
                .collect();
            if let Some((key, first, second)) = first_key_used_twice(&entries) {
                panic!("on {system}, {key:?} is the key of {first} and of {second}");
            }
        }
    }

    #[test]
    fn the_page_cites_firefox_and_chrome() {
        // Each source is a line "- [n] ..." of section 7.
        let sources: Vec<&str> = PAGE
            .lines()
            .filter_map(|line| line.strip_prefix("- ["))
            .filter_map(|line| line.split_once(']'))
            .map(|(number, _)| number)
            .collect();
        assert!(sources.len() >= 2, "section 7 has no sources: {sources:?}");
        for row in page_rows() {
            for (column, browser) in [(4, "Firefox"), (5, "Chrome")] {
                let cell = row[column];
                let number = cell
                    .rsplit_once('[')
                    .and_then(|(_, rest)| rest.strip_suffix(']'))
                    .unwrap_or_else(|| {
                        panic!("{}: the {browser} cell {cell:?} cites no source", row[0])
                    });
                assert!(
                    sources.contains(&number),
                    "{}: the {browser} cell cites [{number}], which section 7 does not define",
                    row[0]
                );
            }
        }
    }

    #[test]
    fn every_key_finds_its_command() {
        for command in Command::ALL {
            for shortcut in command.shortcuts() {
                assert_eq!(Command::for_shortcut(*shortcut), Some(command));
            }
        }
    }

    #[test]
    fn the_keys_of_firefox_and_chrome_are_there() {
        let find = |ctrl, alt, key| {
            Command::for_shortcut(Shortcut {
                ctrl,
                alt,
                shift: false,
                key,
            })
        };
        assert_eq!(
            find(true, false, Key::Char('l')),
            Some(Command::FocusAddress)
        );
        assert_eq!(
            find(false, true, Key::Char('d')),
            Some(Command::FocusAddress)
        );
        assert_eq!(find(false, false, Key::F6), Some(Command::SwitchPane));
        assert_eq!(find(false, true, Key::Left), Some(Command::Back));
        assert_eq!(find(false, true, Key::Right), Some(Command::Forward));
        assert_eq!(find(false, false, Key::F5), Some(Command::Reload));
        assert_eq!(find(true, false, Key::Char('r')), Some(Command::Reload));
        assert_eq!(find(false, false, Key::Escape), Some(Command::Cancel));
        assert_eq!(find(false, false, Key::Enter), Some(Command::GoToAddress));
        assert_eq!(find(false, false, Key::Tab), Some(Command::NextControl));
        assert_eq!(find(false, false, Key::Space), Some(Command::PressFocused));
        assert_eq!(find(false, false, Key::Char('x')), None);
    }

    #[test]
    fn the_keys_of_the_tabs_are_those_of_firefox_and_chrome() {
        let find = |ctrl, shift, key| {
            Command::for_shortcut(Shortcut {
                ctrl,
                alt: false,
                shift,
                key,
            })
        };
        assert_eq!(find(true, false, Key::Char('t')), Some(Command::NewTab));
        assert_eq!(find(true, false, Key::Char('w')), Some(Command::CloseTab));
        assert_eq!(find(true, false, Key::F4), Some(Command::CloseTab));
        assert_eq!(find(true, false, Key::Tab), Some(Command::NextTab));
        assert_eq!(find(true, false, Key::PageDown), Some(Command::NextTab));
        assert_eq!(find(true, true, Key::Tab), Some(Command::PreviousTab));
        assert_eq!(find(true, false, Key::PageUp), Some(Command::PreviousTab));
        assert_eq!(find(true, true, Key::Char('t')), Some(Command::ReopenTab));
        assert_eq!(find(true, true, Key::PageUp), Some(Command::MoveTabLeft));
        assert_eq!(find(true, true, Key::PageDown), Some(Command::MoveTabRight));
        for number in 1..=NUMBERED_TABS {
            let digit = char::from_digit(u32::from(number), 10).expect("a digit");
            assert_eq!(
                find(true, false, Key::Char(digit)),
                Some(Command::GoToTab(number))
            );
        }
        assert_eq!(
            find(true, false, Key::Char('9')),
            Some(Command::GoToLastTab)
        );
        // No key for a tab that has no command, and a digit without Ctrl is the page's.
        assert!(Command::GoToTab(9).shortcuts().is_empty());
        assert!(Command::GoToTab(0).shortcuts().is_empty());
        assert_eq!(find(false, false, Key::Char('1')), None);
        // Tab and Shift+Tab are still the keyboard's, and Ctrl+Tab is not Tab.
        assert_eq!(
            Command::for_shortcut(plain(Key::Tab)),
            Some(Command::NextControl)
        );
    }

    #[test]
    fn the_tab_commands_have_their_words_and_a_hint_with_the_first_key() {
        assert_eq!(Command::NewTab.hint(), "Open a new tab (Ctrl+T)");
        assert_eq!(Command::CloseTab.hint(), "Close the tab (Ctrl+W)");
        assert_eq!(Command::GoToTab(3).hint(), "Go to tab 3 (Ctrl+3)");
        assert_eq!(Command::GoToLastTab.hint(), "Go to the last tab (Ctrl+9)");
        assert_eq!(
            Command::MoveTabLeft.hint(),
            "Move the tab to the left (Ctrl+Shift+Page Up)"
        );
        // Every number that has a command has a name and a label of its own.
        let names: Vec<&str> = (1..=NUMBERED_TABS)
            .map(|number| Command::GoToTab(number).name())
            .collect();
        assert_eq!(names.len(), usize::from(NUMBERED_TABS));
        assert!(!names.contains(&"tabs.go_to_none"));
    }

    #[test]
    fn shift_tab_is_the_other_way_and_shift_changes_no_other_key() {
        let with_shift = |key| {
            Command::for_shortcut(Shortcut {
                ctrl: false,
                alt: false,
                shift: true,
                key,
            })
        };
        assert_eq!(with_shift(Key::Tab), Some(Command::PreviousControl));
        // Ctrl+Shift+L is not Ctrl+L, and Shift+F6 is not F6.
        assert_eq!(with_shift(Key::F6), None);
        assert_eq!(
            Command::for_shortcut(Shortcut {
                ctrl: true,
                alt: false,
                shift: true,
                key: Key::Char('l'),
            }),
            None
        );
    }

    #[test]
    fn names_are_unique_and_every_command_has_a_label_and_a_key_but_two() {
        let mut names = Vec::new();
        let mut without_a_key = Vec::new();
        for command in Command::ALL {
            assert!(!names.contains(&command.name()));
            names.push(command.name());
            assert!(!command.label().is_empty());
            if command.shortcuts().is_empty() {
                without_a_key.push(command);
            }
        }
        // The two commands of the site button have no key of their own, and say so in the table
        // (section 9.1 of its specification proposes none). "Close find bar" is the bar's button:
        // the key of the bar's field is Escape, which is not a key of the table (rule FP6).
        assert_eq!(
            without_a_key,
            [
                Command::ShowSiteInformation,
                Command::ToggleBlocking,
                Command::FindClose
            ]
        );
    }

    #[test]
    fn the_site_commands_have_their_words_and_a_hint_with_no_key() {
        assert_eq!(Command::ShowSiteInformation.hint(), "Show site information");
        assert_eq!(
            Command::ToggleBlocking.hint(),
            "Turn blocking off (or on) for this site"
        );
    }

    #[test]
    fn hints_name_the_first_key() {
        assert_eq!(Command::Back.hint(), "Back (Alt+Left)");
        assert_eq!(Command::Reload.hint(), "Reload (F5)");
        assert_eq!(Command::FocusAddress.hint(), "Go to the address (Ctrl+L)");
        assert_eq!(
            Command::PreviousControl.hint(),
            "Go to the previous control (Shift+Tab)"
        );
    }

    #[test]
    fn the_page_gets_enter_space_and_escape_that_has_no_work() {
        // With the keyboard on the page, Enter, Space and Escape are the page's (a form is sent
        // with Enter, a space is typed with Space); every other key of the table is the window's.
        let page_gets: Vec<&str> = Command::ALL
            .into_iter()
            .filter(|command| !command.kept_from_page(false))
            .map(Command::name)
            .collect();
        assert_eq!(page_gets, ["address.go", "address.cancel", "focus.press"]);
        // Escape has something to do when the address was edited or a message is shown.
        assert!(Command::Cancel.kept_from_page(true));
        // The other commands do not depend on it.
        for command in Command::ALL {
            if command != Command::Cancel {
                assert_eq!(
                    command.kept_from_page(true),
                    command.kept_from_page(false),
                    "{command:?}"
                );
            }
        }
    }
}
