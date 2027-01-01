// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the windows of one profile keep of the tiles, with its files: every change is written at
//! once. With no profile folder it lasts as long as the window. Private windows change nothing
//! here (the window sees to that, as for the history).

use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use super::icons::Icons;
use super::store::Store;
use super::{Sites, Tile};
use crate::history::model::{History, site_of};
use crate::site_icon::SiteIcon;

#[derive(Debug, Default)]
pub struct Kept {
    sites: Sites,
    icons: Icons,
    store: Option<Store>,
    /// A file that could not be read is not written in this run.
    sites_unreadable: bool,
    icons_unreadable: bool,
    /// Goes up with every change of what the tiles are made from, the history's too.
    revision: u64,
}

impl Kept {
    /// What a profile folder holds, or nothing.
    pub fn open(profile: Option<&Path>) -> Kept {
        let store = profile.map(Store::new);
        let opened = store.as_ref().map(Store::open).unwrap_or_default();
        Kept {
            sites: opened.sites,
            icons: opened.icons,
            store,
            sites_unreadable: opened.sites_unreadable,
            icons_unreadable: opened.icons_unreadable,
            revision: 0,
        }
    }

    pub fn sites(&self) -> &Sites {
        &self.sites
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The tiles ([`Sites::tiles`]).
    pub fn tiles(&self, history: Option<&History>, now: u64) -> Vec<Tile> {
        self.sites.tiles(history, &self.icons, now)
    }

    /// Changes the pinned or removed sites, and writes them if they changed.
    pub fn edit<T>(&mut self, change: impl FnOnce(&mut Sites) -> T) -> (T, io::Result<()>) {
        let before = self.sites.clone();
        let result = change(&mut self.sites);
        if self.sites == before {
            return (result, Ok(()));
        }
        self.revision += 1;
        (result, self.write_sites())
    }

    /// The icon that the page of a visit showed. Only for a site that is in the history: an
    /// icon is a trace of a visit.
    pub fn icon_of_visit(
        &mut self,
        history: &History,
        address: &str,
        icon: &SiteIcon,
        now: u64,
    ) -> io::Result<()> {
        let site = site_of(address);
        if !history.entries.iter().any(|entry| entry.site() == site) ||
            !self.icons.set(&site, icon, now)
        {
            return Ok(());
        }
        self.revision += 1;
        self.write_icons()
    }

    /// The history changed: the icons of the sites that it no longer has go.
    pub fn history_changed(&mut self, history: &History) -> io::Result<()> {
        self.revision += 1;
        if self.icons.is_empty() {
            return Ok(());
        }
        let visited: BTreeSet<String> = history.entries.iter().map(|entry| entry.site()).collect();
        if !self.icons.retain_sites(&visited) {
            return Ok(());
        }
        self.write_icons()
    }

    /// "Clear browsing data" with the history, whatever the time range: every icon and the
    /// removed list go; pinned sites stay. A file of icons that could not be read is written
    /// over. A file of sites that could not be read stays as it is, with the removed sites in it:
    /// the pins are in it too.
    pub fn clear_browsing_data(&mut self) -> io::Result<()> {
        self.revision += 1;
        self.icons.clear();
        self.icons_unreadable = false;
        let icons = self.write_icons();
        self.sites.clear_removed();
        icons.and(self.write_sites())
    }

    fn write_sites(&self) -> io::Result<()> {
        match &self.store {
            Some(store) if !self.sites_unreadable => store.write_sites(&self.sites),
            _ => Ok(()),
        }
    }

    fn write_icons(&self) -> io::Result<()> {
        match &self.store {
            Some(store) if !self.icons_unreadable => store.write_icons(&self.icons),
            _ => Ok(()),
        }
    }
}
