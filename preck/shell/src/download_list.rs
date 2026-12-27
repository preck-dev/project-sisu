// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The list of downloads: its rows, newest first, and the file that keeps them in the profile
//! (rules DL5, DL6, DL10 and DL13 of `docs/design/ux/downloads.md`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::download::{Entry, State};
use crate::strings::downloads as words;

/// How many rows the panel shows (rule DL6).
pub const PANEL_ROWS: usize = 5;

/// The name of the file in the profile folder.
pub const FILE: &str = "downloads.json";

/// The first number of a row of a private window. They are counted apart, so that the file in the
/// profile does not say how many private downloads there were.
pub const PRIVATE_IDS: u64 = 1 << 62;

/// What the file holds. `form` is the version of the layout, so that a later layout can say so.
#[derive(Debug, Deserialize, Serialize)]
struct Stored {
    form: u32,
    next_id: u64,
    entries: Vec<Entry>,
}

/// The downloads of the window.
#[derive(Debug, Default)]
pub struct List {
    /// Oldest first.
    entries: Vec<Entry>,
    next_id: u64,
    /// The file in the profile, if there is a profile folder (rule DL13).
    file: Option<PathBuf>,
    /// A download started in this window (rule DL5): the button is there from then on.
    started_here: bool,
    /// Something changed that the profile's file has not got yet.
    dirty: bool,
}

impl List {
    /// A list that lives in memory only.
    pub fn in_memory() -> Self {
        List {
            next_id: 1,
            ..List::default()
        }
    }

    /// The rows of private windows: in memory only, and never written (rule PV2 of
    /// `docs/design/ux/windows.md`).
    pub fn private() -> Self {
        List {
            next_id: PRIVATE_IDS,
            ..List::default()
        }
    }

