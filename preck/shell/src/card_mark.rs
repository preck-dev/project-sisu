// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A file in the profile that is there while the graphics card is asked for its driver or
//! draws the pages (issue #2541; `card_start.rs` has the order).
//! A window that closes takes it away, and so does the end of the Windows session
//! (`session_end.rs`). One that says at a start that a run is drawing therefore says that the
//! program ended in another way while the card drew: that start draws the pages with the
//! processor, and the one after it takes the card again. After two such ends with no clean run
//! on the card between them the driver is left alone until its version changes.
//!
//! It holds whether a run is drawing, the number of those ends, and the driver's maker and
//! version, and nothing else.

use std::path::{Path, PathBuf};

const FILE: &str = "pages-on-the-card";

const DRAWING: &str = "drawing";
const ENDED: &str = "ended";

/// What the file says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    /// A run that has not ended as it should has the card.
    pub drawing: bool,
    /// The ends before the last clean run on the card, without the one that `drawing` says.
    pub ends: u32,
    /// The maker and version of the driver; empty where they are not known.
    pub driver: String,
}

/// The file in `folder`, if there is one. One that cannot be read, as after a write that was
/// cut short, says that a run was drawing.
pub fn read(folder: &Path) -> Option<Record> {
    let file = folder.join(FILE);
    if !file.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut lines = text.lines();
    Some(Record {
        drawing: lines.next() != Some(ENDED),
        ends: lines.next().and_then(|line| line.parse().ok()).unwrap_or(0),
        driver: lines.next().unwrap_or_default().to_string(),
    })
}

fn write(file: &Path, record: &Record) -> std::io::Result<()> {
    let state = if record.drawing { DRAWING } else { ENDED };
    std::fs::write(
        file,
        format!("{state}\n{}\n{}\n", record.ends, record.driver),
    )
}

/// Whether the program ended last time while the card drew the pages.
pub fn left_behind(folder: &Path) -> bool {
    read(folder).is_some_and(|record| record.drawing)
}

/// Forgets the ends that were counted: the person turned the card on again. A run that draws
/// on the card now keeps its note.
pub fn start_anew(folder: &Path) {
    let Some(record) = read(folder) else {
        return;
    };
    let file = folder.join(FILE);
    if !record.drawing {
        remove(&file);
    } else if let Err(error) = write(&file, &Record { ends: 0, ..record }) {
        note!("preck-shell: the note that the card draws stays: {error}");
    }
}

/// The file, while this run has it.
#[derive(Debug)]
pub struct Mark(PathBuf);

impl Mark {
    /// Notes that the card draws the pages in this run, if it does. If not, it keeps the count
    /// of earlier ends, and takes the file away where there is none. Only for the program that
    /// holds the folder, at its start: no thread may run yet, so its lines are written by
    /// `eprintln!` and not by `note!`, which starts one.
    pub fn put(folder: &Path, on_card: bool, ends: u32, driver: &str) -> Option<Mark> {
        let file = folder.join(FILE);
        if !on_card && ends == 0 {
            if let Err(error) = delete(&file) {
                eprintln!("preck-shell: the note that the card draws stays: {error}");
            }
            return None;
        }
        let record = Record {
            drawing: on_card,
            ends,
            driver: driver.to_string(),
        };
        match write(&file, &record) {
            Ok(()) => on_card.then_some(Mark(file)),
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

/// Takes the file away. One that is not there is no error.
fn delete(file: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(file) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// [`delete`] while the window is open.
pub(crate) fn remove(file: &Path) {
    if let Err(error) = delete(file) {
        note!("preck-shell: the note that the card draws stays: {error}");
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
        Mark::put(folder, true, 1, "a driver")
            .expect("a mark")
            .take_away();
        assert!(!left_behind(folder));

        // One that does not, also when what holds the mark is dropped.
        drop(Mark::put(folder, true, 0, "").expect("a mark"));
        assert!(left_behind(folder));

        // The next run draws with the processor, and the one after that finds nothing.
        assert!(Mark::put(folder, false, 0, "").is_none());
        assert!(read(folder).is_none());
    }

    #[test]
    fn the_count_stays_until_the_card_is_turned_on_again() {
        let folder = tempfile::tempdir().expect("a folder");
        let folder = folder.path();
        assert!(Mark::put(folder, false, 2, "Intel 1.2.3.4").is_none());
        assert!(!left_behind(folder));
        let kept = Record {
            drawing: false,
            ends: 2,
            driver: "Intel 1.2.3.4".to_string(),
        };
        assert_eq!(read(folder), Some(kept.clone()));
        start_anew(folder);
        assert_eq!(read(folder), None);

        // The run that draws now goes on being noted.
        drop(Mark::put(folder, true, 1, "Intel 1.2.3.4"));
        start_anew(folder);
        let drawing = Record {
            drawing: true,
            ends: 0,
            ..kept
        };
        assert_eq!(read(folder), Some(drawing));
    }
}
