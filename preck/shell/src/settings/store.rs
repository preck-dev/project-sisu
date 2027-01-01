// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The settings in the profile (rule EN2 of `docs/design/ux/settings.md`): one readable file in
//! the folder that `--profile` names, which holds the mode, the values that differ from the usual
//! ones, the keys that were changed, two of the three lists and what the profile remembers of how
//! it was made (rule EN4). A change is written when it is made (rule EN3).
//!
//! The third list, the sites where blocking is off, stays in the file that the site button
//! writes (`switch.rs`): it was there first, and two files for one list would differ.
//!
//! **What happens when the file cannot be read** (follow-up 18 of the specification, which
//! recommends saying so on the page, keeping the file and deleting nothing at close): the
//! browser starts with the usual values, the file is left exactly as it is, nothing is written to
//! it in that run, and the page says so ([`Opened::unreadable`]). Nothing is deleted at close by
//! this browser today; when something is, a run with an unreadable file must not.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::profile::{Answer, Context, Lists, Made, Profile, TakenBackNote};
use super::proxy;
use super::tree::Mode;
use crate::tab::saved::{SavedTabs, read_windows, text_of_windows};

/// The name of the file in the profile.
pub const SETTINGS_FILE: &str = "settings.json";

/// The name of the file that holds the address of the tab of last time.
pub const LAST_TABS_FILE: &str = "last-tabs.txt";

/// The tabs that the next start opens, once, because the window asked to be started again
/// (issue #1032). In the form of [`LAST_TABS_FILE`].
pub const AFTER_RESTART_FILE: &str = "tabs-after-restart.txt";

/// The version of the form of the file. A file with another number is not read.
const FORM: u64 = 1;

/// A profile folder.
#[derive(Clone, Debug)]
pub struct Store {
    directory: PathBuf,
}

/// What opening the settings of a profile found.
#[derive(Clone, Debug)]
pub struct Opened {
    pub profile: Profile,
    /// The file is there and could not be read. Nothing is written to it in this run.
    pub unreadable: Option<String>,
}

impl Store {
    pub fn new(directory: impl Into<PathBuf>) -> Store {
        Store {
            directory: directory.into(),
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    fn file(&self) -> PathBuf {
        self.directory.join(SETTINGS_FILE)
    }

    /// Reads the settings. No file is a new profile of this release; a file that cannot be read
    /// is a profile of the usual values, left as it is.
    pub fn open(&self, context: &Context) -> Opened {
        let text = match std::fs::read_to_string(self.file()) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Opened {
                    profile: Profile::new(context),
                    unreadable: None,
                };
            },
            Err(error) => {
                return Opened {
                    profile: Profile::new(context),
                    unreadable: Some(error.to_string()),
                };
            },
        };
        match parse(&text, context) {
            Ok(profile) => Opened {
                profile,
                unreadable: None,
            },
            Err(why) => Opened {
                profile: Profile::new(context),
                unreadable: Some(why),
            },
        }
    }

    /// Writes the settings, so that a file is never left half written: it is written beside the
    /// file and put in its place.
    pub fn write(&self, profile: &Profile) -> io::Result<()> {
        std::fs::create_dir_all(&self.directory)?;
        let temporary = self.directory.join(format!("{SETTINGS_FILE}.new"));
        std::fs::write(&temporary, text_of(profile))?;
        std::fs::rename(&temporary, self.file())
    }

    /// The tabs of last time (setting `startup.open`) and their groups, of each window.
    pub fn last_tabs(&self) -> Vec<SavedTabs> {
        std::fs::read_to_string(self.directory.join(LAST_TABS_FILE))
            .map(|text| read_windows(&text))
            .unwrap_or_default()
    }

    /// Takes the file of the tabs of last time away: while the setting `startup.open` does not
    /// ask for them, nothing of the tabs is kept on disk.
    pub fn clear_last_tabs(&self) -> io::Result<()> {
        self.remove(LAST_TABS_FILE)
    }

    pub fn write_last_tabs(&self, windows: &[SavedTabs]) -> io::Result<()> {
        self.write_tabs(LAST_TABS_FILE, windows)
    }

    /// Whether the next start has tabs to open because the window asked for it.
    pub fn has_tabs_after_restart(&self) -> bool {
        self.directory.join(AFTER_RESTART_FILE).is_file()
    }

    pub fn write_tabs_after_restart(&self, windows: &[SavedTabs]) -> io::Result<()> {
        self.write_tabs(AFTER_RESTART_FILE, windows)
    }

