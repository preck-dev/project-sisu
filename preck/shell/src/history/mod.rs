// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! History (issue #358; `docs/design/ux/history.md`). Everything here is plain data and rules:
//! what is kept ([`model`]), the file in the profile ([`store`]), the page as a machine that takes
//! one key at a time ([`page`]) and what it shows as a list ([`describe`]). The suggestions of the
//! address field are `crate::suggest`. Nothing knows of Iced or of the engine, so the page test
//! (`tests/history_page.rs`) needs neither.

pub mod clear;
pub mod describe;
pub mod model;
pub mod page;
pub mod store;

pub use crate::bookmarks::now;

/// Writes the history if it changed since the last time, to the profile folder if there is one
/// (rule HI2). Nothing is written when the file could not be read, so that it is not
/// overwritten.
pub fn write_changes(page: &mut page::Page, store: Option<&store::Store>) -> std::io::Result<()> {
    if !page.take_changed() || !page.can_write() {
        return Ok(());
    }
    match store {
        Some(store) => store.write(&page.history.borrow()),
        None => Ok(()),
    }
}

/// Opens the history of a profile folder, or none, as the window does at its start.
pub fn open(store: Option<&store::Store>) -> page::Page {
    let opened = store.map(store::Store::open).unwrap_or_default();
    page::Page::new(opened.history, opened.unreadable)
}
