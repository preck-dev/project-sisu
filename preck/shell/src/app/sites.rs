// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with the tiles of the new tab page (`sites.rs`): hands it the icons of
//! the pages that were visited, pins a tab's page, and makes the tiles again when what they are
//! made from has changed. Nothing here asks the engine or anyone else for anything.

use super::*;
use crate::sites::Refused;

impl App {
    /// The icons that the pages of visits have shown since the last time. Nothing of a private
    /// window, and nothing while the history is off.
    pub(super) fn note_icons(&mut self) {
        let mut seen = Vec::new();
        for index in 0..self.tabs.len() {
            if let Some(tab) = self.tabs.get_mut(index) {
                seen.extend(tab.take_icon());
            }
        }
        if self.kind.is_private() || !self.history.keeping {
            return;
        }
        for (address, icon) in seen {
            let written = self.sites.borrow_mut().icon_of_visit(
                &self.history.history.borrow(),
                &address,
                &icon,
                history::now(),
            );
            say_if_not_written(written);
        }
    }

    /// The history was changed, by a visit or by a person.
    pub(super) fn sites_follow_history(&mut self) {
        if self.kind.is_private() {
            return;
        }
        let written = self
            .sites
            .borrow_mut()
            .history_changed(&self.history.history.borrow());
        say_if_not_written(written);
    }

    /// "Clear browsing data" with the history.
    pub(super) fn clear_sites(&mut self) {
        say_if_not_written(self.sites.borrow_mut().clear_browsing_data());
    }

    /// The address of the page in this tab, if it can be pinned now: a page of the web or a
    /// file, not yet pinned, with room for one more, and not in a private window.
    pub(super) fn pinnable(&self, index: usize) -> Option<String> {
        let tab = self.tabs.get(index)?;
        if self.kind.is_private() || tab.content != Content::Web {
            return None;
        }
        let address = tab.page.url.clone()?;
        let mut sites = self.sites.borrow().sites().clone();
        sites.pin("", &address).ok()?;
        Some(address)
    }

    /// Pins the page of this tab, with its title as the name.
    pub(super) fn pin_tab(&mut self, index: usize) {
        let Some(address) = self.pinnable(index) else {
            return;
        };
        let name = self
            .tabs
            .get(index)
            .and_then(|tab| tab.page.title.clone())
            .unwrap_or_default();
        let (pinned, written): (Result<(), Refused>, _) = self
            .sites
            .borrow_mut()
            .edit(|sites| sites.pin(&name, &address));
        say_if_not_written(written);
        if pinned.is_ok() {
            self.tabs_said = Some(strings::SITE_PINNED.to_owned());
        }
    }

    /// Makes the tiles again, if the new tab page is shown and they are out of date.
    pub(super) fn refresh_tiles(&mut self) {
        if self.tabs.active().content != Content::Start(StartPage::NewTab) {
            return;
        }
        // A private window shows no site.
        if self.kind.is_private() {
            self.tiles.clear();
            return;
        }
        let often = self.history.keeping &&
            settings_window::shows_sites_often(&self.loaded.borrow().profile, &self.context);
        let sites = self.sites.borrow();
        let seen = (sites.revision(), often);
        if self.tiles_seen == Some(seen) {
            return;
        }
        let history = self.history.history.borrow();
        self.tiles = sites.tiles(often.then_some(&*history), history::now());
        self.tiles_seen = Some(seen);
    }
}

/// A file of the tiles that cannot be written is said on the error output, without the site.
fn say_if_not_written(written: std::io::Result<()>) {
    if let Err(error) = written {
        note!("preck-shell: the sites of the new tab page could not be written: {error}");
    }
}
