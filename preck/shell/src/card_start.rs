// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The order of a start around the mark of `card_mark.rs`. The folder is taken first: a mark in
//! a folder that another window holds is that window's, and says nothing of how it ends. The
//! mark is there before the card is asked anything, so that a driver that ends the program then
//! is found by the next start. The ends are counted there for each driver.
//!
//! Where earlier ends are counted and the card could be taken, the driver is looked at before
//! the mark is written, to see whether it is still the same one ([`looks_at_driver`]). On
//! Windows that makes a device on the card in this process. That is taken as acceptable: the
//! window makes the same device a moment later, whichever way the pages are drawn.

use crate::card_list::{Asks, Driver, Entry, System, Way, compare, needs_asking};
use crate::card_mark::{self, Mark};
use crate::data_folder::Held;
use crate::strings;

/// With this many ends and no clean run on the card between them, the card is not taken by
/// itself until the driver's version changes.
const ENDS_TO_GIVE_UP: u32 = 2;

/// What the mark said of earlier runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The program ended last time while the card drew, or while it was asked.
    pub ended_early: bool,
    /// [`ENDS_TO_GIVE_UP`] such ends with the driver that is there now.
    pub ended_often: bool,
}

/// What [`start`] found and did.
#[derive(Debug)]
pub struct Start {
    /// The folder that this run holds, if it has one.
    pub held: Option<Held>,
    pub way: Way,
    pub seen: Seen,
    /// The driver that is there, where it was looked at.
    pub driver: Option<Driver>,
    /// The mark, while the card draws the pages in this run.
    pub mark: Option<Mark>,
}

/// Whether the driver may be looked at to compare it with the one whose ends are counted: only
/// where the card can be taken in this run, the count aside, or `--card-for-pages` asks for it.
pub fn looks_at_driver(
    list: &[Entry],
    system: Option<System>,
    asks: Asks,
    probe_first: bool,
) -> bool {
    let uncounted = Asks {
        ended_early: false,
        ended_often: false,
        ..asks
    };
    !asks.software &&
        (asks.card_for_pages || needs_asking(list, system, uncounted, false, probe_first))
}

/// `take` takes the folder: `None` where another window has taken the address, and then there
/// is nothing more to do. `marks` says whether this run reads and writes the mark. `driver`
/// names the driver that is there, or `None`; it is called only where `look`
/// ([`looks_at_driver`]) and earlier ends are counted.
/// `decide` is given the driver that was looked at here, calls its last argument before it asks
/// the card anything, and gives back the way and the driver if it has one.
pub fn start(
    take: impl FnOnce() -> Option<Option<Held>>,
    marks: bool,
    look: bool,
    driver: impl FnOnce() -> Option<Driver>,
    decide: impl FnOnce(Seen, Option<&Driver>, &dyn Fn()) -> (Way, Option<Driver>),
) -> Option<Start> {
    let held = take()?;
    let folder = held
        .as_ref()
        .filter(|_| marks)
        .map(|held| held.folder.as_path());
    let record = folder.and_then(card_mark::read).unwrap_or_default();
    let ended_early = record.drawing;
    let mut ends = record.ends.saturating_add(u32::from(ended_early));
    let mut noted = record.driver;
    // Only where there is something to compare with: a normal start looks at nothing.
    let there = if look && ends > 0 { driver() } else { None };
    if let Some(there) = &there {
        let there = name(there);
        // Another driver, or another version of it: the count starts anew.
        if !noted.is_empty() && noted != there {
            ends = 0;
        }
        noted = there;
    }
    let seen = Seen {
        ended_early,
        ended_often: ends >= ENDS_TO_GIVE_UP,
    };
    // Nothing is asked here for a name: where it is not noted yet, it stays empty.
    let (way, asked) = decide(seen, there.as_ref(), &|| {
        if let Some(folder) = folder {
            Mark::put(folder, true, ends, &noted);
        }
    });
    // A name that is still empty is filled in by the start after an early end.
    if noted.is_empty() {
        noted = asked.as_ref().map_or_else(String::new, name);
    }
    let mark = folder.and_then(|folder| Mark::put(folder, way.card, ends, &noted));
    Some(Start {
        held,
        way,
        seen,
        driver: there.or(asked),
        mark,
    })
}

/// Maker and version, as the mark keeps them.
fn name(driver: &Driver) -> String {
    format!("{} {}", driver.maker_name, driver.version_text())
}

