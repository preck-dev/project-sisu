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
    /// The window's own dialog for `<input type=color>`, where the system has none.
    Colour,
}

/// The colours that the box for a colour field offers, beside any that is typed.
pub const SWATCHES: [(&str, [u8; 3]); 16] = [
    (strings::COLOUR_BLACK, [0x00, 0x00, 0x00]),
    (strings::COLOUR_GREY, [0x80, 0x80, 0x80]),
    (strings::COLOUR_SILVER, [0xc0, 0xc0, 0xc0]),
    (strings::COLOUR_WHITE, [0xff, 0xff, 0xff]),
    (strings::COLOUR_RED, [0xff, 0x00, 0x00]),
    (strings::COLOUR_ORANGE, [0xff, 0xa5, 0x00]),
    (strings::COLOUR_YELLOW, [0xff, 0xff, 0x00]),
    (strings::COLOUR_LIME, [0x00, 0xff, 0x00]),
    (strings::COLOUR_GREEN, [0x00, 0x80, 0x00]),
    (strings::COLOUR_TEAL, [0x00, 0x80, 0x80]),
    (strings::COLOUR_CYAN, [0x00, 0xff, 0xff]),
    (strings::COLOUR_BLUE, [0x00, 0x00, 0xff]),
    (strings::COLOUR_NAVY, [0x00, 0x00, 0x80]),
    (strings::COLOUR_PURPLE, [0x80, 0x00, 0x80]),
    (strings::COLOUR_PINK, [0xff, 0xc0, 0xcb]),
    (strings::COLOUR_BROWN, [0xa5, 0x2a, 0x2a]),
];

/// A colour as it is written in the box: `#rrggbb`.
pub fn colour_text([red, green, blue]: [u8; 3]) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// The colour that `#rrggbb` or `rrggbb` names.
pub fn colour_of(text: &str) -> Option<[u8; 3]> {
    let digits = text.trim();
    let digits = digits.strip_prefix('#').unwrap_or(digits);
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let [_, red, green, blue] = value.to_be_bytes();
    Some([red, green, blue])
}

/// The box for a colour field whose text field holds `value`.
pub fn colour_box(number: u64, value: &str) -> Shown {
    Shown {
        number,
        kind: Kind::Colour,
        heading: strings::COLOUR_HEADING.to_owned(),
        text: strings::COLOUR_TEXT.to_owned(),
        value: value.to_owned(),
        offer: false,
        ticked: false,
    }
}

/// A control of the box, in the order of Tab.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Stop {
    /// A colour of [`SWATCHES`], by its place there.
    Swatch(u8),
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
        let swatches = if self.kind == Kind::Colour {
            SWATCHES.len() as u8
        } else {
            0
        };
        (0..swatches)
            .map(Stop::Swatch)
            .chain(
                [
                    self.has_field().then_some(Stop::Field),
                    self.offer.then_some(Stop::Tick),
                    (self.kind != Kind::Alert).then_some(Stop::Cancel),
                    Some(Stop::Accept),
                ]
                .into_iter()
                .flatten(),
            )
            .collect()
    }

    /// Whether the box has a field that is typed in.
    pub fn has_field(&self) -> bool {
        matches!(self.kind, Kind::Prompt | Kind::Colour)
    }

    /// Whether OK can be pressed: a colour field is given a colour or nothing.
    pub fn can_accept(&self) -> bool {
        self.kind != Kind::Colour || colour_of(&self.value).is_some()
    }

    /// The control that has the keyboard when the box appears.
    pub fn first(&self) -> Stop {
        match self.kind {
            Kind::Prompt | Kind::Colour => Stop::Field,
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
                Stop::Swatch(at) => Pressed::Swatch(at),
                Stop::Field | Stop::Accept => Pressed::Answer(true),
            }),
            Key::Space => match stop {
                Stop::Field => None,
                Stop::Swatch(at) => Some(Pressed::Swatch(at)),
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
    /// A colour of [`SWATCHES`] is put in the field.
    Swatch(u8),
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
    let mut cleaned: String = plain(words).take(longest + 1).collect();
    if cleaned.chars().count() > longest {
        cleaned.pop();
        cleaned.push('\u{2026}');
    }
    cleaned
}

fn plain(words: &str) -> impl Iterator<Item = char> + '_ {
    words
        .chars()
        .filter(|character| !matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|character| match character {
            '\n' => '\n',
            other if other.is_control() => ' ',
            other => other,
        })
}

/// A page's default text as the field of a `prompt` shows it: cleaned as words are, and cut
/// with no mark, so that no mark is sent back.
pub fn field(default: &str) -> String {
    plain(default).take(LONGEST_VALUE).collect()
}

/// What a person puts in the field: as it is, as far as the field is long.
pub fn typed(value: &str) -> String {
    value.chars().take(LONGEST_VALUE).collect()
}

/// What the field's `value` changes of the page's default: `None` where the person changed
/// nothing, so that the default goes back as the page wrote it.
pub fn changed<'a>(value: &'a str, default: &str) -> Option<&'a str> {
    (value != field(default)).then_some(value)
}

/// What a site's boxes are counted by: the site of its origin, or the origin where it has none.
fn counted_as(origin: &str) -> String {
    crate::site::site_key(origin).unwrap_or_else(|| origin.to_owned())
}

/// What one tab remembers of the messages of the sites in it.
#[derive(Debug, Default)]
pub struct Record {
    shown: HashMap<String, u32>,
    stopped: HashSet<String>,
}

impl Record {
    /// A box of this origin's site is about to be shown: `None` if the person has stopped them,
    /// otherwise whether it offers to stop further ones, as all but the first do.
    pub fn admit(&mut self, origin: &str) -> Option<bool> {
        let site = counted_as(origin);
        if self.stopped.contains(&site) {
            return None;
        }
        let shown = self.shown.entry(site).or_default();
        *shown = shown.saturating_add(1);
        Some(*shown > 1)
    }

    pub fn stop(&mut self, origin: &str) {
        self.stopped.insert(counted_as(origin));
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
