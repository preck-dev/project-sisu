// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the engine does for clearing browsing data (`docs/design/ux/history.md`, rules CL1 and
//! CL2): the cookies, the storage that pages keep, and the cache of the network layer. It uses
//! what Servo's embedding API offers (`SiteDataManager`, `NetworkManager`) and nothing of the
//! engine is changed: the calls wait for the threads that own the stores, so that when they
//! return the data is gone and the next request is made without it.

use servo::{PageKind, SiteData, StorageType};

use super::Engine;
use crate::window_kind::WindowKind;

/// The storage that pages keep besides cookies: what the engine can list and clear.
const STORAGE: StorageType = StorageType::Local
    .union(StorageType::Session)
    .union(StorageType::IndexedDB);

impl Engine {
    /// Clears the cookies and the site data of every site (rule CL2): all the cookies, and the
    /// `localStorage`, `sessionStorage` and IndexedDB of every site that the engine lists. The
    /// engine does not say when any of it was made, so nothing is cleared for a time only.
    /// Returns the number of sites whose storage was cleared, or `None` if the disk does not
    /// hold the clearing of the cookies: the window must not say that it is done then.
    ///
    /// A page that is open keeps what it has read until it is loaded again (rule CL4). Its
    /// connections to IndexedDB are closed.
    pub fn clear_cookies_and_site_data(&self) -> Option<usize> {
        let manager = self.servo.site_data_manager();
        let on_disk = manager.clear_cookies(PageKind::Both, None);
        let names: Vec<String> = manager
            .site_data(PageKind::Both, STORAGE)
            .iter()
            .map(SiteData::name)
            .collect();
        if !names.is_empty() {
            let sites: Vec<&str> = names.iter().map(String::as_str).collect();
            manager.clear_site_data(PageKind::Both, &sites, STORAGE);
        }
        if let Some(websites) = &self.websites {
            websites.clear();
        }
        on_disk.then_some(names.len())
    }

    /// Clears the cookies and data of one site, for the pages of ordinary or of private windows
    /// (rules SD1, SD2 and SD7 of `docs/design/ux/site-button.md`). `site` is the site name, as
    /// [`crate::site::site_key`] gives it. Every kind of storage that the engine can clear goes,
    /// also one that it gains later; what the network keeps for the site goes with the cookies.
    ///
    /// A page that is open keeps what it has read until it is loaded again
    /// ([`Engine::reload_site`]).
    ///
    /// Returns false if the disk does not hold the clearing of the cookies: the window must not
    /// say that it is done then.
    pub fn clear_site(&self, site: &str, window: WindowKind) -> bool {
        // The engine's stores name a host with a final dot apart from one without, and its
        // cookies an IPv6 address without brackets.
        let dotted = format!("{site}.");
        let mut names = vec![site, dotted.as_str()];
        if let Some(bare) = site.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            names.push(bare);
        }
        let kind = if window.is_private() {
            PageKind::Private
        } else {
            PageKind::Ordinary
        };
        self.servo
            .site_data_manager()
            .clear_site_data(kind, &names, StorageType::all())
    }

    /// The sites that have cookies or storage now, by name: what is left to clear.
    pub fn sites_with_data(&self) -> Vec<String> {
        self.servo
            .site_data_manager()
            .site_data(PageKind::Both, StorageType::all())
            .iter()
            .map(SiteData::name)
            .collect()
    }

    /// Forgets the pages of the closed tabs, which the content blocker keeps for late requests
    /// (`crate::closed_tabs`): they are addresses of visited pages, so they go with the history
    /// (rule CL2). A late request of such a tab is then judged as another site's.
    pub fn forget_closed_tabs(&self) {
        self.closed.borrow_mut().clear();
    }

    /// Forgets the pages of the closed tabs whose address is `gone`: what
    /// [`Engine::forget_closed_tabs`] does, for a page or a site that was deleted from the
    /// history.
    pub fn forget_closed_tabs_at(&self, gone: impl Fn(&str) -> bool) {
        self.closed.borrow_mut().forget(gone);
    }

    /// The addresses of closed tabs that are remembered.
    #[cfg(test)]
    pub(crate) fn closed_tab_pages(&self) -> Vec<String> {
        let closed = self.closed.borrow();
        closed.pages().into_iter().map(str::to_owned).collect()
    }

    /// Clears the cache of the network layer (rule CL2).
    pub fn clear_cache(&self) {
        self.servo.network_manager().clear_cache(PageKind::Both);
    }
}
