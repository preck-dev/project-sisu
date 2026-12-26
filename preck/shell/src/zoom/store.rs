// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The zoom of each site in the profile (rule PZ3 of `docs/design/ux/find-and-zoom.md`): one
//! readable file in the folder that `--profile` names. A change is written to a file beside it
//! that is then put in its place, so that a crash leaves the old file or the new one.
//!
//! A file that cannot be read is left exactly as it is, and nothing is written to it in that
//! run, as for the bookmarks (`bookmarks/store.rs`).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::{LEAST, MOST};

/// The name of the file in the profile.
pub const FILE: &str = "zoom.json";

/// The version of the form of the file. A file with another number is not read.
const FORM: u64 = 1;

/// A profile folder.
#[derive(Clone, Debug)]
pub struct Store {
    directory: PathBuf,
}

/// What opening the zoom of a profile found.
#[derive(Clone, Debug, Default)]
pub struct Opened {
    pub hosts: BTreeMap<String, f32>,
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
        self.directory.join(FILE)
    }

    /// Reads the zoom of the hosts. No file is no zoom.
    pub fn open(&self) -> Opened {
        let text = match std::fs::read_to_string(self.file()) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Opened::default(),
            Err(error) => {
                return Opened {
                    hosts: BTreeMap::new(),
                    unreadable: Some(error.to_string()),
                };
            },
        };
        match parse(&text) {
            Ok(hosts) => Opened {
                hosts,
                unreadable: None,
            },
            Err(why) => Opened {
                hosts: BTreeMap::new(),
                unreadable: Some(why),
            },
        }
    }

    /// Writes the zoom of the hosts.
    pub fn write(&self, hosts: &BTreeMap<String, f32>) -> io::Result<()> {
        std::fs::create_dir_all(&self.directory)?;
        let temporary = self.directory.join(format!("{FILE}.new"));
        std::fs::write(&temporary, text_of(hosts))?;
        std::fs::rename(&temporary, self.file())
    }
}

/// The text of the file: the hosts and their zoom in per cent, so that a person can read and
/// mend it.
pub fn text_of(hosts: &BTreeMap<String, f32>) -> String {
    let sites: Map<String, Value> = hosts
        .iter()
        .map(|(host, factor)| (host.clone(), json!(super::percent_of(*factor))))
        .collect();
    let value = json!({ "form": FORM, "sites": sites });
    let mut text = serde_json::to_string_pretty(&value).expect("zoom is plain data");
    text.push('\n');
    text
}

/// Reads the file's text. A text that is not the form is an error and is not read at all.
pub fn parse(text: &str) -> Result<BTreeMap<String, f32>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let object = value
        .as_object()
        .ok_or_else(|| "the file is not an object".to_owned())?;
    if object.get("form").and_then(Value::as_u64) != Some(FORM) {
        return Err("the file is of a form that this version does not read".to_owned());
    }
    let sites = object
        .get("sites")
        .and_then(Value::as_object)
        .ok_or_else(|| "\"sites\" is not an object".to_owned())?;
    let mut hosts = BTreeMap::new();
    for (host, percent) in sites {
        let percent = percent
            .as_u64()
            .ok_or_else(|| "the zoom of a site is not a number of per cent".to_owned())?;
        let factor = super::factor_of(u32::try_from(percent).unwrap_or(u32::MAX));
        if !(LEAST..=MOST).contains(&factor) {
            // The window prints this to its output: no host in it.
            return Err("the zoom of a site is outside 25% to 500%".to_owned());
        }
        hosts.insert(host.clone(), factor);
    }
    Ok(hosts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> BTreeMap<String, f32> {
        BTreeMap::from([
            ("example.org".to_owned(), 1.5),
            ("127.0.0.1".to_owned(), 0.67),
        ])
    }

    #[test]
    fn what_is_written_is_read_back() {
        let folder = tempfile::tempdir().expect("a folder");
        let store = Store::new(folder.path());
        assert!(store.open().hosts.is_empty());
        assert!(store.open().unreadable.is_none());
        store.write(&sample()).expect("written");
        let opened = store.open();
        assert_eq!(opened.unreadable, None);
        assert_eq!(opened.hosts, sample());
        assert!(!folder.path().join("zoom.json.new").exists());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_reported_and_left_alone() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join(FILE);
        std::fs::write(&file, "{ not json").unwrap();
        let opened = Store::new(folder.path()).open();
        assert!(opened.unreadable.is_some());
        assert!(opened.hosts.is_empty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
    }

    #[test]
    fn a_file_of_another_form_or_with_a_bad_zoom_is_not_read() {
        for text in [
            r#"{"form": 2, "sites": {}}"#,
            r#"{"sites": {}}"#,
            r#"{"form": 1, "sites": []}"#,
            r#"{"form": 1, "sites": {"example.org": "big"}}"#,
            r#"{"form": 1, "sites": {"example.org": 1000}}"#,
            r#"{"form": 1, "sites": {"example.org": 10}}"#,
            r#"[]"#,
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn the_error_of_a_bad_zoom_names_no_host() {
        for zoom in [r#""big""#, "900"] {
            let text = format!(r#"{{"form": 1, "sites": {{"quokka.example": {zoom}}}}}"#);
            let why = parse(&text).expect_err("not a zoom");
            assert!(why.starts_with("the zoom of a site "), "{why}");
            assert!(!why.contains("quokka"), "{why}");
        }
    }

    #[test]
    fn the_file_is_readable_by_a_person() {
        let text = text_of(&sample());
        assert!(text.contains("\"example.org\": 150"), "{text}");
        assert!(text.contains("\"127.0.0.1\": 67"), "{text}");
        assert!(text.ends_with('\n'));
    }
}
