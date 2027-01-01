// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The drop-down list of a page's `<select>` as data (`docs/design/ux/select.md`): its rows,
//! what the keys and the pointer do in it, and where it stands.
//!
//! The window draws what is here and the accessibility tree is made from the same. Nothing here
//! knows about Iced or the engine.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crate::commands::Key;

/// How many characters of a page's words a row keeps. A row shows one line.
const LABEL_LIMIT: usize = 500;
/// How long after a letter the next one still belongs to the same word.
const TYPING_PAUSE: Duration = Duration::from_secs(1);
/// How many entries Page Up and Page Down go.
const PAGE_STEP: usize = 10;

/// An option as the page gives it: its words, and whether it cannot be chosen.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Choice {
    pub label: String,
    pub disabled: bool,
}

/// Options that stand together. The group's words are `None` for options of no group.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Group {
    pub label: Option<String>,
    pub options: Vec<Choice>,
}

/// A line of the list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Row {
    /// The words of a group, over its options. It cannot be chosen.
    Heading(String),
    Option {
        /// The place among all options, which is what the engine is answered with.
        index: usize,
        label: String,
        enabled: bool,
        grouped: bool,
    },
}

/// What a key or a press leads to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// The list stays open.
    Stay,
    /// The list closes and these options are the chosen ones.
    Choose(Vec<usize>),
    /// The list closes and the page's choice stays as it was.
    Cancel,
}

/// The marked options as a list of `options` entries holds them: each once, and none past the
/// last. The page's process names them, so they are not taken as they stand.
fn held(marked: &[usize], options: usize) -> BTreeSet<usize> {
    marked.iter().copied().filter(|at| *at < options).collect()
}

/// Whether choosing `chosen` changes what a list of `options` entries showed as marked, when the
/// page's process had named `marked`.
pub fn changes(marked: &[usize], chosen: &[usize], options: usize) -> bool {
    held(marked, options) != held(chosen, options)
}

/// The open list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct List {
    pub rows: Vec<Row>,
    pub multiple: bool,
    /// Whether it is the menu of the right mouse button (`page_menu.rs`) and no list of a
    /// `<select>`: its entries do things and are not marked.
    pub menu: bool,
    /// The options that have a line over them.
    pub rules: BTreeSet<usize>,
    pub chosen: BTreeSet<usize>,
    /// The option that the arrow keys are on.
    pub current: Option<usize>,
    typed: String,
    typed_at: Option<Instant>,
}

