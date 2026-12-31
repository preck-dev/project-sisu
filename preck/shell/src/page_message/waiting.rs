// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What waits to be shown in one tab. A request that is dropped is answered with "cancel".
//!
//! A request goes by the page that its document is in: the document itself, or for a frame the
//! page at the top of the frame's own tree. A page's script can ask before the engine has
//! announced its document (an `alert` in a script that runs while the page is read). Such a
//! request waits for the announcement, as in `permission/waiting.rs`.

use std::collections::HashSet;
use std::hash::Hash;

use super::{Record, Shown};

/// A request that waits, and its box.
struct Pending<D, R> {
    page: D,
    origin: String,
    request: R,
    shown: Shown,
    /// Whether the window has had it to show. One that was never shown does not wait in a tab
    /// that is in the back.
    seen: bool,
}

pub struct Tab<D, R> {
    /// The request that can be shown.
    pending: Option<Pending<D, R>>,
    /// The request of a page that has not been announced.
    early: Option<Pending<D, R>>,
    record: Record,
    /// The tab's document, and those that it had before.
    document: Option<D>,
    gone: HashSet<D>,
    /// The person has loaded or reloaded: the counts begin again with the next document.
    anew: bool,
}

impl<D, R> Default for Tab<D, R> {
    fn default() -> Self {
        Tab {
            pending: None,
            early: None,
            record: Record::default(),
            document: None,
            gone: HashSet::new(),
            anew: false,
        }
    }
}

impl<D: Copy + Eq + Hash, R> Tab<D, R> {
    /// A document of this origin in the page `page` asks for a box.
    pub fn ask(&mut self, page: D, origin: String, shown: Shown, request: R) {
        // A page that has gone shows none, and neither do its frames.
        if self.gone.contains(&page) {
            return;
        }
        let waiting = Some(Pending {
            page,
            origin,
            request,
            shown,
            seen: false,
        });
        if self.document == Some(page) {
            self.pending = waiting;
        } else {
            self.early = waiting;
        }
    }

    /// The engine announced this document: what it asked for before now can be shown, and what
    /// others asked for is dropped.
    pub fn new_document(&mut self, document: D) {
        // Not before now: until this moment it was the old page that ran.
        if std::mem::take(&mut self.anew) {
            self.record.forget();
        }
        self.gone.remove(&document);
        if let Some(before) = self.document.replace(document) &&
            before != document
        {
            self.gone.insert(before);
        }
        self.pending = self.early.take().filter(|waiting| waiting.page == document);
    }

    pub fn drop_all(&mut self) {
        self.pending = None;
        self.early = None;
    }

    /// The person goes elsewhere from this page: its box is answered first. With `anew`, by a
    /// load or a reload, the sites' counts begin again with the page that comes.
    pub fn leave(&mut self, anew: bool) {
        self.drop_all();
        self.anew = anew;
    }

    /// The person stops the load: what the page that was coming asked for is dropped, and the
    /// counts stay as they are.
    pub fn stopped(&mut self) {
        self.early = None;
        self.no_document();
    }

    /// A load ended with no new document: the counts stay as they are.
    pub fn no_document(&mut self) {
        self.anew = false;
    }

    /// The box of the tab in front, which is counted when it is first taken.
    pub fn front(&mut self) -> Option<Shown> {
        let waiting = self.pending.as_mut()?;
        if !waiting.seen {
            let Some(offer) = self.record.admit(&waiting.origin) else {
                self.pending = None;
                return None;
            };
            waiting.seen = true;
            waiting.shown.offer = offer;
        }
        Some(waiting.shown.clone())
    }

    /// A tab in the back shows none.
    pub fn in_the_back(&mut self) {
        if self.pending.as_ref().is_some_and(|waiting| !waiting.seen) {
            self.pending = None;
        }
        self.early = None;
    }

    pub fn change(&mut self, number: u64, change: impl FnOnce(&mut Shown)) {
        if let Some(waiting) = self.pending.as_mut() &&
            waiting.shown.number == number
        {
            change(&mut waiting.shown);
        }
    }

    /// Takes the request with this number to be answered. A tick stops its site.
    pub fn take(&mut self, number: u64) -> Option<(R, Shown)> {
        let waiting = self
            .pending
            .take_if(|waiting| waiting.shown.number == number)?;
        if waiting.shown.ticked {
            self.record.stop(&waiting.origin);
        }
        Some((waiting.request, waiting.shown))
    }
}

#[cfg(test)]
#[path = "waiting_tests.rs"]
mod tests;
