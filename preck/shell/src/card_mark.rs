// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A file in the profile that is there while the graphics card is asked for its driver or
//! draws the pages (issue #2541; `card_start.rs` has the order).
//! A window that closes takes it away, and so does the end of the Windows session
//! (`session_end.rs`). One that is found at a start therefore says that the program ended in
//! another way while the card drew: that start draws the pages with the processor, and the one
//! after it takes the card again.

use std::path::{Path, PathBuf};

const FILE: &str = "pages-on-the-card";

/// Whether the program ended last time while the card drew the pages.
pub fn left_behind(folder: &Path) -> bool {
    folder.join(FILE).is_file()
}

/// The file, while this run has it.
#[derive(Debug)]
pub struct Mark(PathBuf);

impl Mark {
    /// Puts the file there if the card draws the pages in this run, and else takes away one that
    /// an earlier run left. Only for the program that holds the folder.
    pub fn put(folder: &Path, on_card: bool) -> Option<Mark> {
        let file = folder.join(FILE);
        if !on_card {
            remove(&file);
            return None;
        }
        match std::fs::write(&file, b"") {
            Ok(()) => Some(Mark(file)),
            Err(error) => {
                eprintln!("preck-shell: it cannot be noted that the card draws: {error}");
                None
            },
        }
    }

    pub fn file(&self) -> &Path {
        &self.0
    }

    /// The run has ended as it should. Not on drop: a panic that unwinds would drop it too.
    pub fn take_away(self) {
        remove(&self.0);
    }
}

pub(crate) fn remove(file: &Path) {
    if let Err(error) = std::fs::remove_file(file) &&
        error.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("preck-shell: the note that the card draws stays: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_that_does_not_end_as_it_should_is_found_by_the_next_only() {
        let folder = tempfile::tempdir().expect("a folder");
        let folder = folder.path();
        assert!(!left_behind(folder));

        // A run on the card that ends as it should leaves nothing.
        Mark::put(folder, true).expect("a mark").take_away();
        assert!(!left_behind(folder));

        // One that does not, also when what holds the mark is dropped.
        drop(Mark::put(folder, true).expect("a mark"));
        assert!(left_behind(folder));

        // The next run draws with the processor, and the one after that finds nothing.
        assert!(Mark::put(folder, false).is_none());
        assert!(!left_behind(folder));
    }
}
