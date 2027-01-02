// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a person does with the tiles on the new tab page (issue #2662): "Add a site" and its
//! form, the menu of a tile, "Undo" and dragging. Plain data and rules, with no window in it.

use super::{MAX_PINNED, Refused, Removal, Sites, Tile};

/// An entry of the menu of a tile.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Entry {
    Pin,
    Change,
    MoveLeft,
    MoveRight,
    Remove,
    Close,
}

/// Something of the row of tiles that the pointer presses and the keyboard stops at.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    /// The tile with this number.
    Tile(usize),
    Add,
    Entry(Entry),
    /// The two fields of the form.
    Name,
    Address,
    Save,
    Cancel,
    Undo,
}

impl Control {
    pub fn is_field(self) -> bool {
        matches!(self, Control::Name | Control::Address)
    }
}

/// What is open under the tiles.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Panel {
    /// The menu of the tile with this address.
    Menu { address: String },
    /// The form: of the pinned site with the address `of`, or of a new one.
    Form {
        of: Option<String>,
        name: String,
        address: String,
        problem: Option<Refused>,
    },
}

#[derive(Clone, Debug, Default)]
pub struct Edit {
    pub panel: Option<Panel>,
    /// The name of the tile that was removed last, and what "Undo" puts back.
    pub removed: Option<(String, Removal)>,
    /// The tile that the pointer is held down on.
    pub dragged: Option<usize>,
    /// The tile under the pointer.
    pub hovered: Option<usize>,
}

/// The tile with this address.
fn tile_of<'a>(tiles: &'a [Tile], address: &str) -> Option<&'a Tile> {
    tiles.iter().find(|tile| tile.address == address)
}

impl Edit {
    /// The entries of the open menu.
    pub fn entries(&self, sites: &Sites, tiles: &[Tile]) -> Vec<Entry> {
        let Some(Panel::Menu { address }) = &self.panel else {
            return Vec::new();
        };
        let Some(tile) = tile_of(tiles, address) else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        match sites.place_of(address).filter(|_| tile.pinned) {
            Some(place) => {
                entries.push(Entry::Change);
                if place > 0 {
                    entries.push(Entry::MoveLeft);
                }
                if place + 1 < sites.pinned().len() {
                    entries.push(Entry::MoveRight);
                }
            },
            None => {
                if sites.pinned().len() < MAX_PINNED {
                    entries.push(Entry::Pin);
                }
            },
        }
        entries.extend([Entry::Remove, Entry::Close]);
        entries
    }

    /// The controls of the row and what is under it, in the order of Tab. While the menu or the
    /// form is open they are its own and nothing else.
    pub fn controls(&self, sites: &Sites, tiles: &[Tile]) -> Vec<Control> {
        match &self.panel {
            Some(Panel::Menu { .. }) => self
                .entries(sites, tiles)
                .into_iter()
                .map(Control::Entry)
                .collect(),
            Some(Panel::Form { .. }) => vec![
                Control::Name,
                Control::Address,
                Control::Save,
                Control::Cancel,
            ],
            None => {
                let mut controls: Vec<Control> = (0..tiles.len()).map(Control::Tile).collect();
                if sites.pinned().len() < MAX_PINNED {
                    controls.push(Control::Add);
                }
                if self.removed.is_some() {
                    controls.push(Control::Undo);
                }
                controls
            },
        }
    }

    pub fn open_menu(&mut self, tile: &Tile) {
        self.panel = Some(Panel::Menu {
            address: tile.address.clone(),
        });
    }

    pub fn open_new(&mut self) {
        self.panel = Some(Panel::Form {
            of: None,
            name: String::new(),
            address: String::new(),
            problem: None,
        });
    }

    /// Does what an entry of the menu says. The menu closes, or gives way to the form.
    pub fn choose(&mut self, entry: Entry, sites: &mut Sites, tiles: &[Tile]) {
        let Some(Panel::Menu { address }) = self.panel.take() else {
            return;
        };
        let Some(tile) = tile_of(tiles, &address) else {
            return;
        };
        let place = sites.place_of(&address);
        match (entry, place) {
            (Entry::Pin, _) => {
                if sites.pin(&tile.name, &address).is_ok() {
                    self.removed = None;
                }
            },
            (Entry::Change, Some(_)) => {
                self.panel = Some(Panel::Form {
                    of: Some(address.clone()),
                    name: tile.name.clone(),
                    address,
                    problem: None,
                });
            },
            (Entry::MoveLeft, Some(place)) => {
                sites.move_pin(place, place.saturating_sub(1));
            },
            (Entry::MoveRight, Some(place)) => {
                sites.move_pin(place, place + 1);
            },
            (Entry::Remove, _) => {
                self.removed = Some((tile.name.clone(), sites.remove(&address)));
            },
            (Entry::Change | Entry::MoveLeft | Entry::MoveRight, None) | (Entry::Close, _) => {},
        }
    }

    /// Saves the form, with the address as `complete` reads what was typed. It stays open, and
    /// says why, when the site cannot be pinned.
    pub fn save(&mut self, sites: &mut Sites, complete: impl FnOnce(&str) -> Option<String>) {
        let Some(Panel::Form {
            of,
            name,
            address,
            problem,
        }) = &mut self.panel
        else {
            return;
        };
        let result = match complete(address) {
            None => Err(Refused::Address),
            Some(address) => match of.as_deref().and_then(|of| sites.place_of(of)) {
                Some(place) => sites.change(place, name, &address),
                None => sites.pin(name, &address),
            },
        };
        match result {
            Ok(()) => {
                self.panel = None;
                self.removed = None;
            },
            Err(refused) => *problem = Some(refused),
        }
    }

    pub fn undo(&mut self, sites: &mut Sites) {
        if let Some((_, removal)) = self.removed.take() {
            sites.undo(removal);
        }
    }

    /// The pointer let go over the tile `to`. Returns whether that was a press of the tile; a
    /// drag from one pinned tile to another moves it.
    pub fn release(&mut self, to: usize, sites: &mut Sites) -> bool {
        let Some(from) = self.dragged.take() else {
            return false;
        };
        if from == to {
            return true;
        }
        let pinned = sites.pinned().len();
        if from < pinned && to < pinned {
            sites.move_pin(from, to);
        }
        false
    }
}

/// What the pointer and the two fields of the row say to the window.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Said {
    /// A button of the row or of what is under it.
    Press(Control),
    /// The pointer went down on the tile with this number, let go on it, came over it, left it,
    /// or asked for its menu.
    Down(usize),
    Up(usize),
    Over(usize),
    Left(usize),
    Menu(usize),
    /// The pointer let go anywhere on the page.
    Dropped,
    Name(String),
    Address(String),
}