    /// The list of a profile folder. A file that is not there, or that cannot be read, is an
    /// empty list: a list is a convenience, and a broken one is not worth a window that does not
    /// open. What was running when the window closed is stopped (rule DL10), and what waited for
    /// an answer is gone.
    pub fn open(folder: &Path) -> Self {
        let file = folder.join(FILE);
        let stored: Option<Stored> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        // A list of a newer form is left as it is: nothing is written to it in this run.
        let newer = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| value.get("form").and_then(serde_json::Value::as_u64))
            .is_some_and(|form| form > 1);
        if newer {
            return List::in_memory();
        }
        let mut list = List {
            next_id: 1,
            file: Some(file),
            ..List::default()
        };
        if let Some(stored) = stored {
            list.next_id = stored.next_id.max(1);
            list.entries = stored.entries;
            list.entries.retain(|entry| entry.state != State::Waiting);
            for entry in &mut list.entries {
                if matches!(entry.state, State::Running) {
                    entry.state = if entry.can_resume() {
                        State::Paused
                    } else {
                        State::Failed(words::STATE_STOPPED.to_string())
                    };
                }
                // The address that is asked for again was not kept: with the shown one the
                // file is asked for as far as the address goes (rule DL13).
                entry.ask_url = entry.url.clone();
                if !entry.url.starts_with("http") {
                    entry.repeatable = false;
                }
            }
            list.next_id = list
                .entries
                .iter()
                .map(|entry| entry.id + 1)
                .max()
                .unwrap_or(1)
                .max(list.next_id);
        }
        list
    }

    /// Writes the list, if it changed since the last write and there is a file for it. A write
    /// that fails is not an error of the window.
    pub fn save(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let Some(file) = &self.file else {
            return;
        };
        let stored = Stored {
            form: 1,
            next_id: self.next_id,
            entries: self.entries.clone(),
        };
        let Ok(text) = serde_json::to_string_pretty(&stored) else {
            return;
        };
        if let Some(folder) = file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        // Written beside, then put in its place, so that a window that is ended in the middle
        // of the write leaves the old list and not half of a new one.
        let temporary = file.with_extension("json.tmp");
        if std::fs::write(&temporary, text).is_ok() {
            let _ = std::fs::rename(&temporary, file);
        }
    }

    /// Takes a row in at the end (the newest) and answers its number. A download of the window
    /// makes the button appear (rule DL5).
    pub fn add(&mut self, mut entry: Entry) -> u64 {
        entry.id = self.next_id;
        if entry.started == 0 {
            entry.started = crate::history::now();
        }
        self.next_id += 1;
        self.started_here = true;
        self.dirty = true;
        let id = entry.id;
        self.entries.push(entry);
        id
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// A row to change. The list is written again at the next [`List::save`].
    pub fn get_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.dirty = true;
        self.entries.iter_mut().find(|entry| entry.id == id)
    }

    /// Takes a row off the list. The file stays (rule DL8).
    pub fn remove(&mut self, id: u64) -> Option<Entry> {
        let at = self.entries.iter().position(|entry| entry.id == id)?;
        self.dirty = true;
        Some(self.entries.remove(at))
    }

    /// Empties the list (rule DL13): the rows that are not running. A running download is not
    /// forgotten, or it would arrive with nobody to say so. The files stay where they are.
    pub fn clear(&mut self) {
        self.entries.retain(|entry| entry.state == State::Running);
        self.dirty = true;
    }

    /// Takes off the rows that started at or after `since` (everything for none), the ones that
    /// are not running, as [`List::clear`] does (rule CL2 of `docs/design/ux/history.md`). A row
    /// whose time was not written down is older than any time. Returns how many went.
    pub fn clear_since(&mut self, since: Option<u64>) -> usize {
        let before = self.entries.len();
        self.entries.retain(|entry| {
            entry.state == State::Running || since.is_some_and(|since| entry.started < since)
        });
        self.dirty |= self.entries.len() != before;
        before - self.entries.len()
    }

    /// Every row, newest first (rule DL7).
    pub fn all(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().rev()
    }

    /// The rows of the panel: the most recent, newest first (rule DL6).
    pub fn recent(&self) -> impl Iterator<Item = &Entry> {
        self.all().take(PANEL_ROWS)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// How many are going now.
    pub fn running(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.is_running())
            .count()
    }

    /// Whether the last one to end did not finish (the dot on the button, rule DL5).
    pub fn failed_last(&self) -> bool {
        self.entries
            .iter()
            .rev()
            .find(|entry| !entry.is_running() && entry.state != State::Waiting)
            .is_some_and(Entry::is_failed)
    }

    /// Whether the button is there (rule DL5): from the first download of this window.
    pub fn button_shown(&self) -> bool {
        self.started_here
    }

    /// The name of the button for a screen reader (rule DL5).
    pub fn button_name(&self) -> String {
        match self.running() {
            0 if self.failed_last() => words::BUTTON_FAILED.to_string(),
            0 => words::BUTTON.to_string(),
            1 => words::BUTTON_RUNNING_ONE.to_string(),
            count => words::fill(words::BUTTON_RUNNING, &[("count", &count.to_string())]),
        }
    }

    /// How far the running ones are, together: the fraction that fills the button, if every one
    /// of them knows its total.
    pub fn fraction(&self) -> Option<f32> {
        let running: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|entry| entry.is_running())
            .collect();
        if running.is_empty() || running.iter().any(|entry| entry.total.is_none()) {
            return None;
        }
        let total: u64 = running.iter().filter_map(|entry| entry.total).sum();
        if total == 0 {
            return None;
        }
        let received: u64 = running.iter().map(|entry| entry.received).sum();
        Some((received as f32 / total as f32).clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, state: State) -> Entry {
        Entry {
            id: 0,
            name: name.to_string(),
            folder: "/tmp".to_string(),
            url: format!("https://example.org/{name}"),
            ask_url: String::new(),
            host: "example.org".to_string(),
            state,
            received: 10,
            total: Some(100),
            accepts_ranges: true,
            validator: Some("\"v\"".to_string()),
            referrer: None,
            repeatable: true,
            started: 0,
        }
    }

    #[test]
    fn a_list_of_a_newer_form_is_left_as_it_is() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join(FILE);
        let newer = r#"{"form": 2, "something": "new"}"#;
        std::fs::write(&file, newer).expect("written");
        let mut list = List::open(folder.path());
        list.add(entry("a", State::Finished));
        list.save();
        assert_eq!(std::fs::read_to_string(&file).expect("kept"), newer);
    }

    #[test]
    fn the_newest_comes_first_and_the_panel_shows_five() {
        let mut list = List::in_memory();
        assert!(!list.button_shown());
        for number in 0..7 {
            list.add(entry(&format!("{number}.zip"), State::Finished));
        }
        assert!(list.button_shown());
        let names: Vec<_> = list.recent().map(|entry| entry.name.clone()).collect();
        assert_eq!(names, ["6.zip", "5.zip", "4.zip", "3.zip", "2.zip"]);
        assert_eq!(list.all().count(), 7);
        assert_eq!(list.get(1).map(|entry| entry.name.as_str()), Some("0.zip"));
    }

    #[test]
    fn the_button_says_how_many_are_going_and_whether_the_last_failed() {
        let mut list = List::in_memory();
        assert_eq!(list.button_name(), "Downloads");
        let a = list.add(entry("a", State::Running));
        assert_eq!(list.button_name(), "Downloads, 1 in progress");
        list.add(entry("b", State::Running));
        assert_eq!(list.button_name(), "Downloads, 2 in progress");
        assert_eq!(list.fraction(), Some(0.1));
        list.get_mut(a).expect("a row").state = State::Failed("x".to_string());
        list.clear();
        assert_eq!(list.len(), 1, "a running download is not forgotten");
        let b = list.all().next().expect("a row").id;
        list.get_mut(b).expect("a row").state = State::Failed("x".to_string());
        assert_eq!(list.button_name(), "Downloads, one did not finish");
        list.clear();
        assert!(list.is_empty());
        assert!(list.button_shown(), "the button stays for the session");
    }

    #[test]
    fn the_list_is_kept_in_the_profile_and_read_back() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let mut list = List::open(folder.path());
        assert!(list.is_empty());
        assert!(!list.button_shown(), "a list from before makes no button");
        let finished = list.add(entry("done.zip", State::Finished));
        let running = list.add(entry("going.zip", State::Running));
        let waiting = list.add(entry("waits.zip", State::Waiting));
        list.get_mut(running).expect("a row").received = 50;
        list.save();
        assert!(folder.path().join(FILE).is_file());

        let again = List::open(folder.path());
        assert!(!again.button_shown());
        assert_eq!(
            again.len(),
            2,
            "a download that waited for an answer is gone"
        );
        assert!(again.get(waiting).is_none());
        assert_eq!(
            again.get(finished).map(|row| row.state.clone()),
            Some(State::Finished)
        );
        // Resumable, so it is paused; with no validator it is failed.
        assert_eq!(
            again.get(running).map(|row| row.state.clone()),
            Some(State::Paused)
        );
        assert_eq!(again.get(running).map(|row| row.received), Some(50));

        let mut other = List::open(folder.path());
        let id = other.add(entry("new.zip", State::Finished));
        assert!(id > running && id > waiting, "a number is not given twice");
    }

    #[test]
    fn a_running_download_that_cannot_resume_is_stopped_at_the_next_start() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let mut list = List::open(folder.path());
        let mut row = entry("going.zip", State::Running);
        row.accepts_ranges = false;
        let id = list.add(row);
        list.save();
        let again = List::open(folder.path());
        assert_eq!(
            again.get(id).map(|row| row.state.clone()),
            Some(State::Failed("Stopped when the browser closed".to_string()))
        );
    }

    #[test]
    fn what_is_asked_for_again_is_not_written() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let mut list = List::open(folder.path());
        let mut row = entry("a.zip", State::Finished);
        row.ask_url = "https://example.org/a.zip?token=secret".to_string();
        row.referrer = Some("https://example.org/page?q=secret".to_string());
        list.add(row);
        list.save();
        let text = std::fs::read_to_string(folder.path().join(FILE)).expect("the file");
        assert!(!text.contains("secret"), "{text}");
    }

    #[test]
    fn a_broken_file_is_an_empty_list() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        std::fs::write(folder.path().join(FILE), "{ not json").expect("a file");
        assert!(List::open(folder.path()).is_empty());
    }
}
