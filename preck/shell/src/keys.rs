// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Key presses on the page of the web (issue #331).
//!
//! With the keyboard on the page, the window gives it every key press, and the text that an input
//! method composes, except the keys that are the window's: those of the table of commands
//! (`commands.rs`, `docs/design/ux/commands.md`) and those that the person gave a command on the
//! page of settings. This file is the decision, and the translation of Iced's key into the
//! engine's. It has no window in it, so the page test and the window use the same code (as the
//! page test of permission questions does with `Held`).
//!
//! * A key that is the window's never reaches the page, and neither does its release: the page
//!   is given a release only for a press that it was given.
//! * Enter, Space and Escape are the page's (`Command::kept_from_page`).
//! * A press that counts as "a key press on the page" for the permission questions (rule PG1) is
//!   marked: not Escape, and not Shift, Ctrl, Alt or their like pressed on their own.

use std::collections::HashSet;

use iced::advanced::input_method;
use iced::keyboard::{self, key};
use servo::{Code, ImeEvent, Key, KeyState, KeyboardEvent, Location, Modifiers, NamedKey};

use crate::commands::{Command, Key as CommandKey, Shortcut};
use crate::settings::profile::Profile;
use crate::settings::window as settings_window;

/// Who has a key: the window or the page, as the window's settings and state say.
#[derive(Clone, Copy)]
pub struct Owner<'a> {
    /// What the person gave the commands as keys (rule EK2).
    pub profile: &'a Profile,
    /// Whether Escape has something to do for the window: the address field was edited, or a
    /// message about the address is shown.
    pub escape_has_work: bool,
}

impl Owner<'_> {
    /// Whether a key press is the window's: it sends a command, by the table or by what the
    /// person set, and the command is one that acts from the page.
    pub fn keeps(&self, key: &keyboard::Key, modifiers: keyboard::Modifiers) -> bool {
        if let Some(shortcut) = shortcut(key, modifiers) &&
            let Some(command) = Command::for_shortcut(shortcut).filter(|command| {
                !settings_window::keys_left(self.profile, *command, &shortcut.describe())
            })
        {
            return command.kept_from_page(self.escape_has_work);
        }
        chord(key, modifiers)
            .and_then(|chord| settings_window::command_for_keys(self.profile, &chord))
            .is_some_and(|command| command.kept_from_page(self.escape_has_work))
    }
}

/// What the window does with one keyboard event of Iced.
#[derive(Debug)]
pub enum Decision {
    /// The window's own key: the page is given nothing.
    Kept,
    /// The page is given this event. `activation` says that it is a key press on the page for
    /// the permission questions (rule PG1).
    Deliver {
        event: KeyboardEvent,
        activation: bool,
    },
    /// Nothing for the page: not a key, or the release of a key that the page did not get.
    Ignore,
}

/// The keys that the page was given the press of, so that it is given the release, and only
/// that.
#[derive(Default)]
pub struct PageKeys {
    down: HashSet<key::Physical>,
}

impl PageKeys {
    /// What the page is to be given round a press of the right button while Shift is held, if it
    /// has not been given Shift itself (the keyboard was elsewhere): Shift down before the press
    /// and up after it, so that the engine knows of it (rule PG2 of
    /// `docs/design/ux/page-menu.md`).
    pub fn shift_round_a_press(&self) -> Option<[KeyboardEvent; 2]> {
        let held = [key::Code::ShiftLeft, key::Code::ShiftRight]
            .iter()
            .any(|code| self.down.contains(&key::Physical::Code(*code)));
        (!held).then(|| {
            [KeyState::Down, KeyState::Up].map(|state| {
                KeyboardEvent::new_without_event(
                    state,
                    Key::Named(NamedKey::Shift),
                    Code::ShiftLeft,
                    Location::Left,
                    Modifiers::SHIFT,
                    false,
                    false,
                )
            })
        })
    }

    /// Decides what a keyboard event of Iced is worth to the page. It is for an event that
    /// arrives while the keyboard is on the page; a release is passed on even after the keyboard
    /// has left, so that the page is not left with a key it thinks is down.
    pub fn decide(
        &mut self,
        event: &keyboard::Event,
        owner: &Owner<'_>,
        on_page: bool,
    ) -> Decision {
        match event {
            keyboard::Event::KeyPressed {
                key,
                modified_key,
                physical_key,
                location,
                modifiers,
                repeat,
                ..
            } => {
                if !on_page {
                    return Decision::Ignore;
                }
                if owner.keeps(key, *modifiers) {
                    return Decision::Kept;
                }
                self.down.insert(*physical_key);
                Decision::Deliver {
                    event: KeyboardEvent::new_without_event(
                        KeyState::Down,
                        dom_key(modified_key),
                        physical(*physical_key),
                        location_of(*location),
                        modifiers_of(*modifiers),
                        *repeat,
                        false,
                    ),
                    activation: counts_as_a_key_press(key),
                }
            },
            keyboard::Event::KeyReleased {
                modified_key,
                physical_key,
                location,
                modifiers,
                ..
            } => {
                if !self.down.remove(physical_key) {
                    return Decision::Ignore;
                }
                Decision::Deliver {
                    event: KeyboardEvent::new_without_event(
                        KeyState::Up,
                        dom_key(modified_key),
                        physical(*physical_key),
                        location_of(*location),
                        modifiers_of(*modifiers),
                        false,
                        false,
                    ),
                    activation: false,
                }
            },
            keyboard::Event::ModifiersChanged(_) => Decision::Ignore,
        }
    }
}

/// Whether a press of this key is a key press on the page, as rule PG1 says: not Escape, and not
/// Shift, Ctrl, Alt or the like pressed on their own.
pub fn counts_as_a_key_press(key: &keyboard::Key) -> bool {
    use keyboard::key::Named;
    !matches!(
        key,
        keyboard::Key::Named(
            Named::Escape |
                Named::Shift |
                Named::Control |
                Named::Alt |
                Named::AltGraph |
                Named::Super |
                Named::Hyper |
                Named::Meta |
                Named::CapsLock |
                Named::NumLock |
                Named::ScrollLock |
                Named::Fn |
                Named::FnLock |
                Named::Symbol
        )
    )
}

/// What Iced's input method says, as the engine takes it. A composition that is empty is not
/// passed on: Iced (through winit) sends one just before it commits the text, and it cannot be
/// told from a composition that was cancelled. The cost is that a cancelled composition stays in
/// the page's field until the next key (`docs/shell.md`).
pub fn ime_event(event: &input_method::Event) -> Option<ImeEvent> {
    match event {
        input_method::Event::Preedit(text, range) if !text.is_empty() => Some(ImeEvent::Update(
            text.clone(),
            range.as_ref().map(|range| (range.start, range.end)),
        )),
        input_method::Event::Commit(text) => Some(ImeEvent::Commit(text.clone())),
        _ => None,
    }
}

