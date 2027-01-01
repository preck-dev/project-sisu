// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The sites on the new tab page (issue #2662): the ones the person pinned, the ones visited
//! often, and what a tile shows. Plain data and rules: nothing here reads the clock or the
//! engine, and nothing asks for anything from anywhere. The two files in the profile are
//! [`store`], the kept icons [`icons`].

pub mod edit;
pub mod icons;
pub mod kept;
pub mod store;

use std::collections::{BTreeMap, BTreeSet};

use icons::Icons;
use url::Url;

use crate::bookmarks::model::can_keep;
use crate::history::model::{History, site_of};
use crate::site_icon::SiteIcon;

/// The most sites that can be pinned.
pub const MAX_PINNED: usize = 12;
/// Sites visited often fill the row up to this many tiles, the pinned ones counted.
pub const ROW: usize = 8;
/// The most removed sites that are remembered; the one removed longest ago goes first.
pub const MAX_REMOVED: usize = 500;
/// The longest name of a tile, in characters.
pub const MAX_NAME: usize = 200;
/// The longest address that is pinned, in bytes.
pub const MAX_ADDRESS: usize = 2048;

/// What a visit counts for by its age in days: newer visits count more.
const WEIGHTS: [(u64, u64); 3] = [(4, 100), (14, 70), (31, 50)];
/// What an older one counts for.
const OLD_WEIGHT: u64 = 30;

/// The colours under a first letter, each with a contrast of at least 4.5 to 1 against white.
const COLOURS: [[u8; 3]; 7] = [
    [0x24, 0x29, 0x2f],
    [0xb0, 0x2a, 0x24],
    [0x9c, 0x4a, 0x2e],
    [0x2a, 0x63, 0xb8],
    [0x24, 0x6b, 0x4f],
    [0x33, 0x5f, 0x8f],
    [0x6a, 0x4c, 0xa0],
];

/// One tile of the row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tile {
    /// The text under the tile.
    pub name: String,
    /// What a press opens.
    pub address: String,
    /// Whether the person pinned it; otherwise it is one visited often.
    pub pinned: bool,
    /// The site's own icon. `None`: [`Tile::letter`] on [`Tile::colour`] is drawn.
    pub icon: Option<SiteIcon>,
}

impl Tile {
    /// The first letter or digit of the name, as a capital.
    pub fn letter(&self) -> char {
        self.name
            .chars()
            .find(|c| c.is_alphanumeric())
            .and_then(|c| c.to_uppercase().next())
            .unwrap_or('?')
    }

    /// The colour under the letter: the same for a site every time.
    pub fn colour(&self) -> [u8; 3] {
        let site = site_of(&self.address);
        let text = if site.is_empty() {
            &self.address
        } else {
            &site
        };
        let sum = text.bytes().fold(0_usize, |sum, byte| {
            sum.wrapping_mul(31) + usize::from(byte)
        });
        COLOURS[sum % COLOURS.len()]
    }
}

/// A site the person pinned.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pin {
    pub name: String,
    pub address: String,
}

/// Why a site was not pinned or changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refused {
    /// [`MAX_PINNED`] are pinned.
    Full,
    /// Not an address of the web or of a file, or longer than [`MAX_ADDRESS`].
    Address,
    /// This address is pinned already.
    Twice,
}

/// What [`Sites::remove`] took, so that "Undo" can put it back.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Removal {
    /// The pin that went, with its place.
    pin: Option<(usize, Pin)>,
    /// The site that was added to the removed ones, if it was not among them.
    site: Option<String>,
}

/// What is kept about the tiles: the pinned sites and the removed ones. The sites visited often
/// are not kept: they are read from the history each time.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Sites {
    pub(crate) pinned: Vec<Pin>,
    /// The sites that a person removed, the one removed longest ago first.
    pub(crate) removed: Vec<String>,
}

/// An address as it is pinned: without a user name or a password.
fn pinned_form(address: &str) -> Result<String, Refused> {
    if address.len() > MAX_ADDRESS || !can_keep(address) {
        return Err(Refused::Address);
    }
    let mut url = Url::parse(address.trim()).map_err(|_| Refused::Address)?;
    let _ = url.set_username("");
    let _ = url.set_password(None);
    let address = url.to_string();
    if address.len() > MAX_ADDRESS {
        return Err(Refused::Address);
    }
    Ok(address)
}

/// The name of a pin: the words given, or the site's name when none are.
fn name_of(name: &str, address: &str) -> String {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = if name.is_empty() {
        Some(site_of(address))
            .filter(|site| !site.is_empty())
            .unwrap_or_else(|| crate::address::page_name(address))
    } else {
        name
    };
    name.chars().take(MAX_NAME).collect()
}

impl Sites {
    pub fn pinned(&self) -> &[Pin] {
        &self.pinned
    }

    /// The place of the pin with this address.
    pub fn place_of(&self, address: &str) -> Option<usize> {
        let address = pinned_form(address).ok()?;
        self.pinned.iter().position(|pin| pin.address == address)
    }

    /// Pins a site, after those that are pinned. A removed site that is pinned is no longer
    /// removed: the person asked for it.
    pub fn pin(&mut self, name: &str, address: &str) -> Result<(), Refused> {
        let address = pinned_form(address)?;
        if self.pinned.iter().any(|pin| pin.address == address) {
            return Err(Refused::Twice);
        }
        if self.pinned.len() >= MAX_PINNED {
            return Err(Refused::Full);
        }
        let site = site_of(&address);
        self.removed.retain(|removed| *removed != site);
        self.pinned.push(Pin {
            name: name_of(name, &address),
            address,
        });
        Ok(())
    }

