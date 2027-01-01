// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The count behind the line of the new tab page, "Blocked in the last 7 days: 214 requests."
//! (section 5.5 of the UX direction, rule EG5 of `docs/design/ux/settings.md`).
//!
//! It keeps one number for each of the last seven days and nothing else: no address, no name of a
//! site, no time of day. With a profile the numbers are in `blocked-count.json` there; without one
//! they last as long as the window. Nothing is sent anywhere. While the switch of Settings is
//! off, nothing is counted and the numbers that were kept are removed.
//!
//! The design's line also says "on 37 sites". A site can only be counted once over several days
//! if its name, or something made from it, is kept, so the line leaves the sites out.
//!
//! A file that cannot be read is left exactly as it is, and nothing is written to it in that run,
//! as for the zoom (`zoom/store.rs`).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use preck_blocker::policy::counted;
use serde_json::{Map, Value, json};

use crate::site_state::Seen;
use crate::strings;

/// The name of the file in the profile.
pub const FILE: &str = "blocked-count.json";

/// The version of the form of the file. A file with another number is not read.
const FORM: u64 = 1;

/// The days that the line counts: today and the six before it.
const DAYS: u64 = 7;

/// At least this long between two writes while requests are being stopped.
const BETWEEN_WRITES: Duration = Duration::from_secs(2);

/// The number of today, in days since 1970 (UTC).
pub fn today() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() / (24 * 60 * 60))
}

/// Whether `day` is one of the seven that end with `today`.
fn recent(day: u64, today: u64) -> bool {
    day <= today && today - day < DAYS
}

#[derive(Debug)]
pub struct BlockedDays {
    /// The requests stopped, by the number of the day.
    days: BTreeMap<u64, u64>,
    /// The switch of Settings.
    on: bool,
    file: Option<PathBuf>,
    /// The file is there and could not be read: it is not touched in this run.
    unreadable: bool,
    /// There is something that the file does not have yet.
    changed: bool,
    written: Option<Instant>,
}

impl BlockedDays {
    /// The count of a profile folder, or of none. `on` is the switch of Settings.
    pub fn open(profile: Option<&Path>, on: bool) -> BlockedDays {
        let file = profile.map(|folder| folder.join(FILE));
        let mut this = BlockedDays {
            days: BTreeMap::new(),
            on: true,
            file,
            unreadable: false,
            changed: false,
            written: None,
        };
        if let Some(file) = &this.file {
            match std::fs::read_to_string(file) {
                Ok(text) => match parse(&text) {
                    Some(days) => this.days = days,
                    None => this.unreadable = true,
                },
                Err(error) if error.kind() == io::ErrorKind::NotFound => {},
                Err(_) => this.unreadable = true,
            }
            if this.unreadable {
                note!(
                    "preck-shell: the count of blocked requests could not be read, and is left \
                     as it is"
                );
            }
        }
        this.switch(on);
        this
    }

    /// The switch of Settings was set. Off removes what was kept.
    pub fn switch(&mut self, on: bool) {
        self.on = on;
        if on {
            return;
        }
        self.days.clear();
        self.changed = false;
        if let Some(file) = self.file.as_ref().filter(|_| !self.unreadable) &&
            let Err(error) = std::fs::remove_file(file) &&
            error.kind() != io::ErrorKind::NotFound
        {
            note!("preck-shell: the count of blocked requests was not removed: {error}");
        }
    }

    /// What the engine said of a tab's page: a stop that is counted adds to today's number
    /// (the rules of `preck_blocker::policy::counted`, as for the total of all tabs).
    pub fn see(&mut self, seen: &Seen, today: u64) {
        let &Seen::Answered { cause, answer, .. } = seen else {
            return;
        };
        let stopped = u64::from(counted(cause, answer).in_total);
        if !self.on || stopped == 0 {
            return;
        }
        self.days.retain(|day, _| recent(*day, today));
        *self.days.entry(today).or_default() += stopped;
        self.changed = true;
    }

    /// The requests stopped in the seven days that end with `today`.
    pub fn total(&self, today: u64) -> u64 {
        self.days
            .iter()
            .filter(|(day, _)| recent(**day, today))
            .map(|(_, count)| count)
            .sum()
    }

    /// The line of the new tab page, if it has one. A browser that blocks nothing and has
    /// counted nothing has none: a line that said "0" would claim a protection that is not there.
    pub fn line(&self, blocks: bool, today: u64) -> Option<String> {
        let total = self.total(today);
        (self.on && (blocks || total > 0)).then(|| strings::blocked_in_seven_days(total))
    }

    /// The number of the new tab page's card, if the card has something to say.
    pub fn card(&self, blocks: bool, today: u64) -> Option<u64> {
        let total = self.total(today);
        (self.on && blocks && total > 0).then_some(total)
    }

    /// Writes the file if there is something new and the last write is not just now.
    pub fn save_soon(&mut self) {
        if self
            .written
            .is_none_or(|written| written.elapsed() >= BETWEEN_WRITES)
        {
            self.save();
        }
    }