/// Reads a key press as a shortcut of the table, if it is a key that the table has a name for.
pub fn shortcut(key: &keyboard::Key, modifiers: keyboard::Modifiers) -> Option<Shortcut> {
    use keyboard::key::Named;
    let key = match key.as_ref() {
        keyboard::Key::Named(Named::ArrowLeft) => CommandKey::Left,
        keyboard::Key::Named(Named::ArrowRight) => CommandKey::Right,
        keyboard::Key::Named(Named::ArrowUp) => CommandKey::Up,
        keyboard::Key::Named(Named::ArrowDown) => CommandKey::Down,
        keyboard::Key::Named(Named::Home) => CommandKey::Home,
        keyboard::Key::Named(Named::End) => CommandKey::End,
        keyboard::Key::Named(Named::Enter) => CommandKey::Enter,
        keyboard::Key::Named(Named::Escape) => CommandKey::Escape,
        keyboard::Key::Named(Named::Tab) => CommandKey::Tab,
        keyboard::Key::Named(Named::Space) => CommandKey::Space,
        keyboard::Key::Named(Named::F3) => CommandKey::F3,
        keyboard::Key::Named(Named::F4) => CommandKey::F4,
        keyboard::Key::Named(Named::F5) => CommandKey::F5,
        keyboard::Key::Named(Named::F6) => CommandKey::F6,
        keyboard::Key::Named(Named::F10) => CommandKey::F10,
        keyboard::Key::Named(Named::ContextMenu) => CommandKey::Menu,
        keyboard::Key::Named(Named::PageUp) => CommandKey::PageUp,
        keyboard::Key::Named(Named::PageDown) => CommandKey::PageDown,
        keyboard::Key::Named(Named::Delete) => CommandKey::Delete,
        keyboard::Key::Character(text) => {
            let mut letters = text.chars();
            match (letters.next(), letters.next()) {
                (Some(letter), None) => CommandKey::Char(letter.to_ascii_lowercase()),
                _ => return None,
            }
        },
        _ => return None,
    };
    Some(Shortcut {
        ctrl: modifiers.control(),
        alt: modifiers.alt(),
        // The Shift that types a plus is not a modifier of the key (rule PZ1 of
        // `docs/design/ux/find-and-zoom.md`): Ctrl+Plus is the same press on a keyboard where
        // the plus needs Shift (its key is then the equals sign, with Shift) and on one where
        // it does not.
        shift: modifiers.shift() && !matches!(key, CommandKey::Char('+' | '=')),
        key,
    })
}

/// Reads a key press as the page of settings writes keys (`Ctrl+,`, `Alt+Left`, `F9`), for any
/// key that has a name there.
pub fn chord(key: &keyboard::Key, modifiers: keyboard::Modifiers) -> Option<String> {
    use keyboard::key::Named;
    let name = match key.as_ref() {
        keyboard::Key::Named(named) => match named {
            Named::ArrowLeft => "Left",
            Named::ArrowRight => "Right",
            Named::ArrowUp => "Up",
            Named::ArrowDown => "Down",
            Named::Enter => "Enter",
            Named::Escape => "Escape",
            Named::Tab => "Tab",
            Named::Space => "Space",
            Named::Backspace => "Backspace",
            Named::Delete => "Delete",
            Named::Home => "Home",
            Named::End => "End",
            Named::PageUp => "Page Up",
            Named::PageDown => "Page Down",
            Named::F1 => "F1",
            Named::F2 => "F2",
            Named::F3 => "F3",
            Named::F4 => "F4",
            Named::F5 => "F5",
            Named::F6 => "F6",
            Named::F7 => "F7",
            Named::F8 => "F8",
            Named::F9 => "F9",
            Named::F10 => "F10",
            Named::F11 => "F11",
            Named::F12 => "F12",
            _ => return None,
        }
        .to_owned(),
        keyboard::Key::Character(text) => {
            let mut letters = text.chars();
            match (letters.next(), letters.next()) {
                (Some(letter), None) => letter.to_ascii_uppercase().to_string(),
                _ => return None,
            }
        },
        keyboard::Key::Unidentified => return None,
    };
    let mut chord = String::new();
    if modifiers.control() {
        chord.push_str("Ctrl+");
    }
    if modifiers.alt() {
        chord.push_str("Alt+");
    }
    if modifiers.shift() {
        chord.push_str("Shift+");
    }
    chord.push_str(&name);
    Some(chord)
}

/// The page's name for a key, as it is with the modifiers applied (`KeyboardEvent.key`).
fn dom_key(key: &keyboard::Key) -> Key {
    match key {
        keyboard::Key::Character(text) => Key::Character(text.to_string()),
        keyboard::Key::Named(named) => named_of(*named),
        keyboard::Key::Unidentified => Key::Named(NamedKey::Unidentified),
    }
}

fn physical(physical: key::Physical) -> Code {
    match physical {
        key::Physical::Code(code) => code_of(code),
        key::Physical::Unidentified(_) => Code::Unidentified,
    }
}

fn location_of(location: keyboard::Location) -> Location {
    match location {
        keyboard::Location::Standard => Location::Standard,
        keyboard::Location::Left => Location::Left,
        keyboard::Location::Right => Location::Right,
        keyboard::Location::Numpad => Location::Numpad,
    }
}

fn modifiers_of(modifiers: keyboard::Modifiers) -> Modifiers {
    let mut held = Modifiers::empty();
    held.set(Modifiers::SHIFT, modifiers.shift());
    held.set(Modifiers::CONTROL, modifiers.control());
    held.set(Modifiers::ALT, modifiers.alt());
    held.set(Modifiers::META, modifiers.logo());
    held
}