/// What a page says, as one line of a limited length.
fn line(words: &str) -> String {
    words
        .chars()
        .take(LABEL_LIMIT)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

impl List {
    pub fn new(groups: &[Group], selected: &[usize], multiple: bool) -> List {
        let mut rows = Vec::new();
        let mut index = 0;
        for group in groups {
            if let Some(label) = &group.label {
                rows.push(Row::Heading(line(label)));
            }
            for choice in &group.options {
                rows.push(Row::Option {
                    index,
                    label: line(&choice.label),
                    enabled: !choice.disabled,
                    grouped: group.label.is_some(),
                });
                index += 1;
            }
        }
        let chosen = held(selected, index);
        let mut list = List {
            rows,
            multiple,
            menu: false,
            rules: BTreeSet::new(),
            chosen,
            current: None,
            typed: String::new(),
            typed_at: None,
        };
        let enabled = list.enabled();
        list.current = enabled
            .iter()
            .find(|at| list.chosen.contains(at))
            .or_else(|| enabled.first())
            .copied();
        list
    }

    /// The menu of these entries, with the keyboard on the first that can be chosen.
    pub fn of_menu(entries: &[crate::page_menu::Entry]) -> List {
        let group = Group {
            label: None,
            options: entries
                .iter()
                .map(|entry| Choice {
                    label: entry.label.clone(),
                    disabled: !entry.enabled,
                })
                .collect(),
        };
        let mut list = List::new(&[group], &[], false);
        list.menu = true;
        list.rules = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.starts_section)
            .map(|(at, _)| at)
            .collect();
        list
    }

    /// The options that can be chosen, in order.
    pub fn enabled(&self) -> Vec<usize> {
        self.rows
            .iter()
            .filter_map(|row| match row {
                Row::Option {
                    index,
                    enabled: true,
                    ..
                } => Some(*index),
                _ => None,
            })
            .collect()
    }

    /// The row that an option stands in.
    pub fn row_of(&self, option: usize) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| matches!(row, Row::Option { index, .. } if *index == option))
    }

    /// What closing the list without Escape and without a choice does: a list of several
    /// keeps what was marked, a list of one stays as it was.
    pub fn leave(&self) -> Outcome {
        if self.multiple {
            Outcome::Choose(self.chosen.iter().copied().collect())
        } else {
            Outcome::Cancel
        }
    }

    /// Enter or Tab: the list of one takes the entry that the keys are on.
    fn accept(&self) -> Outcome {
        match self.current {
            _ if self.multiple => self.leave(),
            Some(current) => Outcome::Choose(vec![current]),
            None => Outcome::Cancel,
        }
    }

    /// A press on an option.
    pub fn press(&mut self, option: usize) -> Outcome {
        if !self.enabled().contains(&option) {
            return Outcome::Stay;
        }
        self.current = Some(option);
        if !self.multiple {
            return Outcome::Choose(vec![option]);
        }
        if !self.chosen.remove(&option) {
            self.chosen.insert(option);
        }
        Outcome::Stay
    }

    /// A key that is pressed with no Ctrl and no Alt. `None` for one that means nothing here.
    pub fn key(&mut self, key: Key, now: Instant) -> Option<Outcome> {
        let typing = self
            .typed_at
            .is_some_and(|at| now.saturating_duration_since(at) < TYPING_PAUSE);
        match key {
            Key::Char(letter) => {
                self.type_letter(letter, typing, now);
                return Some(Outcome::Stay);
            },
            // A space in the middle of a word is a letter of it.
            Key::Space if typing && !self.typed.is_empty() => {
                self.type_letter(' ', typing, now);
                return Some(Outcome::Stay);
            },
            _ => {},
        }
        self.typed_at = None;
        match key {
            Key::Up | Key::Left => self.step(|at, _| at.saturating_sub(1)),
            Key::Down | Key::Right => self.step(|at, last| (at + 1).min(last)),
            Key::Home => self.step(|_, _| 0),
            Key::End => self.step(|_, last| last),
            Key::PageUp => self.step(|at, _| at.saturating_sub(PAGE_STEP)),
            Key::PageDown => self.step(|at, last| (at + PAGE_STEP).min(last)),
            Key::Space if self.multiple => {
                if let Some(current) = self.current {
                    self.press(current);
                }
            },
            // Tab leaves a menu, it does not press what the keys are on.
            Key::Tab if self.menu => return Some(Outcome::Cancel),
            Key::Space | Key::Enter | Key::Tab => return Some(self.accept()),
            Key::Escape => return Some(Outcome::Cancel),
            _ => return None,
        }
        Some(Outcome::Stay)
    }

    /// Moves among the options that can be chosen, from the place of the current one.
    fn step(&mut self, to: impl Fn(usize, usize) -> usize) {
        let enabled = self.enabled();
        let Some(last) = enabled.len().checked_sub(1) else {
            return;
        };
        let at = enabled
            .iter()
            .position(|option| Some(*option) == self.current)
            .unwrap_or(0);
        self.current = Some(enabled[to(at, last)]);
    }

    /// Goes to the next option whose words begin with what was typed. One letter typed again
    /// and again goes through the options that begin with it.
    fn type_letter(&mut self, letter: char, typing: bool, now: Instant) {
        if !typing {
            self.typed.clear();
        }
        self.typed_at = Some(now);
        self.typed.extend(letter.to_lowercase());
        let first = self.typed.chars().next();
        let repeated = self.typed.chars().all(|c| Some(c) == first);
        let wanted: String = if repeated {
            first.into_iter().collect()
        } else {
            self.typed.clone()
        };
        // One walk over the rows: a page may give very many, and this runs on the window's
        // thread.
        let entries: Vec<(usize, &str)> = self
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Option {
                    index,
                    label,
                    enabled: true,
                    ..
                } => Some((*index, label.as_str())),
                _ => None,
            })
            .collect();
        let at = entries
            .iter()
            .position(|(option, _)| Some(*option) == self.current)
            .unwrap_or(0);
        // A new letter starts after the current entry; a longer word may stay on it.
        let start = if repeated { at + 1 } else { at };
        let found = (0..entries.len())
            .map(|by| entries[(start + by) % entries.len()])
            .find(|(_, label)| label.trim_start().to_lowercase().starts_with(&wanted))
            .map(|(option, _)| option);
        if found.is_some() {
            self.current = found;
        }
    }
}

/// A rectangle in the window's pixels, from the top left corner of the page area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The measures that a place is worked out with.
#[derive(Clone, Copy, Debug)]
pub struct Measures {
    pub area_width: f32,
    pub area_height: f32,
    /// What stays free between the list and the edges of the page area, so that the list never
    /// joins the toolbar.
    pub margin: f32,
    pub narrowest: f32,
    /// The width at which the longest entry is whole.
    pub wanted: f32,
    /// The least height that is worth opening a list at one side of its control.
    pub least_height: f32,
}

/// Where a list of `height` stands whose control is `anchor`: under it, over it where there is
/// more room, and never outside the page area.
pub fn place(anchor: Place, height: f32, measures: Measures) -> Place {
    let Measures {
        area_width,
        area_height,
        margin,
        narrowest,
        wanted,
        least_height,
    } = measures;
    let room_across = (area_width - 2.0 * margin).max(0.0);
    let width = anchor.width.max(narrowest).max(wanted).min(room_across);
    let x = anchor.x.min(area_width - margin - width).max(margin);
    let bottom = area_height - margin;
    let below = (bottom - (anchor.y + anchor.height).max(margin)).max(0.0);
    let above = (anchor.y.min(bottom) - margin).max(0.0);
    let under = |height: f32| Place {
        x,
        y: (anchor.y + anchor.height).max(margin),
        width,
        height,
    };
    let over = |height: f32| Place {
        x,
        y: anchor.y.min(bottom) - height,
        width,
        height,
    };
    if height <= below {
        under(height)
    } else if height <= above {
        over(height)
    } else if below.max(above) >= least_height.min(height) {
        if below >= above {
            under(below)
        } else {
            over(above)
        }
    } else {
        // No side has room for a few rows: the list lies over its control.
        let height = height.min((area_height - 2.0 * margin).max(0.0));
        Place {
            x,
            y: margin,
            width,
            height,
        }
    }
}

#[cfg(test)]
mod tests;
