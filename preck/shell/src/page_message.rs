// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page's `alert`, `confirm` and `prompt` (`docs/design/ux/page-messages.md`): what the box
//! says, what its keys do, and when a page is offered to be stopped. No window and no engine.

mod waiting;

use std::collections::{HashMap, HashSet};

pub use self::waiting::Tab;
use crate::commands::Key;
use crate::strings;

/// The longest message that is shown, in characters.
pub const LONGEST_TEXT: usize = 10_000;
/// The longest answer that a page can offer for a `prompt`, in characters.
pub const LONGEST_VALUE: usize = 2_000;
/// The longest name of a site in the heading, in characters.
const LONGEST_NAME: usize = 64;

/// Which of the three calls the box answers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Alert,
    Confirm,
    Prompt,
}

/// A control of the box, in the order of Tab.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Stop {
    Field,
    /// "Stop this page from showing more messages".
    Tick,
    Cancel,
    Accept,
}

/// The box as it is shown.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Shown {
    /// Which request this is: the answer names it.
    pub number: u64,
    pub kind: Kind,
    pub heading: String,
    pub text: String,
    /// What is in the field of a `prompt`.
    pub value: String,
    /// Whether the box offers to stop further ones.
    pub offer: bool,
    pub ticked: bool,
}

impl Shown {
    pub fn stops(&self) -> Vec<Stop> {
        [
            (self.kind == Kind::Prompt).then_some(Stop::Field),
            self.offer.then_some(Stop::Tick),
            (self.kind != Kind::Alert).then_some(Stop::Cancel),
            Some(Stop::Accept),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The control that has the keyboard when the box appears.
    pub fn first(&self) -> Stop {
        match self.kind {
            Kind::Prompt => Stop::Field,
            Kind::Alert | Kind::Confirm => Stop::Accept,
        }
    }

    /// What `key` does while the keyboard is on `stop`. `None` for a key that the box does not
    /// use: what is typed goes to the field, and the browser's keys stay the browser's.
    pub fn press(&self, stop: Stop, key: Key) -> Option<Pressed> {
        match key {
            Key::Escape => Some(Pressed::Answer(false)),
            Key::Enter => Some(match stop {
                Stop::Cancel => Pressed::Answer(false),
                Stop::Tick => Pressed::Tick,
                Stop::Field | Stop::Accept => Pressed::Answer(true),
            }),
            Key::Space => match stop {
                Stop::Field => None,
                Stop::Tick => Some(Pressed::Tick),
                Stop::Cancel => Some(Pressed::Answer(false)),
                Stop::Accept => Some(Pressed::Answer(true)),
            },
            _ => None,
        }
    }
}

/// What a key does in the box.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pressed {
    /// The box is answered: with OK, or with Cancel.
    Answer(bool),
    Tick,
}

/// The words over the message, which name the site by the origin of the document that asks. The
/// end of a long name is what stays, since that is where the site's own name is.
pub fn heading(origin: &str) -> String {
    let name = origin
        .split_once("://")
        .map(|(_, name)| name)
        .filter(|name| !name.is_empty());
    let Some(name) = name else {
        return strings::MESSAGE_FROM_PAGE.to_owned();
    };
    let length = name.chars().count();
    let name = if length > LONGEST_NAME {
        let end: String = name.chars().skip(length - LONGEST_NAME).collect();
        format!("\u{2026}{end}")
    } else {
        name.to_owned()
    };
    strings::settings::fill(strings::MESSAGE_FROM_SITE, &[("site", &name)])
}

/// A page's words as they are shown: no control characters but the line break, none that turn
/// the direction of the writing, and no longer than `longest`.
pub fn clean(words: &str, longest: usize) -> String {
    let mut cleaned: String = words
        .chars()
        .filter(|character| !matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|character| match character {
            '\n' => '\n',
            other if other.is_control() => ' ',
            other => other,
        })
        .take(longest + 1)
        .collect();
    if cleaned.chars().count() > longest {
        cleaned.pop();
        cleaned.push('\u{2026}');
    }
    cleaned
}

/// What one tab remembers of the messages of the sites in it.
#[derive(Debug, Default)]
pub struct Record {
    shown: HashMap<String, u32>,
    stopped: HashSet<String>,
}

impl Record {
    /// A box of this origin is about to be shown: `None` if the person has stopped them,
    /// otherwise whether it offers to stop further ones, as all but the first do.
    pub fn admit(&mut self, origin: &str) -> Option<bool> {
        if self.stopped.contains(origin) {
            return None;
        }
        let shown = self.shown.entry(origin.to_owned()).or_default();
        *shown = shown.saturating_add(1);
        Some(*shown > 1)
    }

    pub fn stop(&mut self, origin: &str) {
        self.stopped.insert(origin.to_owned());
    }

    /// The person loads or reloads: every site begins again.
    pub fn forget(&mut self) {
        self.shown.clear();
        self.stopped.clear();
    }
}

#[cfg(test)]
#[path = "page_message/tests.rs"]
mod tests;