/// The page's name for a physical key (`KeyboardEvent.code`).
fn code_of(code: key::Code) -> Code {
    match code {
        key::Code::SuperLeft => Code::MetaLeft,
        key::Code::SuperRight => Code::MetaRight,
        key::Code::Backquote => Code::Backquote,
        key::Code::Backslash => Code::Backslash,
        key::Code::BracketLeft => Code::BracketLeft,
        key::Code::BracketRight => Code::BracketRight,
        key::Code::Comma => Code::Comma,
        key::Code::Digit0 => Code::Digit0,
        key::Code::Digit1 => Code::Digit1,
        key::Code::Digit2 => Code::Digit2,
        key::Code::Digit3 => Code::Digit3,
        key::Code::Digit4 => Code::Digit4,
        key::Code::Digit5 => Code::Digit5,
        key::Code::Digit6 => Code::Digit6,
        key::Code::Digit7 => Code::Digit7,
        key::Code::Digit8 => Code::Digit8,
        key::Code::Digit9 => Code::Digit9,
        key::Code::Equal => Code::Equal,
        key::Code::IntlBackslash => Code::IntlBackslash,
        key::Code::IntlRo => Code::IntlRo,
        key::Code::IntlYen => Code::IntlYen,
        key::Code::KeyA => Code::KeyA,
        key::Code::KeyB => Code::KeyB,
        key::Code::KeyC => Code::KeyC,
        key::Code::KeyD => Code::KeyD,
        key::Code::KeyE => Code::KeyE,
        key::Code::KeyF => Code::KeyF,
        key::Code::KeyG => Code::KeyG,
        key::Code::KeyH => Code::KeyH,
        key::Code::KeyI => Code::KeyI,
        key::Code::KeyJ => Code::KeyJ,
        key::Code::KeyK => Code::KeyK,
        key::Code::KeyL => Code::KeyL,
        key::Code::KeyM => Code::KeyM,
        key::Code::KeyN => Code::KeyN,
        key::Code::KeyO => Code::KeyO,
        key::Code::KeyP => Code::KeyP,
        key::Code::KeyQ => Code::KeyQ,
        key::Code::KeyR => Code::KeyR,
        key::Code::KeyS => Code::KeyS,
        key::Code::KeyT => Code::KeyT,
        key::Code::KeyU => Code::KeyU,
        key::Code::KeyV => Code::KeyV,
        key::Code::KeyW => Code::KeyW,
        key::Code::KeyX => Code::KeyX,
        key::Code::KeyY => Code::KeyY,
        key::Code::KeyZ => Code::KeyZ,
        key::Code::Minus => Code::Minus,
        key::Code::Period => Code::Period,
        key::Code::Quote => Code::Quote,
        key::Code::Semicolon => Code::Semicolon,
        key::Code::Slash => Code::Slash,
        key::Code::AltLeft => Code::AltLeft,
        key::Code::AltRight => Code::AltRight,
        key::Code::Backspace => Code::Backspace,
        key::Code::CapsLock => Code::CapsLock,
        key::Code::ContextMenu => Code::ContextMenu,
        key::Code::ControlLeft => Code::ControlLeft,
        key::Code::ControlRight => Code::ControlRight,
        key::Code::Enter => Code::Enter,
        key::Code::ShiftLeft => Code::ShiftLeft,
        key::Code::ShiftRight => Code::ShiftRight,
        key::Code::Space => Code::Space,
        key::Code::Tab => Code::Tab,
        key::Code::Convert => Code::Convert,
        key::Code::KanaMode => Code::KanaMode,
        key::Code::Lang1 => Code::Lang1,
        key::Code::Lang2 => Code::Lang2,
        key::Code::Lang3 => Code::Lang3,
        key::Code::Lang4 => Code::Lang4,
        key::Code::Lang5 => Code::Lang5,
        key::Code::NonConvert => Code::NonConvert,
        key::Code::Delete => Code::Delete,
        key::Code::End => Code::End,
        key::Code::Help => Code::Help,
        key::Code::Home => Code::Home,
        key::Code::Insert => Code::Insert,
        key::Code::PageDown => Code::PageDown,
        key::Code::PageUp => Code::PageUp,
        key::Code::ArrowDown => Code::ArrowDown,
        key::Code::ArrowLeft => Code::ArrowLeft,
        key::Code::ArrowRight => Code::ArrowRight,
        key::Code::ArrowUp => Code::ArrowUp,
        key::Code::NumLock => Code::NumLock,
        key::Code::Numpad0 => Code::Numpad0,
        key::Code::Numpad1 => Code::Numpad1,
        key::Code::Numpad2 => Code::Numpad2,
        key::Code::Numpad3 => Code::Numpad3,
        key::Code::Numpad4 => Code::Numpad4,
        key::Code::Numpad5 => Code::Numpad5,
        key::Code::Numpad6 => Code::Numpad6,
        key::Code::Numpad7 => Code::Numpad7,
        key::Code::Numpad8 => Code::Numpad8,
        key::Code::Numpad9 => Code::Numpad9,
        key::Code::NumpadAdd => Code::NumpadAdd,
        key::Code::NumpadBackspace => Code::NumpadBackspace,
        key::Code::NumpadClear => Code::NumpadClear,
        key::Code::NumpadClearEntry => Code::NumpadClearEntry,
        key::Code::NumpadComma => Code::NumpadComma,
        key::Code::NumpadDecimal => Code::NumpadDecimal,
        key::Code::NumpadDivide => Code::NumpadDivide,
        key::Code::NumpadEnter => Code::NumpadEnter,
        key::Code::NumpadEqual => Code::NumpadEqual,
        key::Code::NumpadHash => Code::NumpadHash,
        key::Code::NumpadMemoryAdd => Code::NumpadMemoryAdd,
        key::Code::NumpadMemoryClear => Code::NumpadMemoryClear,
        key::Code::NumpadMemoryRecall => Code::NumpadMemoryRecall,
        key::Code::NumpadMemoryStore => Code::NumpadMemoryStore,
        key::Code::NumpadMemorySubtract => Code::NumpadMemorySubtract,
        key::Code::NumpadMultiply => Code::NumpadMultiply,
        key::Code::NumpadParenLeft => Code::NumpadParenLeft,
        key::Code::NumpadParenRight => Code::NumpadParenRight,
        key::Code::NumpadStar => Code::NumpadStar,
        key::Code::NumpadSubtract => Code::NumpadSubtract,
        key::Code::Escape => Code::Escape,
        key::Code::Fn => Code::Fn,
        key::Code::FnLock => Code::FnLock,
        key::Code::PrintScreen => Code::PrintScreen,
        key::Code::ScrollLock => Code::ScrollLock,
        key::Code::Pause => Code::Pause,
        key::Code::BrowserBack => Code::BrowserBack,
        key::Code::BrowserFavorites => Code::BrowserFavorites,
        key::Code::BrowserForward => Code::BrowserForward,
        key::Code::BrowserHome => Code::BrowserHome,
        key::Code::BrowserRefresh => Code::BrowserRefresh,
        key::Code::BrowserSearch => Code::BrowserSearch,
        key::Code::BrowserStop => Code::BrowserStop,
        key::Code::Eject => Code::Eject,
        key::Code::LaunchApp1 => Code::LaunchApp1,
        key::Code::LaunchApp2 => Code::LaunchApp2,
        key::Code::LaunchMail => Code::LaunchMail,
        key::Code::MediaPlayPause => Code::MediaPlayPause,
        key::Code::MediaSelect => Code::MediaSelect,
        key::Code::MediaStop => Code::MediaStop,
        key::Code::MediaTrackNext => Code::MediaTrackNext,
        key::Code::MediaTrackPrevious => Code::MediaTrackPrevious,
        key::Code::Power => Code::Power,
        key::Code::Sleep => Code::Sleep,
        key::Code::AudioVolumeDown => Code::AudioVolumeDown,
        key::Code::AudioVolumeMute => Code::AudioVolumeMute,
        key::Code::AudioVolumeUp => Code::AudioVolumeUp,
        key::Code::WakeUp => Code::WakeUp,
        key::Code::Abort => Code::Abort,
        key::Code::Resume => Code::Resume,
        key::Code::Suspend => Code::Suspend,
        key::Code::Again => Code::Again,
        key::Code::Copy => Code::Copy,
        key::Code::Cut => Code::Cut,
        key::Code::Find => Code::Find,
        key::Code::Open => Code::Open,
        key::Code::Paste => Code::Paste,
        key::Code::Props => Code::Props,
        key::Code::Select => Code::Select,
        key::Code::Undo => Code::Undo,
        key::Code::Hiragana => Code::Hiragana,
        key::Code::Katakana => Code::Katakana,
        key::Code::F1 => Code::F1,
        key::Code::F2 => Code::F2,
        key::Code::F3 => Code::F3,
        key::Code::F4 => Code::F4,
        key::Code::F5 => Code::F5,
        key::Code::F6 => Code::F6,
        key::Code::F7 => Code::F7,
        key::Code::F8 => Code::F8,
        key::Code::F9 => Code::F9,
        key::Code::F10 => Code::F10,
        key::Code::F11 => Code::F11,
        key::Code::F12 => Code::F12,
        key::Code::F13 => Code::F13,
        key::Code::F14 => Code::F14,
        key::Code::F15 => Code::F15,
        key::Code::F16 => Code::F16,
        key::Code::F17 => Code::F17,
        key::Code::F18 => Code::F18,
        key::Code::F19 => Code::F19,
        key::Code::F20 => Code::F20,
        key::Code::F21 => Code::F21,
        key::Code::F22 => Code::F22,
        key::Code::F23 => Code::F23,
        key::Code::F24 => Code::F24,
        key::Code::F25 => Code::F25,
        key::Code::F26 => Code::F26,
        key::Code::F27 => Code::F27,
        key::Code::F28 => Code::F28,
        key::Code::F29 => Code::F29,
        key::Code::F30 => Code::F30,
        key::Code::F31 => Code::F31,
        key::Code::F32 => Code::F32,
        key::Code::F33 => Code::F33,
        key::Code::F34 => Code::F34,
        key::Code::F35 => Code::F35,
        #[allow(unreachable_patterns)]
        _ => Code::Unidentified,
    }
}

