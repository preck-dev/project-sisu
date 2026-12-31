// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The order of a start around the mark of `card_mark.rs`. The folder is taken first: a mark in
//! a folder that another window holds is that window's, and says nothing of how it ends. The
//! mark is there before the card is asked anything, so that a driver that ends the program then
//! is found by the next start.

use crate::card_list::Way;
use crate::card_mark::{self, Mark};
use crate::data_folder::Held;

/// What [`start`] found and did.
#[derive(Debug)]
pub struct Start {
    /// The folder that this run holds, if it has one.
    pub held: Option<Held>,
    pub way: Way,
    /// The program ended last time while the card drew, or while it was asked.
    pub ended_early: bool,
    /// The mark, while the card draws the pages in this run.
    pub mark: Option<Mark>,
}

/// `take` takes the folder: `None` where another window has taken the address, and then there
/// is nothing more to do. `marks` says whether this run reads and writes the mark. `decide` is
/// told whether the program ended early, and calls its second argument before it asks the card
/// anything.
pub fn start(
    take: impl FnOnce() -> Option<Option<Held>>,
    marks: bool,
    decide: impl FnOnce(bool, &dyn Fn()) -> Way,
) -> Option<Start> {
    let held = take()?;
    let folder = held
        .as_ref()
        .filter(|_| marks)
        .map(|held| held.folder.as_path());
    let ended_early = folder.is_some_and(card_mark::left_behind);
    let way = decide(ended_early, &|| {
        if let Some(folder) = folder {
            Mark::put(folder, true);
        }
    });
    let mark = folder.and_then(|folder| Mark::put(folder, way.card));
    Some(Start {
        held,
        way,
        ended_early,
        mark,
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::*;
    use crate::data_folder::{self, Opened};

    fn way(card: bool) -> Way {
        Way {
            card,
            by_the_list: card,
            why: String::new(),
        }
    }

    fn folder() -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().expect("a folder");
        let folder = directory.path().join("data");
        (directory, folder)
    }

    fn held(folder: &Path) -> Held {
        match data_folder::open(folder, None, Duration::ZERO) {
            Opened::Use(held) => held,
            other => panic!("the folder is free: {other:?}"),
        }
    }

    #[test]
    fn the_mark_of_a_window_that_was_closing_does_not_count() {
        let (_directory, folder) = folder();
        let first = held(&folder);
        let mark = Mark::put(&folder, true).expect("a mark");
        // While this start waits for the folder, the first window ends as it should.
        let take = || {
            mark.take_away();
            drop(first);
            Some(Some(held(&folder)))
        };
        let start = start(take, true, |ended_early, _| {
            assert!(!ended_early);
            way(true)
        })
        .expect("a start");
        assert!(!start.ended_early);
        assert!(start.mark.is_some());
    }

    #[test]
    fn the_mark_of_a_folder_that_is_not_held_is_neither_read_nor_touched() {
        let (_directory, folder) = folder();
        let _first = held(&folder);
        Mark::put(&folder, true).expect("a mark");
        for card in [false, true] {
            let start = start(
                || Some(None),
                true,
                |ended_early, before_asking| {
                    assert!(!ended_early);
                    before_asking();
                    way(card)
                },
            )
            .expect("a start");
            assert!(!start.ended_early && start.mark.is_none());
            assert!(card_mark::left_behind(&folder));
        }
    }

    #[test]
    fn the_mark_is_there_before_the_card_is_asked() {
        let (_directory, folder) = folder();
        for card in [true, false] {
            let start = start(
                || Some(Some(held(&folder))),
                true,
                |_, before_asking| {
                    assert!(!card_mark::left_behind(&folder));
                    before_asking();
                    // What a driver that ends the program here leaves.
                    assert!(card_mark::left_behind(&folder));
                    way(card)
                },
            )
            .expect("a start");
            // It stays only while the card draws.
            assert_eq!(card_mark::left_behind(&folder), card);
            assert_eq!(start.mark.is_some(), card);
            if let Some(mark) = start.mark {
                mark.take_away();
            }
        }
    }

    #[test]
    fn a_mark_that_is_found_in_the_held_folder_is_told() {
        let (_directory, folder) = folder();
        drop(held(&folder));
        Mark::put(&folder, true).expect("a mark");
        let start = start(
            || Some(Some(held(&folder))),
            true,
            |ended_early, _| {
                assert!(ended_early);
                way(false)
            },
        )
        .expect("a start");
        assert!(start.ended_early && !card_mark::left_behind(&folder));
    }

    #[test]
    fn a_run_that_does_not_mark_leaves_the_folder_as_it_is() {
        let (_directory, folder) = folder();
        let start = start(
            || Some(Some(held(&folder))),
            false,
            |_, before_asking| {
                before_asking();
                way(true)
            },
        )
        .expect("a start");
        assert!(start.mark.is_none() && !card_mark::left_behind(&folder));
    }

    #[test]
    fn nothing_is_decided_where_another_window_took_the_address() {
        assert!(start(|| None, true, |_, _| panic!("nothing is left to do")).is_none());
    }
}
