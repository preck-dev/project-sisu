// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The icons of the tiles: the one that a site's page showed when it was visited, by site.
//! Nothing is ever fetched for a tile. A page chooses the picture, so only a [`SiteIcon`] (made
//! small and checked) is taken, and there are at most [`MAX_ICONS`] with [`MAX_BYTES`] of
//! pixels. The icon of a site goes with its history.

use std::collections::{BTreeMap, BTreeSet};

use crate::site_icon::{SIDE, SiteIcon};

/// The most icons that are kept.
pub const MAX_ICONS: usize = 200;
/// The most bytes of pixels that are kept.
pub const MAX_BYTES: usize = 512 * 1024;
/// The longest name of a site that an icon is kept for, in bytes (a host is at most 253).
const MAX_SITE: usize = 253;

/// The first bytes of the file, with the version of its form.
const MAGIC: &[u8] = b"preck-site-icons 1\n";

/// The longest file that is read.
pub const MAX_FILE: usize = MAGIC.len() + MAX_BYTES + MAX_ICONS * (2 + MAX_SITE + 8 + 2);

/// The kept icons. With each, when its site was last seen with it: the oldest goes first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Icons {
    icons: BTreeMap<String, (SiteIcon, u64)>,
}

impl Icons {
    pub fn len(&self) -> usize {
        self.icons.len()
    }

    pub fn is_empty(&self) -> bool {
        self.icons.is_empty()
    }

    /// The bytes of the pixels that are kept.
    pub fn bytes(&self) -> usize {
        self.icons.values().map(|(icon, _)| icon.0.rgba.len()).sum()
    }

    pub fn get(&self, site: &str) -> Option<SiteIcon> {
        self.icons.get(site).map(|(icon, _)| icon.clone())
    }

    /// Keeps the icon that a page of the site showed at `now`. Returns whether the picture is
    /// new, so that the file has to be written.
    pub fn set(&mut self, site: &str, icon: &SiteIcon, now: u64) -> bool {
        let pixels = &icon.0;
        if site.is_empty() || site.len() > MAX_SITE || pixels.width > SIDE || pixels.height > SIDE {
            return false;
        }
        if let Some((kept, seen)) = self.icons.get_mut(site) &&
            kept == icon
        {
            *seen = now;
            return false;
        }
        self.icons.insert(site.to_owned(), (icon.clone(), now));
        self.bound();
        true
    }

    fn bound(&mut self) {
        while self.icons.len() > MAX_ICONS || self.bytes() > MAX_BYTES {
            let Some(oldest) = self
                .icons
                .iter()
                .min_by_key(|(_, (_, seen))| *seen)
                .map(|(site, _)| site.clone())
            else {
                return;
            };
            self.icons.remove(&oldest);
        }
    }

    /// Lets go of every icon whose site is not among `visited`, the sites of the history.
    /// Returns whether any went.
    pub fn retain_sites(&mut self, visited: &BTreeSet<String>) -> bool {
        let before = self.icons.len();
        self.icons.retain(|site, _| visited.contains(site));
        self.icons.len() != before
    }

    /// Lets go of every icon. Returns whether there was one.
    pub fn clear(&mut self) -> bool {
        let any = !self.icons.is_empty();
        self.icons.clear();
        any
    }

    /// The bytes of the file.
    pub fn to_file(&self) -> Vec<u8> {
        let mut file = MAGIC.to_vec();
        for (site, (icon, seen)) in &self.icons {
            let pixels = &icon.0;
            file.extend((site.len() as u16).to_le_bytes());
            file.extend(site.as_bytes());
            file.extend(seen.to_le_bytes());
            file.extend([pixels.width as u8, pixels.height as u8]);
            file.extend(&pixels.rgba);
        }
        file
    }

    /// Reads the bytes of the file. `None` if they are not such a file.
    pub fn from_file(file: &[u8]) -> Option<Icons> {
        if file.len() > MAX_FILE {
            return None;
        }
        let mut rest = file.strip_prefix(MAGIC)?;
        let mut take = |count: usize, rest: &mut &[u8]| {
            let (taken, left) = rest.split_at_checked(count)?;
            *rest = left;
            Some(taken.to_vec())
        };
        let mut icons = Icons::default();
        while !rest.is_empty() {
            let length = u16::from_le_bytes(take(2, &mut rest)?.try_into().ok()?);
            if usize::from(length) > MAX_SITE {
                return None;
            }
            let site = String::from_utf8(take(usize::from(length), &mut rest)?).ok()?;
            let seen = u64::from_le_bytes(take(8, &mut rest)?.try_into().ok()?);
            let sides = take(2, &mut rest)?;
            let (width, height) = (u32::from(sides[0]), u32::from(sides[1]));
            if width > SIDE || height > SIDE {
                return None;
            }
            let pixels = take(width as usize * height as usize * 4, &mut rest)?;
            let icon = SiteIcon::new(width, height, &pixels)?;
            icons.icons.insert(site, (icon, seen));
        }
        icons.bound();
        Some(icons)
    }
}