/// The page's name for a key that is not a character (`KeyboardEvent.key`).
fn named_of(named: key::Named) -> Key {
    Key::Named(match named {
        key::Named::Space => return Key::Character(" ".to_owned()),
        key::Named::Super | key::Named::Hyper => NamedKey::Meta,
        key::Named::Alt => NamedKey::Alt,
        key::Named::AltGraph => NamedKey::AltGraph,
        key::Named::CapsLock => NamedKey::CapsLock,
        key::Named::Control => NamedKey::Control,
        key::Named::Fn => NamedKey::Fn,
        key::Named::FnLock => NamedKey::FnLock,
        key::Named::NumLock => NamedKey::NumLock,
        key::Named::ScrollLock => NamedKey::ScrollLock,
        key::Named::Shift => NamedKey::Shift,
        key::Named::Symbol => NamedKey::Symbol,
        key::Named::SymbolLock => NamedKey::SymbolLock,
        key::Named::Meta => NamedKey::Meta,
        key::Named::Enter => NamedKey::Enter,
        key::Named::Tab => NamedKey::Tab,
        key::Named::ArrowDown => NamedKey::ArrowDown,
        key::Named::ArrowLeft => NamedKey::ArrowLeft,
        key::Named::ArrowRight => NamedKey::ArrowRight,
        key::Named::ArrowUp => NamedKey::ArrowUp,
        key::Named::End => NamedKey::End,
        key::Named::Home => NamedKey::Home,
        key::Named::PageDown => NamedKey::PageDown,
        key::Named::PageUp => NamedKey::PageUp,
        key::Named::Backspace => NamedKey::Backspace,
        key::Named::Clear => NamedKey::Clear,
        key::Named::Copy => NamedKey::Copy,
        key::Named::CrSel => NamedKey::CrSel,
        key::Named::Cut => NamedKey::Cut,
        key::Named::Delete => NamedKey::Delete,
        key::Named::EraseEof => NamedKey::EraseEof,
        key::Named::ExSel => NamedKey::ExSel,
        key::Named::Insert => NamedKey::Insert,
        key::Named::Paste => NamedKey::Paste,
        key::Named::Redo => NamedKey::Redo,
        key::Named::Undo => NamedKey::Undo,
        key::Named::Accept => NamedKey::Accept,
        key::Named::Again => NamedKey::Again,
        key::Named::Attn => NamedKey::Attn,
        key::Named::Cancel => NamedKey::Cancel,
        key::Named::ContextMenu => NamedKey::ContextMenu,
        key::Named::Escape => NamedKey::Escape,
        key::Named::Execute => NamedKey::Execute,
        key::Named::Find => NamedKey::Find,
        key::Named::Help => NamedKey::Help,
        key::Named::Pause => NamedKey::Pause,
        key::Named::Play => NamedKey::Play,
        key::Named::Props => NamedKey::Props,
        key::Named::Select => NamedKey::Select,
        key::Named::ZoomIn => NamedKey::ZoomIn,
        key::Named::ZoomOut => NamedKey::ZoomOut,
        key::Named::BrightnessDown => NamedKey::BrightnessDown,
        key::Named::BrightnessUp => NamedKey::BrightnessUp,
        key::Named::Eject => NamedKey::Eject,
        key::Named::LogOff => NamedKey::LogOff,
        key::Named::Power => NamedKey::Power,
        key::Named::PowerOff => NamedKey::PowerOff,
        key::Named::PrintScreen => NamedKey::PrintScreen,
        key::Named::Hibernate => NamedKey::Hibernate,
        key::Named::Standby => NamedKey::Standby,
        key::Named::WakeUp => NamedKey::WakeUp,
        key::Named::AllCandidates => NamedKey::AllCandidates,
        key::Named::Alphanumeric => NamedKey::Alphanumeric,
        key::Named::CodeInput => NamedKey::CodeInput,
        key::Named::Compose => NamedKey::Compose,
        key::Named::Convert => NamedKey::Convert,
        key::Named::FinalMode => NamedKey::FinalMode,
        key::Named::GroupFirst => NamedKey::GroupFirst,
        key::Named::GroupLast => NamedKey::GroupLast,
        key::Named::GroupNext => NamedKey::GroupNext,
        key::Named::GroupPrevious => NamedKey::GroupPrevious,
        key::Named::ModeChange => NamedKey::ModeChange,
        key::Named::NextCandidate => NamedKey::NextCandidate,
        key::Named::NonConvert => NamedKey::NonConvert,
        key::Named::PreviousCandidate => NamedKey::PreviousCandidate,
        key::Named::Process => NamedKey::Process,
        key::Named::SingleCandidate => NamedKey::SingleCandidate,
        key::Named::HangulMode => NamedKey::HangulMode,
        key::Named::HanjaMode => NamedKey::HanjaMode,
        key::Named::JunjaMode => NamedKey::JunjaMode,
        key::Named::Eisu => NamedKey::Eisu,
        key::Named::Hankaku => NamedKey::Hankaku,
        key::Named::Hiragana => NamedKey::Hiragana,
        key::Named::HiraganaKatakana => NamedKey::HiraganaKatakana,
        key::Named::KanaMode => NamedKey::KanaMode,
        key::Named::KanjiMode => NamedKey::KanjiMode,
        key::Named::Katakana => NamedKey::Katakana,
        key::Named::Romaji => NamedKey::Romaji,
        key::Named::Zenkaku => NamedKey::Zenkaku,
        key::Named::ZenkakuHankaku => NamedKey::ZenkakuHankaku,
        key::Named::Soft1 => NamedKey::Soft1,
        key::Named::Soft2 => NamedKey::Soft2,
        key::Named::Soft3 => NamedKey::Soft3,
        key::Named::Soft4 => NamedKey::Soft4,
        key::Named::ChannelDown => NamedKey::ChannelDown,
        key::Named::ChannelUp => NamedKey::ChannelUp,
        key::Named::Close => NamedKey::Close,
        key::Named::MailForward => NamedKey::MailForward,
        key::Named::MailReply => NamedKey::MailReply,
        key::Named::MailSend => NamedKey::MailSend,
        key::Named::MediaClose => NamedKey::MediaClose,
        key::Named::MediaFastForward => NamedKey::MediaFastForward,
        key::Named::MediaPause => NamedKey::MediaPause,
        key::Named::MediaPlay => NamedKey::MediaPlay,
        key::Named::MediaPlayPause => NamedKey::MediaPlayPause,
        key::Named::MediaRecord => NamedKey::MediaRecord,
        key::Named::MediaRewind => NamedKey::MediaRewind,
        key::Named::MediaStop => NamedKey::MediaStop,
        key::Named::MediaTrackNext => NamedKey::MediaTrackNext,
        key::Named::MediaTrackPrevious => NamedKey::MediaTrackPrevious,
        key::Named::New => NamedKey::New,
        key::Named::Open => NamedKey::Open,
        key::Named::Print => NamedKey::Print,
        key::Named::Save => NamedKey::Save,
        key::Named::SpellCheck => NamedKey::SpellCheck,
        key::Named::Key11 => NamedKey::Key11,
        key::Named::Key12 => NamedKey::Key12,
        key::Named::AudioBalanceLeft => NamedKey::AudioBalanceLeft,
        key::Named::AudioBalanceRight => NamedKey::AudioBalanceRight,
        key::Named::AudioBassBoostDown => NamedKey::AudioBassBoostDown,
        key::Named::AudioBassBoostToggle => NamedKey::AudioBassBoostToggle,
        key::Named::AudioBassBoostUp => NamedKey::AudioBassBoostUp,
        key::Named::AudioFaderFront => NamedKey::AudioFaderFront,
        key::Named::AudioFaderRear => NamedKey::AudioFaderRear,
        key::Named::AudioSurroundModeNext => NamedKey::AudioSurroundModeNext,
        key::Named::AudioTrebleDown => NamedKey::AudioTrebleDown,
        key::Named::AudioTrebleUp => NamedKey::AudioTrebleUp,
        key::Named::AudioVolumeDown => NamedKey::AudioVolumeDown,
        key::Named::AudioVolumeUp => NamedKey::AudioVolumeUp,
        key::Named::AudioVolumeMute => NamedKey::AudioVolumeMute,
        key::Named::MicrophoneToggle => NamedKey::MicrophoneToggle,
        key::Named::MicrophoneVolumeDown => NamedKey::MicrophoneVolumeDown,
        key::Named::MicrophoneVolumeUp => NamedKey::MicrophoneVolumeUp,
        key::Named::MicrophoneVolumeMute => NamedKey::MicrophoneVolumeMute,
        key::Named::SpeechCorrectionList => NamedKey::SpeechCorrectionList,
        key::Named::SpeechInputToggle => NamedKey::SpeechInputToggle,
        key::Named::LaunchApplication1 => NamedKey::LaunchApplication1,
        key::Named::LaunchApplication2 => NamedKey::LaunchApplication2,
        key::Named::LaunchCalendar => NamedKey::LaunchCalendar,
        key::Named::LaunchContacts => NamedKey::LaunchContacts,
        key::Named::LaunchMail => NamedKey::LaunchMail,
        key::Named::LaunchMediaPlayer => NamedKey::LaunchMediaPlayer,
        key::Named::LaunchMusicPlayer => NamedKey::LaunchMusicPlayer,
        key::Named::LaunchPhone => NamedKey::LaunchPhone,
        key::Named::LaunchScreenSaver => NamedKey::LaunchScreenSaver,
        key::Named::LaunchSpreadsheet => NamedKey::LaunchSpreadsheet,
        key::Named::LaunchWebBrowser => NamedKey::LaunchWebBrowser,
        key::Named::LaunchWebCam => NamedKey::LaunchWebCam,
        key::Named::LaunchWordProcessor => NamedKey::LaunchWordProcessor,
        key::Named::BrowserBack => NamedKey::BrowserBack,
        key::Named::BrowserFavorites => NamedKey::BrowserFavorites,
        key::Named::BrowserForward => NamedKey::BrowserForward,
        key::Named::BrowserHome => NamedKey::BrowserHome,
        key::Named::BrowserRefresh => NamedKey::BrowserRefresh,
        key::Named::BrowserSearch => NamedKey::BrowserSearch,
        key::Named::BrowserStop => NamedKey::BrowserStop,
        key::Named::AppSwitch => NamedKey::AppSwitch,
        key::Named::Call => NamedKey::Call,
        key::Named::Camera => NamedKey::Camera,
        key::Named::CameraFocus => NamedKey::CameraFocus,
        key::Named::EndCall => NamedKey::EndCall,
        key::Named::GoBack => NamedKey::GoBack,
        key::Named::GoHome => NamedKey::GoHome,
        key::Named::HeadsetHook => NamedKey::HeadsetHook,
        key::Named::LastNumberRedial => NamedKey::LastNumberRedial,
        key::Named::Notification => NamedKey::Notification,
        key::Named::MannerMode => NamedKey::MannerMode,
        key::Named::VoiceDial => NamedKey::VoiceDial,
        key::Named::TV => NamedKey::TV,
        key::Named::TV3DMode => NamedKey::TV3DMode,
        key::Named::TVAntennaCable => NamedKey::TVAntennaCable,
        key::Named::TVAudioDescription => NamedKey::TVAudioDescription,
        key::Named::TVAudioDescriptionMixDown => NamedKey::TVAudioDescriptionMixDown,
        key::Named::TVAudioDescriptionMixUp => NamedKey::TVAudioDescriptionMixUp,
        key::Named::TVContentsMenu => NamedKey::TVContentsMenu,
        key::Named::TVDataService => NamedKey::TVDataService,
        key::Named::TVInput => NamedKey::TVInput,
        key::Named::TVInputComponent1 => NamedKey::TVInputComponent1,
        key::Named::TVInputComponent2 => NamedKey::TVInputComponent2,
        key::Named::TVInputComposite1 => NamedKey::TVInputComposite1,
        key::Named::TVInputComposite2 => NamedKey::TVInputComposite2,
        key::Named::TVInputHDMI1 => NamedKey::TVInputHDMI1,
        key::Named::TVInputHDMI2 => NamedKey::TVInputHDMI2,
        key::Named::TVInputHDMI3 => NamedKey::TVInputHDMI3,
        key::Named::TVInputHDMI4 => NamedKey::TVInputHDMI4,
        key::Named::TVInputVGA1 => NamedKey::TVInputVGA1,
        key::Named::TVMediaContext => NamedKey::TVMediaContext,
        key::Named::TVNetwork => NamedKey::TVNetwork,
        key::Named::TVNumberEntry => NamedKey::TVNumberEntry,
        key::Named::TVPower => NamedKey::TVPower,
        key::Named::TVRadioService => NamedKey::TVRadioService,
        key::Named::TVSatellite => NamedKey::TVSatellite,
        key::Named::TVSatelliteBS => NamedKey::TVSatelliteBS,
        key::Named::TVSatelliteCS => NamedKey::TVSatelliteCS,
        key::Named::TVSatelliteToggle => NamedKey::TVSatelliteToggle,
        key::Named::TVTerrestrialAnalog => NamedKey::TVTerrestrialAnalog,
        key::Named::TVTerrestrialDigital => NamedKey::TVTerrestrialDigital,
        key::Named::TVTimer => NamedKey::TVTimer,
        key::Named::AVRInput => NamedKey::AVRInput,
        key::Named::AVRPower => NamedKey::AVRPower,
        key::Named::ColorF0Red => NamedKey::ColorF0Red,
        key::Named::ColorF1Green => NamedKey::ColorF1Green,
        key::Named::ColorF2Yellow => NamedKey::ColorF2Yellow,
        key::Named::ColorF3Blue => NamedKey::ColorF3Blue,
        key::Named::ColorF4Grey => NamedKey::ColorF4Grey,
        key::Named::ColorF5Brown => NamedKey::ColorF5Brown,
        key::Named::ClosedCaptionToggle => NamedKey::ClosedCaptionToggle,
        key::Named::Dimmer => NamedKey::Dimmer,
        key::Named::DisplaySwap => NamedKey::DisplaySwap,
        key::Named::DVR => NamedKey::DVR,
        key::Named::Exit => NamedKey::Exit,
        key::Named::FavoriteClear0 => NamedKey::FavoriteClear0,
        key::Named::FavoriteClear1 => NamedKey::FavoriteClear1,
        key::Named::FavoriteClear2 => NamedKey::FavoriteClear2,
        key::Named::FavoriteClear3 => NamedKey::FavoriteClear3,
        key::Named::FavoriteRecall0 => NamedKey::FavoriteRecall0,
        key::Named::FavoriteRecall1 => NamedKey::FavoriteRecall1,
        key::Named::FavoriteRecall2 => NamedKey::FavoriteRecall2,
        key::Named::FavoriteRecall3 => NamedKey::FavoriteRecall3,
        key::Named::FavoriteStore0 => NamedKey::FavoriteStore0,
        key::Named::FavoriteStore1 => NamedKey::FavoriteStore1,
        key::Named::FavoriteStore2 => NamedKey::FavoriteStore2,
        key::Named::FavoriteStore3 => NamedKey::FavoriteStore3,
        key::Named::Guide => NamedKey::Guide,
        key::Named::GuideNextDay => NamedKey::GuideNextDay,
        key::Named::GuidePreviousDay => NamedKey::GuidePreviousDay,
        key::Named::Info => NamedKey::Info,
        key::Named::InstantReplay => NamedKey::InstantReplay,
        key::Named::Link => NamedKey::Link,
        key::Named::ListProgram => NamedKey::ListProgram,
        key::Named::LiveContent => NamedKey::LiveContent,
        key::Named::Lock => NamedKey::Lock,
        key::Named::MediaApps => NamedKey::MediaApps,
        key::Named::MediaAudioTrack => NamedKey::MediaAudioTrack,
        key::Named::MediaLast => NamedKey::MediaLast,
        key::Named::MediaSkipBackward => NamedKey::MediaSkipBackward,
        key::Named::MediaSkipForward => NamedKey::MediaSkipForward,
        key::Named::MediaStepBackward => NamedKey::MediaStepBackward,
        key::Named::MediaStepForward => NamedKey::MediaStepForward,
        key::Named::MediaTopMenu => NamedKey::MediaTopMenu,
        key::Named::NavigateIn => NamedKey::NavigateIn,
        key::Named::NavigateNext => NamedKey::NavigateNext,
        key::Named::NavigateOut => NamedKey::NavigateOut,
        key::Named::NavigatePrevious => NamedKey::NavigatePrevious,
        key::Named::NextFavoriteChannel => NamedKey::NextFavoriteChannel,
        key::Named::NextUserProfile => NamedKey::NextUserProfile,
        key::Named::OnDemand => NamedKey::OnDemand,
        key::Named::Pairing => NamedKey::Pairing,
        key::Named::PinPDown => NamedKey::PinPDown,
        key::Named::PinPMove => NamedKey::PinPMove,
        key::Named::PinPToggle => NamedKey::PinPToggle,
        key::Named::PinPUp => NamedKey::PinPUp,
        key::Named::PlaySpeedDown => NamedKey::PlaySpeedDown,
        key::Named::PlaySpeedReset => NamedKey::PlaySpeedReset,
        key::Named::PlaySpeedUp => NamedKey::PlaySpeedUp,
        key::Named::RandomToggle => NamedKey::RandomToggle,
        key::Named::RcLowBattery => NamedKey::RcLowBattery,
        key::Named::RecordSpeedNext => NamedKey::RecordSpeedNext,
        key::Named::RfBypass => NamedKey::RfBypass,
        key::Named::ScanChannelsToggle => NamedKey::ScanChannelsToggle,
        key::Named::ScreenModeNext => NamedKey::ScreenModeNext,
        key::Named::Settings => NamedKey::Settings,
        key::Named::SplitScreenToggle => NamedKey::SplitScreenToggle,
        key::Named::STBInput => NamedKey::STBInput,
        key::Named::STBPower => NamedKey::STBPower,
        key::Named::Subtitle => NamedKey::Subtitle,
        key::Named::Teletext => NamedKey::Teletext,
        key::Named::VideoModeNext => NamedKey::VideoModeNext,
        key::Named::Wink => NamedKey::Wink,
        key::Named::ZoomToggle => NamedKey::ZoomToggle,
        key::Named::F1 => NamedKey::F1,
        key::Named::F2 => NamedKey::F2,
        key::Named::F3 => NamedKey::F3,
        key::Named::F4 => NamedKey::F4,
        key::Named::F5 => NamedKey::F5,
        key::Named::F6 => NamedKey::F6,
        key::Named::F7 => NamedKey::F7,
        key::Named::F8 => NamedKey::F8,
        key::Named::F9 => NamedKey::F9,
        key::Named::F10 => NamedKey::F10,
        key::Named::F11 => NamedKey::F11,
        key::Named::F12 => NamedKey::F12,
        key::Named::F13 => NamedKey::F13,
        key::Named::F14 => NamedKey::F14,
        key::Named::F15 => NamedKey::F15,
        key::Named::F16 => NamedKey::F16,
        key::Named::F17 => NamedKey::F17,
        key::Named::F18 => NamedKey::F18,
        key::Named::F19 => NamedKey::F19,
        key::Named::F20 => NamedKey::F20,
        key::Named::F21 => NamedKey::F21,
        key::Named::F22 => NamedKey::F22,
        key::Named::F23 => NamedKey::F23,
        key::Named::F24 => NamedKey::F24,
        key::Named::F25 => NamedKey::F25,
        key::Named::F26 => NamedKey::F26,
        key::Named::F27 => NamedKey::F27,
        key::Named::F28 => NamedKey::F28,
        key::Named::F29 => NamedKey::F29,
        key::Named::F30 => NamedKey::F30,
        key::Named::F31 => NamedKey::F31,
        key::Named::F32 => NamedKey::F32,
        key::Named::F33 => NamedKey::F33,
        key::Named::F34 => NamedKey::F34,
        key::Named::F35 => NamedKey::F35,
        #[allow(unreachable_patterns)]
        _ => NamedKey::Unidentified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(
        key: keyboard::Key,
        modified: keyboard::Key,
        code: key::Code,
        held: keyboard::Modifiers,
    ) -> keyboard::Event {
        keyboard::Event::KeyPressed {
            key,
            modified_key: modified,
            physical_key: key::Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers: held,
            text: None,
            repeat: false,
        }
    }

    fn release_of(event: &keyboard::Event) -> keyboard::Event {
        let keyboard::Event::KeyPressed {
            key,
            modified_key,
            physical_key,
            location,
            modifiers,
            ..
        } = event.clone()
        else {
            panic!("a press");
        };
        keyboard::Event::KeyReleased {
            key,
            modified_key,
            physical_key,
            location,
            modifiers,
        }
    }

    fn letter(text: &str, code: key::Code) -> keyboard::Event {
        let key = keyboard::Key::Character(text.into());
        press(key.clone(), key, code, keyboard::Modifiers::empty())
    }

    fn named(named: key::Named, code: key::Code, held: keyboard::Modifiers) -> keyboard::Event {
        let key = keyboard::Key::Named(named);
        press(key.clone(), key, code, held)
    }

    fn with(modifiers: &[keyboard::Modifiers]) -> keyboard::Modifiers {
        modifiers
            .iter()
            .fold(keyboard::Modifiers::empty(), |all, one| all | *one)
    }

    const NONE: keyboard::Modifiers = keyboard::Modifiers::empty();

    /// What the page is given for an event, with the person's settings as they are at first.
    fn decide(keys: &mut PageKeys, event: &keyboard::Event, escape_has_work: bool) -> Decision {
        let profile = Profile::new(&settings_window::context());
        let owner = Owner {
            profile: &profile,
            escape_has_work,
        };
        keys.decide(event, &owner, true)
    }

    fn delivered(decision: Decision) -> Option<(KeyboardEvent, bool)> {
        match decision {
            Decision::Deliver { event, activation } => Some((event, activation)),
            _ => None,
        }
    }

    /// Rule WN9 of `docs/design/ux/windows.md`: neither key of the windows reaches the page.
    #[test]
    fn the_keys_of_the_windows_are_not_the_pages() {
        let ctrl = keyboard::Modifiers::CTRL;
        for (typed, code, held) in [
            ("n", key::Code::KeyN, ctrl),
            (
                "w",
                key::Code::KeyW,
                with(&[ctrl, keyboard::Modifiers::SHIFT]),
            ),
        ] {
            let mut keys = PageKeys::default();
            let key = keyboard::Key::Character(typed.into());
            let event = press(key.clone(), key, code, held);
            assert!(delivered(decide(&mut keys, &event, false)).is_none());
            assert!(delivered(decide(&mut keys, &release_of(&event), false)).is_none());
        }
    }

    #[test]
    fn shift_is_given_round_a_press_only_to_a_page_that_does_not_have_it() {
        let mut keys = PageKeys::default();
        let [down, up] = keys.shift_round_a_press().expect("the page has no Shift");
        assert_eq!(down.event.state, KeyState::Down);
        assert_eq!(up.event.state, KeyState::Up);
        let shift = keyboard::Key::Named(keyboard::key::Named::Shift);
        let event = press(
            shift.clone(),
            shift,
            key::Code::ShiftRight,
            keyboard::Modifiers::SHIFT,
        );
        assert!(delivered(decide(&mut keys, &event, false)).is_some());
        assert!(keys.shift_round_a_press().is_none());
    }

    #[test]
    fn a_letter_goes_to_the_page_with_its_key_and_its_code_and_its_release_follows() {
        let mut keys = PageKeys::default();
        let event = letter("a", key::Code::KeyA);
        let (given, activation) = delivered(decide(&mut keys, &event, false)).expect("a press");
        assert!(activation);
        assert_eq!(given.event.state, KeyState::Down);
        assert_eq!(given.event.key, Key::Character("a".to_owned()));
        assert_eq!(given.event.code, Code::KeyA);
        assert!(!given.event.repeat);
        let (up, activation) =
            delivered(decide(&mut keys, &release_of(&event), false)).expect("a release");
        assert!(!activation);
        assert_eq!(up.event.state, KeyState::Up);
        assert_eq!(up.event.code, Code::KeyA);
        // A second release has no press behind it.
        assert!(matches!(
            decide(&mut keys, &release_of(&event), false),
            Decision::Ignore
        ));
    }

    #[test]
    fn a_capital_letter_is_the_key_with_the_modifiers_applied() {
        let mut keys = PageKeys::default();
        let event = press(
            keyboard::Key::Character("a".into()),
            keyboard::Key::Character("A".into()),
            key::Code::KeyA,
            keyboard::Modifiers::SHIFT,
        );
        let (given, _) = delivered(decide(&mut keys, &event, false)).expect("a press");
        assert_eq!(given.event.key, Key::Character("A".to_owned()));
        assert_eq!(given.event.modifiers, Modifiers::SHIFT);
    }

    #[test]
    fn space_is_a_space_and_enter_and_the_arrows_are_named() {
        let mut keys = PageKeys::default();
        let space = named(key::Named::Space, key::Code::Space, NONE);
        let (given, _) = delivered(decide(&mut keys, &space, false)).expect("space");
        assert_eq!(given.event.key, Key::Character(" ".to_owned()));
        assert_eq!(given.event.code, Code::Space);
        let enter = named(key::Named::Enter, key::Code::Enter, NONE);
        let (given, _) = delivered(decide(&mut keys, &enter, false)).expect("enter");
        assert_eq!(given.event.key, Key::Named(NamedKey::Enter));
        let left = named(key::Named::ArrowLeft, key::Code::ArrowLeft, NONE);
        let (given, _) = delivered(decide(&mut keys, &left, false)).expect("left");
        assert_eq!(given.event.key, Key::Named(NamedKey::ArrowLeft));
        assert_eq!(given.event.code, Code::ArrowLeft);
    }

    #[test]
    fn a_key_of_the_table_is_the_windows_and_so_is_its_release() {
        let ctrl = keyboard::Modifiers::CTRL;
        let alt = keyboard::Modifiers::ALT;
        let shift = keyboard::Modifiers::SHIFT;
        let own = [
            // Go to the address, two keys.
            press(
                keyboard::Key::Character("l".into()),
                keyboard::Key::Character("l".into()),
                key::Code::KeyL,
                ctrl,
            ),
            press(
                keyboard::Key::Character("d".into()),
                keyboard::Key::Character("d".into()),
                key::Code::KeyD,
                alt,
            ),
            // Back and Forward, Reload (two keys), the order of the keyboard, and Settings.
            named(key::Named::ArrowLeft, key::Code::ArrowLeft, alt),
            named(key::Named::ArrowRight, key::Code::ArrowRight, alt),
            named(key::Named::F5, key::Code::F5, NONE),
            press(
                keyboard::Key::Character("r".into()),
                keyboard::Key::Character("r".into()),
                key::Code::KeyR,
                ctrl,
            ),
            named(key::Named::Tab, key::Code::Tab, NONE),
            named(key::Named::Tab, key::Code::Tab, shift),
            named(key::Named::F6, key::Code::F6, NONE),
            press(
                keyboard::Key::Character(",".into()),
                keyboard::Key::Character(",".into()),
                key::Code::Comma,
                ctrl,
            ),
        ];
        let mut keys = PageKeys::default();
        for event in own {
            assert!(
                matches!(decide(&mut keys, &event, false), Decision::Kept),
                "{event:?} is the window's"
            );
            assert!(
                matches!(
                    decide(&mut keys, &release_of(&event), false),
                    Decision::Ignore
                ),
                "the release of {event:?} is not the page's"
            );
        }
    }

    #[test]
    fn a_key_goes_with_the_modifiers_of_its_row_and_no_others() {
        // Ctrl+Shift+L is not Ctrl+L (the table says so), so the page has it.
        let mut keys = PageKeys::default();
        let event = press(
            keyboard::Key::Character("l".into()),
            keyboard::Key::Character("L".into()),
            key::Code::KeyL,
            with(&[keyboard::Modifiers::CTRL, keyboard::Modifiers::SHIFT]),
        );
        assert!(delivered(decide(&mut keys, &event, false)).is_some());
        // F5 with Ctrl is not Reload either.
        let event = named(key::Named::F5, key::Code::F5, keyboard::Modifiers::CTRL);
        assert!(delivered(decide(&mut keys, &event, false)).is_some());
    }

    #[test]
    fn enter_and_space_are_the_pages_and_escape_is_unless_it_has_work() {
        let mut keys = PageKeys::default();
        let enter = named(key::Named::Enter, key::Code::Enter, NONE);
        let space = named(key::Named::Space, key::Code::Space, NONE);
        let escape = named(key::Named::Escape, key::Code::Escape, NONE);
        for work in [false, true] {
            assert!(delivered(decide(&mut keys, &enter, work)).is_some());
            assert!(delivered(decide(&mut keys, &space, work)).is_some());
        }
        // Escape is a key press that does not count (rule PG1), and is the page's...
        let (_, activation) = delivered(decide(&mut keys, &escape, false)).expect("escape");
        assert!(!activation);
        // ...unless it puts the address back.
        assert!(matches!(decide(&mut keys, &escape, true), Decision::Kept));
    }

    #[test]
    fn keys_that_the_person_gave_a_command_are_the_windows_and_the_old_ones_are_the_pages() {
        let mut profile = Profile::new(&settings_window::context());
        profile
            .keys
            .insert("navigation.reload".to_owned(), vec!["F9".to_owned()]);
        let owner = Owner {
            profile: &profile,
            escape_has_work: false,
        };
        let mut keys = PageKeys::default();
        let f9 = named(key::Named::F9, key::Code::F9, NONE);
        assert!(matches!(keys.decide(&f9, &owner, true), Decision::Kept));
        // F5 was Reload's and is not now: the page has it.
        let f5 = named(key::Named::F5, key::Code::F5, NONE);
        assert!(delivered(keys.decide(&f5, &owner, true)).is_some());
        // Ctrl+R was one of Reload's keys too, and the person did not list it.
        let ctrl_r = press(
            keyboard::Key::Character("r".into()),
            keyboard::Key::Character("r".into()),
            key::Code::KeyR,
            keyboard::Modifiers::CTRL,
        );
        assert!(delivered(keys.decide(&ctrl_r, &owner, true)).is_some());
    }

    #[test]
    fn nothing_is_given_to_the_page_while_the_keyboard_is_not_on_it() {
        let profile = Profile::new(&settings_window::context());
        let owner = Owner {
            profile: &profile,
            escape_has_work: false,
        };
        let mut keys = PageKeys::default();
        let event = letter("a", key::Code::KeyA);
        assert!(matches!(
            keys.decide(&event, &owner, false),
            Decision::Ignore
        ));
        // A key pressed on the page and released after the keyboard left is still released there.
        assert!(delivered(keys.decide(&event, &owner, true)).is_some());
        assert!(delivered(keys.decide(&release_of(&event), &owner, false)).is_some());
    }

    #[test]
    fn shift_ctrl_and_alt_on_their_own_and_escape_are_no_key_press_on_the_page() {
        use keyboard::key::Named;
        let key = |named: Named| keyboard::Key::Named(named);
        for pressed in [
            Named::Escape,
            Named::Shift,
            Named::Control,
            Named::Alt,
            Named::AltGraph,
            Named::Super,
            Named::CapsLock,
        ] {
            assert!(!counts_as_a_key_press(&key(pressed)), "{pressed:?}");
        }
        for pressed in [
            Named::Enter,
            Named::Space,
            Named::Backspace,
            Named::ArrowDown,
        ] {
            assert!(counts_as_a_key_press(&key(pressed)), "{pressed:?}");
        }
        assert!(counts_as_a_key_press(&keyboard::Key::Character("a".into())));
    }

    #[test]
    fn a_repeated_press_says_so_and_the_numpad_is_named() {
        let mut keys = PageKeys::default();
        let event = keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(key::Named::Enter),
            modified_key: keyboard::Key::Named(key::Named::Enter),
            physical_key: key::Physical::Code(key::Code::NumpadEnter),
            location: keyboard::Location::Numpad,
            modifiers: NONE,
            text: None,
            repeat: true,
        };
        let (given, _) = delivered(decide(&mut keys, &event, false)).expect("a press");
        assert!(given.event.repeat);
        assert_eq!(given.event.location, Location::Numpad);
        assert_eq!(given.event.code, Code::NumpadEnter);
    }

    #[test]
    fn text_from_an_input_method_is_passed_on_and_an_empty_composition_is_not() {
        assert!(ime_event(&input_method::Event::Opened).is_none());
        assert!(ime_event(&input_method::Event::Closed).is_none());
        assert!(ime_event(&input_method::Event::Preedit(String::new(), None)).is_none());
        assert!(matches!(
            ime_event(&input_method::Event::Preedit("にほ".to_owned(), Some(0..6))),
            Some(ImeEvent::Update(text, Some((0, 6)))) if text == "にほ"
        ));
        assert!(matches!(
            ime_event(&input_method::Event::Commit("日本".to_owned())),
            Some(ImeEvent::Commit(text)) if text == "日本"
        ));
    }
}