    pub fn clear_tabs_after_restart(&self) -> io::Result<()> {
        self.remove(AFTER_RESTART_FILE)
    }

    /// The tabs to open after a restart, which are given once: the file is removed first, and
    /// if that fails nothing is given, so that no later start opens them again.
    pub fn take_tabs_after_restart(&self) -> Option<Vec<SavedTabs>> {
        let text = std::fs::read_to_string(self.directory.join(AFTER_RESTART_FILE)).ok()?;
        if let Err(error) = self.clear_tabs_after_restart() {
            note!("preck-shell: the file of the tabs could not be removed: {error}");
            return None;
        }
        Some(read_windows(&text))
    }

    fn remove(&self, name: &str) -> io::Result<()> {
        match std::fs::remove_file(self.directory.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn write_tabs(&self, name: &str, windows: &[SavedTabs]) -> io::Result<()> {
        std::fs::create_dir_all(&self.directory)?;
        let temporary = self.directory.join(format!("{name}.new"));
        std::fs::write(&temporary, text_of_windows(windows))?;
        std::fs::rename(&temporary, self.directory.join(name))
    }
}

fn text_of(profile: &Profile) -> String {
    let answers: Vec<Value> = profile
        .lists
        .answers
        .iter()
        .map(|a| {
            let mut row = json!({"host": a.host, "what": a.what, "state": a.state});
            if let Some(day) = &a.last_use {
                row["last_use"] = json!(day);
            }
            if let Some(source) = &a.source {
                row["source"] = json!(source);
            }
            row
        })
        .collect();
    let taken_back: Vec<Value> = profile
        .lists
        .taken_back
        .iter()
        .map(|n| json!({"host": n.host, "what": n.what, "day": n.day}))
        .collect();
    let value = json!({
        "form": FORM,
        "mode": profile.mode.id(),
        "values": profile.own,
        "keys": profile.keys,
        "lists": {
            "site_data.keep_for_sites": profile.lists.keep,
            "cookies.third_party_sites": profile.lists.excepted,
            "windows.popup_sites": profile.lists.popups,
            "the answers": answers,
            "taken back": taken_back,
            "network.proxy_bypass": profile.lists.bypass,
        },
        "made": {
            "updates.automatic": profile.made.checks.0,
            "blocking.update_lists": profile.made.checks.1,
            "older": profile.made.older,
            "asked": profile.made.asked,
        },
    });
    let mut text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_owned());
    text.push('\n');
    text
}

fn strings_of(value: Option<&Value>, what: &str) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    value
        .as_array()
        .ok_or_else(|| format!("{what} is not a list"))?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{what} holds something that is not text"))
        })
        .collect()
}