    /// Changes the name and the address of the pin in this place.
    pub fn change(&mut self, place: usize, name: &str, address: &str) -> Result<(), Refused> {
        let address = pinned_form(address)?;
        if self
            .pinned
            .iter()
            .enumerate()
            .any(|(at, pin)| at != place && pin.address == address)
        {
            return Err(Refused::Twice);
        }
        let site = site_of(&address);
        let Some(pin) = self.pinned.get_mut(place) else {
            return Err(Refused::Address);
        };
        *pin = Pin {
            name: name_of(name, &address),
            address,
        };
        self.removed.retain(|removed| *removed != site);
        Ok(())
    }

    /// Moves a pin to another place; a place past the end is the last one. Returns whether
    /// anything moved.
    pub fn move_pin(&mut self, from: usize, to: usize) -> bool {
        if from >= self.pinned.len() {
            return false;
        }
        let to = to.min(self.pinned.len() - 1);
        if from == to {
            return false;
        }
        let pin = self.pinned.remove(from);
        self.pinned.insert(to, pin);
        true
    }

    /// Removes the tile at this address, pinned or visited often: its site does not come back
    /// by itself.
    pub fn remove(&mut self, address: &str) -> Removal {
        let pin = self
            .place_of(address)
            .map(|place| (place, self.pinned.remove(place)));
        let site = Some(site_of(address)).filter(|site| {
            !site.is_empty() &&
                !self.removed.contains(site) &&
                // Another pin of the site stands for it still.
                !self.pinned.iter().any(|pin| site_of(&pin.address) == *site)
        });
        if let Some(site) = &site {
            self.removed.push(site.clone());
            let extra = self.removed.len().saturating_sub(MAX_REMOVED);
            self.removed.drain(..extra);
        }
        Removal { pin, site }
    }

    /// Puts back what [`Sites::remove`] took.
    pub fn undo(&mut self, removal: Removal) {
        if let Some(site) = removal.site {
            self.removed.retain(|removed| *removed != site);
        }
        if let Some((place, pin)) = removal.pin &&
            self.pinned.len() < MAX_PINNED &&
            !self.pinned.iter().any(|other| other.address == pin.address)
        {
            self.pinned.insert(place.min(self.pinned.len()), pin);
        }
    }

    /// "Clear browsing data" with the history: the removed list goes; pinned sites stay.
    pub fn clear_removed(&mut self) {
        self.removed.clear();
    }

    /// The tiles, in the order drawn: the pinned ones, then, up to [`ROW`] in all, the sites
    /// visited often. `history` is `None` when no site visited often is to be shown (the switch
    /// is off, or the history is).
    pub fn tiles(&self, history: Option<&History>, icons: &Icons, now: u64) -> Vec<Tile> {
        let mut tiles: Vec<Tile> = self
            .pinned
            .iter()
            .map(|pin| Tile {
                name: pin.name.clone(),
                address: pin.address.clone(),
                pinned: true,
                icon: icons.get(&site_of(&pin.address)),
            })
            .collect();
        let Some(history) = history else {
            return tiles;
        };
        let left = ROW.saturating_sub(tiles.len());
        if left == 0 {
            return tiles;
        }
        let taken: BTreeSet<String> = self
            .pinned
            .iter()
            .map(|pin| site_of(&pin.address))
            .chain(self.removed.iter().cloned())
            .collect();
        tiles.extend(
            often(history, &taken, now)
                .into_iter()
                .take(left)
                .map(|(site, address)| Tile {
                    icon: icons.get(&site),
                    name: site,
                    address,
                    pinned: false,
                }),
        );
        tiles
    }
}

/// The sites of the web in the history, the one visited most first, each with the address of
/// its front page (as its most visited page is reached: scheme, host and port).
fn often(history: &History, without: &BTreeSet<String>, now: u64) -> Vec<(String, String)> {
    struct Site {
        score: u64,
        last: u64,
        best: u64,
        front: String,
    }
    let mut sites: BTreeMap<String, Site> = BTreeMap::new();
    for entry in &history.entries {
        let Ok(url) = Url::parse(&entry.url) else {
            continue;
        };
        if !matches!(url.scheme(), "http" | "https") {
            continue;
        }
        let name = entry.site();
        if name.is_empty() || without.contains(&name) {
            continue;
        }
        let score: u64 = entry
            .visits
            .iter()
            .map(|visit| {
                let days = now.saturating_sub(*visit) / (24 * 60 * 60);
                WEIGHTS
                    .iter()
                    .find(|(up_to, _)| days <= *up_to)
                    .map_or(OLD_WEIGHT, |(_, weight)| *weight)
            })
            .sum();
        let site = sites.entry(name).or_insert(Site {
            score: 0,
            last: 0,
            best: 0,
            front: String::new(),
        });
        site.score += score;
        site.last = site.last.max(entry.last());
        if score > site.best {
            site.best = score;
            site.front = format!("{}/", url.origin().ascii_serialization());
        }
    }
    let mut sites: Vec<(String, Site)> = sites.into_iter().collect();
    sites.sort_by(|(a_name, a), (b_name, b)| {
        (b.score, b.last)
            .cmp(&(a.score, a.last))
            .then_with(|| a_name.cmp(b_name))
    });
    sites
        .into_iter()
        .map(|(name, site)| (name, site.front))
        .collect()
}

#[cfg(test)]
mod tests;