    /// Writes the file if there is something new.
    pub fn save(&mut self) {
        if !self.changed || self.unreadable {
            return;
        }
        let Some(file) = &self.file else {
            return;
        };
        self.changed = false;
        self.written = Some(Instant::now());
        if let Err(error) = write(file, &self.days) {
            note!("preck-shell: the count of blocked requests was not written: {error}");
        }
    }
}

/// What was stopped since the last write is written when the window closes.
impl Drop for BlockedDays {
    fn drop(&mut self) {
        self.save();
    }
}

/// Writes beside the file and puts it in its place, so that a crash leaves the old or the new.
fn write(file: &Path, days: &BTreeMap<u64, u64>) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let days: Map<String, Value> = days
        .iter()
        .map(|(day, count)| (day.to_string(), json!(count)))
        .collect();
    let temporary = file.with_extension("json.new");
    std::fs::write(
        &temporary,
        format!("{}\n", json!({ "form": FORM, "days": days })),
    )?;
    std::fs::rename(&temporary, file)
}

fn parse(text: &str) -> Option<BTreeMap<u64, u64>> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("form")?.as_u64()? != FORM {
        return None;
    }
    value
        .get("days")?
        .as_object()?
        .iter()
        .map(|(day, count)| Some((day.parse().ok()?, count.as_u64()?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use preck_blocker::policy::Cause;
    use preck_blocker::{Answer, RequestKind};

    use super::*;

    fn request(answer: Answer, address: &str) -> Seen {
        Seen::Answered {
            document: None,
            cause: Cause::Page,
            answer,
            kind: RequestKind::Script,
            address: address.to_owned(),
        }
    }

    fn stop() -> Seen {
        request(Answer::Stop, "https://ads.tracker.example/banner.js?user=7")
    }

    #[test]
    fn the_file_keeps_days_and_numbers_and_nothing_of_a_request() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut count = BlockedDays::open(Some(folder.path()), true);
        count.see(&stop(), 20_000);
        count.see(&stop(), 20_000);
        count.see(&request(Answer::LetGo, "https://example.org/a.css"), 20_000);
        count.see(&Seen::NewDocument((1, 1)), 20_000);
        count.save();
        let text = std::fs::read_to_string(folder.path().join(FILE)).expect("written");
        // Compared as values: the order of the two keys depends on how serde_json is built.
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&text).expect("JSON"),
            serde_json::json!({ "days": { "20000": 2 }, "form": 1 })
        );
        assert_eq!(std::fs::read_dir(folder.path()).expect("listed").count(), 1);
    }

    #[test]
    fn seven_days_are_counted_and_older_ones_are_dropped() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut count = BlockedDays::open(Some(folder.path()), true);
        for day in 100..108 {
            count.see(&stop(), day);
        }
        assert_eq!(count.total(107), 7, "day 100 is eight days back");
        assert_eq!(count.total(108), 6);
        assert_eq!(count.total(114), 0);
        assert_eq!(count.days.len(), 7, "the eighth day is not kept");
    }

    #[test]
    fn the_numbers_are_there_in_the_next_window() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut count = BlockedDays::open(Some(folder.path()), true);
        count.see(&stop(), 5);
        // Dropping the window writes what is left.
        drop(count);
        let again = BlockedDays::open(Some(folder.path()), true);
        assert_eq!(again.total(5), 1);
    }

    #[test]
    fn switched_off_it_counts_nothing_and_keeps_nothing() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut count = BlockedDays::open(Some(folder.path()), true);
        count.see(&stop(), 5);
        count.save();
        count.switch(false);
        assert!(!folder.path().join(FILE).exists());
        count.see(&stop(), 5);
        count.save();
        assert!(!folder.path().join(FILE).exists());
        assert_eq!(count.line(true, 5), None);
        count.switch(true);
        assert_eq!(count.total(5), 0);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_as_it_is() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join(FILE);
        std::fs::write(&file, "not the form").expect("written");
        let mut count = BlockedDays::open(Some(folder.path()), true);
        count.see(&stop(), 5);
        count.save();
        count.switch(false);
        assert_eq!(
            std::fs::read_to_string(&file).expect("still there"),
            "not the form"
        );
    }

    #[test]
    fn the_card_is_there_only_with_something_to_say() {
        let mut count = BlockedDays::open(None, true);
        assert_eq!(count.card(true, 5), None);
        count.see(&stop(), 5);
        assert_eq!(count.card(true, 5), Some(1));
        assert_eq!(count.card(false, 5), None);
        count.switch(false);
        assert_eq!(count.card(true, 5), None);
    }

    #[test]
    fn the_line_says_what_was_counted() {
        let mut count = BlockedDays::open(None, true);
        assert_eq!(count.line(false, 5), None);
        assert_eq!(
            count.line(true, 5).as_deref(),
            Some("Blocked in the last 7 days: 0 requests.")
        );
        count.see(&stop(), 5);
        assert_eq!(
            count.line(false, 5).as_deref(),
            Some("Blocked in the last 7 days: 1 request.")
        );
    }
}
