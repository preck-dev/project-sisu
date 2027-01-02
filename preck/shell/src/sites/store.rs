// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The two files of the tiles in the profile: `sites.json` (what is pinned and what was
//! removed) and `site-icons.bin`. Each is written beside itself and then put in its place. A
//! file that cannot be read is left as it is, and nothing is written to it in that run (as for
//! the history).

use std::io::{self, Read};
use std::path::PathBuf;

use serde_json::{Value, json};

use super::icons::{self, Icons};
use super::{MAX_PINNED, MAX_REMOVED, Sites};

/// The names of the files in the profile.
pub const FILE: &str = "sites.json";
pub const ICONS_FILE: &str = "site-icons.bin";

/// The version of the form of `sites.json`. A file with another number is not read.
const FORM: u64 = 1;

/// The longest `sites.json` that is read: far more than the bounds of [`Sites`] allow.
const MAX_FILE: usize = 1024 * 1024;

/// A profile folder.
#[derive(Clone, Debug)]
pub struct Store {
    directory: PathBuf,
}

/// What opening the files of a profile found.
#[derive(Clone, Debug, Default)]
pub struct Opened {
    pub sites: Sites,
    pub icons: Icons,
    /// `sites.json` is there and could not be read.
    pub sites_unreadable: bool,
    /// `site-icons.bin` is there and could not be read.
    pub icons_unreadable: bool,
}

impl Store {
    pub fn new(directory: impl Into<PathBuf>) -> Store {
        Store {
            directory: directory.into(),
        }
    }

    /// The bytes of a file that is no longer than `most`; `None` when there is no file.
    fn read(&self, name: &str, most: usize) -> io::Result<Option<Vec<u8>>> {
        let file = match std::fs::File::open(self.directory.join(name)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take(most as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > most {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        Ok(Some(bytes))
    }

    pub fn open(&self) -> Opened {
        let mut opened = Opened::default();
        match self.read(FILE, MAX_FILE) {
            Ok(None) => {},
            Ok(Some(bytes)) => match parse(&bytes) {
                Some(sites) => opened.sites = sites,
                None => opened.sites_unreadable = true,
            },
            Err(_) => opened.sites_unreadable = true,
        }
        match self.read(ICONS_FILE, icons::MAX_FILE) {
            Ok(None) => {},
            Ok(Some(bytes)) => match Icons::from_file(&bytes) {
                Some(icons) => opened.icons = icons,
                None => opened.icons_unreadable = true,
            },
            Err(_) => opened.icons_unreadable = true,
        }
        opened
    }

    fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        std::fs::create_dir_all(&self.directory)?;
        let temporary = self.directory.join(format!("{name}.new"));
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, self.directory.join(name))
    }

    pub fn write_sites(&self, sites: &Sites) -> io::Result<()> {
        self.write(FILE, text_of(sites).as_bytes())
    }

    /// Writes the icons; with none, there is no file.
    pub fn write_icons(&self, icons: &Icons) -> io::Result<()> {
        if !icons.is_empty() {
            return self.write(ICONS_FILE, &icons.to_file());
        }
        match std::fs::remove_file(self.directory.join(ICONS_FILE)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// The text of `sites.json`.
fn text_of(sites: &Sites) -> String {
    let pinned: Vec<Value> = sites
        .pinned
        .iter()
        .map(|pin| json!({ "name": pin.name, "address": pin.address }))
        .collect();
    let value = json!({ "form": FORM, "pinned": pinned, "removed": sites.removed });
    let mut text = serde_json::to_string_pretty(&value).expect("the sites are plain data");
    text.push('\n');
    text
}

/// Reads `sites.json`. The bounds hold for a file that a person wrote too.
fn parse(bytes: &[u8]) -> Option<Sites> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    if value.get("form")?.as_u64()? != FORM {
        return None;
    }
    let list = |name: &str| match value.get(name) {
        None => Some(Vec::new()),
        Some(list) => list.as_array().cloned(),
    };
    let mut sites = Sites::default();
    for pin in list("pinned")? {
        let name = pin.get("name")?.as_str()?;
        let address = pin.get("address")?.as_str()?;
        // An address that is not one, or a repeat, is left out; so is what is over the bound.
        if sites.pinned.len() < MAX_PINNED {
            let _ = sites.pin(name, address);
        }
    }
    for site in list("removed")? {
        sites.removed.push(site.as_str()?.to_owned());
    }
    let extra = sites.removed.len().saturating_sub(MAX_REMOVED);
    sites.removed.drain(..extra);
    Some(sites)
}
