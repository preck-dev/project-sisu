// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Bookmarks (issue #345; `docs/design/ux/bookmarks.md`). Everything here is plain data and
//! rules: what is kept ([`model`]), the file in the profile ([`store`]), the suggestions of the
//! address field ([`suggest`]), the page as a machine that takes one key at a time ([`page`]) and
//! what it shows as a list ([`describe`]). Nothing knows of Iced or of the engine, so the page
//! test (`tests/bookmarks_page.rs`) needs neither.

pub mod describe;
pub mod html;
pub mod model;
pub mod page;
pub mod store;
pub mod suggest;
pub mod transfer;

/// The time to write beside a page that is kept or a folder that is made: seconds since 1
/// January 1970, or 0 if the clock says it is earlier.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Writes the bookmarks if they changed since the last time, to the profile folder if there is
/// one (rule BK9). Nothing is written when the file could not be read, so that it is not
/// overwritten.
pub fn write_changes(page: &mut page::Page, store: Option<&store::Store>) -> std::io::Result<()> {
    if !page.take_changed() || !page.can_write() {
        return Ok(());
    }
    match store {
        Some(store) => store.write(&page.bookmarks.borrow()),
        None => Ok(()),
    }
}

/// Opens the bookmarks of a profile folder, or none, as the window does at its start.
pub fn open(store: Option<&store::Store>) -> page::Page {
    let opened = store.map(store::Store::open).unwrap_or_default();
    page::Page::new(opened.bookmarks, opened.unreadable)
}
