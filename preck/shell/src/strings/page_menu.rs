// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The words of the menu of the right mouse button on a page, and of the system's file window
//! when a page asks for a file (issue #2492).

/// The name of the menu, for a screen reader.
pub const NAME: &str = "Page menu";

pub const OPEN_TAB: &str = "Open link in new tab";
pub const OPEN_PRIVATE: &str = "Open link in private window";
pub const COPY_LINK: &str = "Copy link address";
pub const SAVE_PICTURE: &str = "Save picture";
pub const COPY_PICTURE: &str = "Copy picture";
pub const PICTURE_NOT_COPIED: &str =
    "The picture was not copied. The page took too long to hand it over.";
pub const COPY_PICTURE_ADDRESS: &str = "Copy picture address";
pub const CUT: &str = "Cut";
pub const COPY: &str = "Copy";
pub const PASTE: &str = "Paste";
pub const SELECT_ALL: &str = "Select all";
pub const BACK: &str = "Back";
pub const FORWARD: &str = "Forward";
pub const RELOAD: &str = "Reload";
pub const SAVE_PAGE: &str = "Save page";

/// The entry that searches for the marked text.
pub fn search(engine: &str, words: &str) -> String {
    format!("Search {engine} for “{words}”")
}

/// The titles of the system's file window: a page asked for one file, several, or a folder.
pub const CHOOSE_FILE: &str = "Choose a file to give to this page";
pub const CHOOSE_FILES: &str = "Choose files to give to this page";
pub const CHOOSE_FOLDER: &str = "Choose a folder to give to this page";
/// The name of the list of the kinds that the page names, and of the list of every kind.
pub const PAGE_KINDS: &str = "Files that the page asks for";
pub const ALL_FILES: &str = "All files";