fn parse(text: &str, context: &Context) -> Result<Profile, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let object = value.as_object().ok_or("the file is not an object")?;
    if object.get("form").and_then(Value::as_u64) != Some(FORM) {
        return Err("the file is in a form that this version does not know".to_owned());
    }
    let mode = object
        .get("mode")
        .and_then(Value::as_str)
        .and_then(Mode::from_id)
        .ok_or("the protection mode is missing or is not one of the two")?;
    let mut own = BTreeMap::new();
    if let Some(values) = object.get("values") {
        for (name, value) in values.as_object().ok_or("values is not an object")? {
            // A damaged palette, light-or-dark choice or search engine falls back to the usual
            // one by itself, and takes nothing else with it.
            if matches!(
                name.as_str(),
                "appearance.palette" | "appearance.theme" | "search.engine"
            ) {
                let known = value.as_str().filter(|value| {
                    let values = context.values_of(super::tree::thing(name));
                    values.iter().any(|(stored, _)| stored == value)
                });
                if let Some(known) = known {
                    own.insert(name.clone(), known.to_owned());
                }
                continue;
            }
            let value = value.as_str().ok_or("a value is not text")?;
            // Rule XP3 of `docs/design/proxy.md`: a choice of the proxy that is not known is
            // a file that cannot be read, never a direct connection.
            if name == proxy::CHOICE &&
                ![proxy::NONE, proxy::SYSTEM, proxy::MANUAL].contains(&value)
            {
                return Err("the proxy setting is not one that this version knows".to_owned());
            }
            own.insert(name.clone(), value.to_owned());
        }
    }
    let mut keys = BTreeMap::new();
    if let Some(changed) = object.get("keys") {
        for (name, value) in changed.as_object().ok_or("keys is not an object")? {
            keys.insert(
                name.clone(),
                strings_of(Some(value), "the keys of a command")?,
            );
        }
    }
    let lists = object.get("lists").and_then(Value::as_object);
    let empty = Map::new();
    let lists = lists.unwrap_or(&empty);
    let mut answers = Vec::new();
    if let Some(rows) = lists.get("the answers") {
        for row in rows.as_array().ok_or("the answers are not a list")? {
            let field = |name: &str| {
                row.get(name)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| format!("an answer has no {name}"))
            };
            answers.push(Answer {
                host: field("host")?,
                what: field("what")?,
                state: field("state")?,
                last_use: row
                    .get("last_use")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                source: row.get("source").and_then(Value::as_str).map(str::to_owned),
            });
        }
    }
    let mut taken_back = Vec::new();
    if let Some(rows) = lists.get("taken back") {
        for row in rows
            .as_array()
            .ok_or("the notes of what was taken back are not a list")?
        {
            let field = |name: &str| {
                row.get(name)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| format!("a note of what was taken back has no {name}"))
            };
            taken_back.push(TakenBackNote {
                host: field("host")?,
                what: field("what")?,
                day: field("day")?,
            });
        }
    }
    let made = object.get("made").and_then(Value::as_object);
    let flag = |name: &str, otherwise: bool| {
        made.and_then(|made| made.get(name))
            .and_then(Value::as_bool)
            .unwrap_or(otherwise)
    };
    Ok(Profile {
        mode,
        own,
        lists: Lists {
            keep: strings_of(lists.get("site_data.keep_for_sites"), "the sites to keep")?,
            off_sites: Vec::new(),
            excepted: strings_of(
                lists.get("cookies.third_party_sites"),
                "the sites where embedded sites are allowed",
            )?,
            popups: strings_of(
                lists.get("windows.popup_sites"),
                "the sites that may open tabs",
            )?,
            answers,
            taken_back,
            bypass: strings_of(
                lists.get("network.proxy_bypass"),
                "the sites that do not use the proxy",
            )?,
        },
        keys,
        fixed: BTreeMap::new(),
        made: Made {
            checks: (
                flag("updates.automatic", context.release_checks.0),
                flag("blocking.update_lists", context.release_checks.1),
            ),
            older: flag("older", false),
            asked: flag("asked", false),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::profile::change;

    fn store() -> (tempfile::TempDir, Store) {
        let directory = tempfile::tempdir().expect("a temporary folder");
        let store = Store::new(directory.path().join("profile"));
        (directory, store)
    }

    #[test]
    fn no_file_is_a_new_profile_with_the_usual_value_of_everything() {
        let (_directory, store) = store();
        let context = Context::model();
        let opened = store.open(&context);
        assert!(opened.unreadable.is_none());
        assert_eq!(opened.profile, Profile::new(&context));
    }

    #[test]
    fn a_damaged_palette_is_fjord_and_takes_nothing_else_with_it() {
        let (_directory, store) = store();
        let context = Context::model();
        let kept = change(
            &context,
            &Profile::new(&context),
            "appearance.palette",
            "birch",
        )
        .after;
        store.write(&kept).expect("written");
        assert_eq!(store.open(&context).profile, kept);
        for damaged in ["\"Birch\"", "\"\"", "7", "null", "[\"birch\"]"] {
            std::fs::write(
                store.directory().join(SETTINGS_FILE),
                format!(
                    "{{\"form\": 1, \"mode\": \"privacy-first\", \"values\": \
                     {{\"appearance.palette\": {damaged}, \"appearance.theme\": {damaged}, \
                     \"startup.open\": \"last_tabs\"}}}}"
                ),
            )
            .expect("written");
            let opened = store.open(&context);
            assert_eq!(opened.unreadable, None, "{damaged}");
            let profile = opened.profile;
            assert_eq!(profile.in_force(&context, "appearance.palette"), "fjord");
            assert_eq!(profile.in_force(&context, "appearance.theme"), "system");
            assert_eq!(profile.in_force(&context, "startup.open"), "last_tabs");
        }
    }

    /// The restart test of the issue: a setting is changed and written, the settings are opened
    /// again as a new run would open them, and the setting is kept.
    #[test]
    fn a_setting_that_was_changed_is_kept_after_a_restart() {
        let (_directory, store) = store();
        let context = Context::model();
        let mut profile = Profile::new(&context);
        profile = change(&context, &profile, "appearance.theme", "dark").after;
        profile = change(&context, &profile, "startup.open", "last_tabs").after;
        profile.mode = Mode::PrivacyFirst;
        profile.lists.keep = vec!["example.org".to_owned()];
        profile
            .keys
            .insert("tab.new".to_owned(), vec!["Ctrl+L".to_owned()]);
        profile.made.asked = true;
        store.write(&profile).expect("written");
        let again = store.open(&context);
        assert!(again.unreadable.is_none());
        assert_eq!(again.profile, profile);
        assert_eq!(again.profile.in_force(&context, "appearance.theme"), "dark");
    }

    #[test]
    fn only_what_differs_from_the_usual_value_is_written() {
        let (_directory, store) = store();
        let context = Context::model();
        store.write(&Profile::new(&context)).expect("written");
        let text = std::fs::read_to_string(store.directory().join(SETTINGS_FILE)).expect("a file");
        let value: Value = serde_json::from_str(&text).expect("readable");
        assert_eq!(value["values"], json!({}));
        assert_eq!(value["keys"], json!({}));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_as_it_is_and_the_usual_values_are_used() {
        let (_directory, store) = store();
        std::fs::create_dir_all(store.directory()).expect("a folder");
        let path = store.directory().join(SETTINGS_FILE);
        std::fs::write(&path, "{ this is not json").expect("a file");
        let context = Context::model();
        let opened = store.open(&context);
        assert!(opened.unreadable.is_some());
        assert_eq!(opened.profile, Profile::new(&context));
        // Opening it again does not change it, and nothing deletes it.
        assert_eq!(
            std::fs::read_to_string(&path).expect("kept"),
            "{ this is not json"
        );
    }

    #[test]
    fn a_file_in_a_form_this_version_does_not_know_is_not_read() {
        let (_directory, store) = store();
        std::fs::create_dir_all(store.directory()).expect("a folder");
        std::fs::write(
            store.directory().join(SETTINGS_FILE),
            r#"{"form": 2, "mode": "user-friendly"}"#,
        )
        .expect("a file");
        let opened = store.open(&Context::model());
        assert!(opened.unreadable.is_some_and(|why| why.contains("form")));
        for bad in [
            r#"{"form": 1, "mode": "both"}"#,
            r#"{"form": 1, "mode": "user-friendly", "values": []}"#,
            r#"[1]"#,
            r#"{"form": 1, "mode": "user-friendly", "keys": {"a": [1]}}"#,
        ] {
            std::fs::write(store.directory().join(SETTINGS_FILE), bad).expect("a file");
            assert!(store.open(&Context::model()).unreadable.is_some(), "{bad}");
        }
    }

    #[test]
    fn the_tabs_of_last_time_are_kept_one_to_a_line() {
        let (_directory, store) = store();
        assert!(store.last_tabs().is_empty());
        let tabs = SavedTabs::read("https://example.org/\nhttps://example.net/\n");
        store
            .write_last_tabs(std::slice::from_ref(&tabs))
            .expect("written");
        assert_eq!(
            std::fs::read_to_string(store.directory().join(LAST_TABS_FILE)).expect("the file"),
            "https://example.org/\nhttps://example.net/\n"
        );
        assert_eq!(store.last_tabs(), [tabs]);
    }

    #[test]
    fn the_tabs_for_after_a_restart_are_given_once() {
        let (_directory, store) = store();
        assert!(!store.has_tabs_after_restart());
        assert_eq!(store.take_tabs_after_restart(), None);
        let tabs = SavedTabs::read("https://example.org/\n");
        store
            .write_tabs_after_restart(std::slice::from_ref(&tabs))
            .expect("written");
        assert!(store.has_tabs_after_restart());
        // The file of the setting `startup.open` is another one.
        assert!(store.last_tabs().is_empty());
        assert_eq!(store.take_tabs_after_restart(), Some(vec![tabs]));
        assert!(!store.has_tabs_after_restart());
        assert_eq!(store.take_tabs_after_restart(), None);
    }

    #[test]
    fn a_profile_remembers_how_it_was_made() {
        let (_directory, store) = store();
        let mut release = Context::model();
        release.release_checks = (true, false);
        let profile = Profile::new(&release);
        store.write(&profile).expect("written");
        // A later release, whose defaults differ, does not change what the profile was made with
        // (rule EN5).
        let mut later = Context::model();
        later.release_checks = (false, true);
        let opened = store.open(&later);
        assert_eq!(opened.profile.made.checks, (true, false));
    }
}
