// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The question before the last private window closes while a file is still downloading (rule
//! PV5 of `docs/design/ux/windows.md`): its two answers and what the keys do while it is open.
//! It holds the keyboard until it is answered, and the answer that keeps the window is the one
//! that has it first.

use crate::commands::Key;

/// The answers, in the order of Tab.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Stop {
    #[default]
    Keep,
    Cancel,
}

/// What a key does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pressed {
    /// The question stays, with the keyboard here.
    Stay(Stop),
    /// The question is answered.
    Answer(Stop),
}

/// What `key` does while the keyboard is on `stop`. Escape keeps the window.
pub fn press(stop: Stop, key: Key) -> Pressed {
    let other = match stop {
        Stop::Keep => Stop::Cancel,
        Stop::Cancel => Stop::Keep,
    };
    match key {
        Key::Tab | Key::Left | Key::Right | Key::Up | Key::Down => Pressed::Stay(other),
        Key::Enter | Key::Space => Pressed::Answer(stop),
        Key::Escape => Pressed::Answer(Stop::Keep),
        _ => Pressed::Stay(stop),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_at_once_keeps_the_window_and_so_does_escape() {
        assert_eq!(
            press(Stop::default(), Key::Enter),
            Pressed::Answer(Stop::Keep)
        );
        assert_eq!(
            press(Stop::Cancel, Key::Escape),
            Pressed::Answer(Stop::Keep)
        );
        assert_eq!(press(Stop::Keep, Key::Tab), Pressed::Stay(Stop::Cancel));
        assert_eq!(press(Stop::Cancel, Key::Tab), Pressed::Stay(Stop::Keep));
        assert_eq!(
            press(Stop::Cancel, Key::Space),
            Pressed::Answer(Stop::Cancel)
        );
        assert_eq!(
            press(Stop::Cancel, Key::Char('w')),
            Pressed::Stay(Stop::Cancel)
        );
    }
}