/// What the window says of the card at this start: only where the early end is what keeps the
/// pages from it.
pub fn say(
    list: &[Entry],
    system: Option<System>,
    asks: Asks,
    start: &Start,
) -> Option<&'static str> {
    if !start.seen.ended_early ||
        start.way.card ||
        asks.software ||
        asks.turned_off ||
        asks.multiprocess
    {
        return None;
    }
    let would_be_taken = match &start.driver {
        Some(driver) => compare(list, system, driver).is_ok(),
        None => list.iter().any(|entry| Some(entry.system) == system),
    };
    would_be_taken.then_some(if start.seen.ended_often {
        strings::PAGES_AFTER_EARLY_ENDS
    } else {
        strings::PAGES_AFTER_EARLY_END
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::*;
    use crate::card_list::{self, Asked, Maker};
    use crate::data_folder::{self, Opened};

    const LIST: &[Entry] = &[Entry {
        system: System::Windows,
        maker: Maker::Intel,
        lowest: &[1],
    }];

    fn intel(last: u16) -> Driver {
        Driver::of_windows(0x8086, [31, 0, 101, last], "")
    }

    fn put(folder: &Path) -> Option<Mark> {
        Mark::put(folder, true, 0, "")
    }

    fn no_driver() -> Option<Driver> {
        None
    }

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
        let mark = put(&folder).expect("a mark");
        // While this start waits for the folder, the first window ends as it should.
        let take = || {
            mark.take_away();
            drop(first);
            Some(Some(held(&folder)))
        };
        let start = start(take, true, true, no_driver, |seen, _, _| {
            assert!(!seen.ended_early);
            (way(true), None)
        })
        .expect("a start");
        assert!(!start.seen.ended_early);
        assert!(start.mark.is_some());
    }

    #[test]
    fn the_mark_of_a_folder_that_is_not_held_is_neither_read_nor_touched() {
        let (_directory, folder) = folder();
        let _first = held(&folder);
        put(&folder).expect("a mark");
        for card in [false, true] {
            let start = start(
                || Some(None),
                true,
                true,
                no_driver,
                |seen, there, before_asking| {
                    assert!(!seen.ended_early);
                    before_asking();
                    (way(card), None)
                },
            )
            .expect("a start");
            assert!(!start.seen.ended_early && start.mark.is_none());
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
                true,
                no_driver,
                |_, _, before_asking| {
                    assert!(!card_mark::left_behind(&folder));
                    before_asking();
                    // What a driver that ends the program here leaves.
                    assert!(card_mark::left_behind(&folder));
                    (way(card), None)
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
    fn nothing_is_asked_for_a_name_where_no_run_ended_early() {
        let (_directory, folder) = folder();
        // With the card asked, and as with `--card-for-pages` on Windows, without.
        for asks_the_card in [true, false] {
            let start = start(
                || Some(Some(held(&folder))),
                true,
                true,
                || panic!("the driver was looked at"),
                |_, _, before_asking| {
                    if asks_the_card {
                        before_asking();
                        assert!(card_mark::left_behind(&folder));
                    }
                    (way(true), asks_the_card.then(|| intel(1)))
                },
            )
            .expect("a start");
            // The name is that of the asking, and else empty.
            let noted = card_mark::read(&folder).expect("a mark").driver;
            let expected = asks_the_card.then(|| name(&intel(1)));
            assert_eq!(noted, expected.unwrap_or_default());
            start.mark.expect("a mark").take_away();
        }
    }

    #[test]
    fn a_kept_count_asks_the_driver_only_where_the_card_can_be_taken() {
        let (_directory, folder) = folder();
        drop(held(&folder));
        let system = Some(System::Windows);
        let none = Asks::default();
        let multiprocess = Asks {
            multiprocess: true,
            ..none
        };
        let turned_off = Asks {
            turned_off: true,
            ..none
        };
        let software = Asks {
            software: true,
            card_for_pages: true,
            ..none
        };
        let by_hand = Asks {
            card_for_pages: true,
            ..none
        };
        for (list, asks, expected) in [
            (card_list::TRIED, none, 0),
            (LIST, multiprocess, 0),
            (LIST, turned_off, 0),
            (LIST, software, 0),
            (LIST, none, 1),
            (card_list::TRIED, by_hand, 1),
        ] {
            std::fs::write(folder.join("pages-on-the-card"), "ended\n1\n\n").expect("a mark");
            let mut asked = 0;
            start(
                || Some(Some(held(&folder))),
                true,
                looks_at_driver(list, system, asks, false),
                || {
                    asked += 1;
                    None
                },
                |_, _, _| (way(false), None),
            )
            .expect("a start");
            assert_eq!(asked, expected, "{asks:?}, {} lines", list.len());
        }
    }

    #[test]
    fn the_driver_that_was_looked_at_is_given_to_the_decision() {
        let (_directory, folder) = folder();
        drop(held(&folder));
        std::fs::write(folder.join("pages-on-the-card"), "ended\n2\n\n").expect("a mark");
        start(
            || Some(Some(held(&folder))),
            true,
            true,
            || Some(intel(1)),
            |_, there, _| {
                assert_eq!(there, Some(&intel(1)));
                (way(false), None)
            },
        )
        .expect("a start");
    }

    #[test]
    fn a_mark_that_is_found_in_the_held_folder_is_told() {
        let (_directory, folder) = folder();
        drop(held(&folder));
        put(&folder).expect("a mark");
        let start = start(
            || Some(Some(held(&folder))),
            true,
            true,
            no_driver,
            |seen, _, _| {
                assert!(seen.ended_early);
                (way(false), None)
            },
        )
        .expect("a start");
        assert!(start.seen.ended_early && !card_mark::left_behind(&folder));
    }

    #[test]
    fn a_run_that_does_not_mark_leaves_the_folder_as_it_is() {
        let (_directory, folder) = folder();
        let start = start(
            || Some(Some(held(&folder))),
            false,
            true,
            no_driver,
            |_, _, before_asking| {
                before_asking();
                (way(true), None)
            },
        )
        .expect("a start");
        assert!(start.mark.is_none() && !card_mark::left_behind(&folder));
    }

    #[test]
    fn nothing_is_decided_where_another_window_took_the_address() {
        assert!(
            start(
                || None,
                true,
                true,
                no_driver,
                |_, _, _| panic!("nothing is left to do")
            )
            .is_none()
        );
    }

    /// A start with the list above, as `main.rs` makes it. A run on the card that ends early
    /// leaves its mark; one that ends as it should takes it away.
    fn run(folder: &Path, version: u16, ends_early: bool) -> (bool, Option<&'static str>, String) {
        let system = Some(System::Windows);
        let mut asks = Asks::default();
        let driver = intel(version);
        let start = start(
            || Some(Some(held(folder))),
            true,
            looks_at_driver(LIST, system, asks, false),
            || Some(driver.clone()),
            |seen, there, before_asking| {
                asks.ended_early = seen.ended_early;
                asks.ended_often = seen.ended_often;
                let asked = if card_list::needs_asking(LIST, system, asks, false, false) {
                    before_asking();
                    Asked::Driver(driver.clone())
                } else {
                    there.map_or(Asked::Not, |there| Asked::Driver(there.clone()))
                };
                let way = card_list::decide(LIST, system, asks, &asked);
                (way, None)
            },
        )
        .expect("a start");
        let said = say(LIST, system, asks, &start);
        let (card, why) = (start.way.card, start.way.why.clone());
        if let Some(mark) = start.mark &&
            !ends_early
        {
            mark.take_away();
        }
        (card, said, why)
    }

    #[test]
    fn a_driver_that_ends_the_program_twice_is_left_alone() {
        let (_directory, folder) = folder();
        assert!(run(&folder, 1, true).0);
        let (card, said, _) = run(&folder, 1, false);
        assert!(!card);
        assert_eq!(said, Some(strings::PAGES_AFTER_EARLY_END));
        // A clean run on the processor came between the two.
        assert!(run(&folder, 1, true).0);
        let (card, said, _) = run(&folder, 1, false);
        assert!(!card);
        assert_eq!(said, Some(strings::PAGES_AFTER_EARLY_ENDS));
        for _ in 0..3 {
            let (card, said, why) = run(&folder, 1, false);
            assert!(!card, "{why}");
            assert!(why.contains("more than once"), "{why}");
            // It was said once.
            assert_eq!(said, None);
        }
        // A newer version is taken, and its count starts anew.
        assert!(run(&folder, 2, true).0);
        assert!(!run(&folder, 2, false).0);
        assert!(run(&folder, 2, false).0);
    }

    #[test]
    fn a_clean_run_on_the_card_starts_the_count_anew() {
        let (_directory, folder) = folder();
        for _ in 0..3 {
            assert!(run(&folder, 1, true).0);
            let (card, said, _) = run(&folder, 1, false);
            assert!(!card);
            assert_eq!(said, Some(strings::PAGES_AFTER_EARLY_END));
            assert!(run(&folder, 1, false).0);
        }
    }

    #[test]
    fn a_newer_version_between_the_two_ends_is_taken() {
        let (_directory, folder) = folder();
        assert!(run(&folder, 1, true).0);
        assert!(!run(&folder, 1, false).0);
        assert!(run(&folder, 2, true).0);
        assert!(!run(&folder, 2, false).0);
        assert!(run(&folder, 2, false).0);
    }

    #[test]
    fn the_card_turned_on_again_is_taken() {
        let (_directory, folder) = folder();
        for _ in 0..2 {
            assert!(run(&folder, 1, true).0);
            assert!(!run(&folder, 1, false).0);
        }
        assert!(!run(&folder, 1, false).0);
        card_mark::start_anew(&folder);
        assert!(run(&folder, 1, false).0);
    }

    #[test]
    fn nothing_is_said_where_the_processor_would_have_drawn_anyway() {
        let (_directory, folder) = folder();
        let system = Some(System::Windows);
        drop(held(&folder));
        put(&folder);
        let start = start(
            || Some(Some(held(&folder))),
            true,
            true,
            no_driver,
            |_, _, _| (way(false), None),
        )
        .expect("a start");
        let asks = Asks::default();
        assert!(say(LIST, system, asks, &start).is_some());
        assert_eq!(say(card_list::TRIED, system, asks, &start), None);
        let other = Start {
            driver: Some(Driver::of_windows(0x10de, [1, 0, 0, 0], "")),
            ..start
        };
        assert_eq!(say(LIST, system, asks, &other), None);
    }
}
