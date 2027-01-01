// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One download, as the window knows it: its name, where it goes, how far it is, what can be
//! done with it (rules DL2, DL4, DL8, DL9 and DL12 of `docs/design/ux/downloads.md`).
//!
//! Nothing here needs the window or the engine, so the rules are tested on any system.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::strings::downloads as words;

/// What a download is doing.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum State {
    /// The person has to choose to save it first (rule DL3). Nothing is fetched.
    Waiting,
    Running,
    /// Stopped by the person; `name.part` is kept.
    Paused,
    Finished,
    /// The words say why, in the form of [`words::STATE_FAILED`].
    Failed(String),
    Cancelled,
}

/// What a button of a row does (rule DL8).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Action {
    Save,
    Pause,
    Resume,
    Cancel,
    Retry,
    Open,
    ShowInFolder,
    Remove,
}

impl Action {
    /// The label of the button.
    pub fn label(self) -> &'static str {
        match self {
            Action::Save => words::SAVE,
            Action::Pause => words::PAUSE,
            Action::Resume => words::RESUME,
            Action::Cancel => words::CANCEL,
            Action::Retry => words::RETRY,
            Action::Open => words::OPEN,
            Action::ShowInFolder => words::SHOW_IN_FOLDER,
            Action::Remove => words::REMOVE,
        }
    }
}

/// A download: one row of the list. It is what `downloads.json` keeps (rule DL13).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Never given twice in a list.
    pub id: u64,
    /// The name of the file, without a folder.
    pub name: String,
    /// The folder it goes to, as text.
    pub folder: String,
    /// The address, without a user name, a query or a fragment (rule DL13).
    pub url: String,
    /// The address that the file is asked for again: as it was, with its query. It is in
    /// memory only, and is not written to `downloads.json`.
    #[serde(skip)]
    pub ask_url: String,
    /// The host it came from.
    pub host: String,
    pub state: State,
    pub received: u64,
    pub total: Option<u64>,
    /// The server said it takes ranges (rule DL9).
    pub accepts_ranges: bool,
    /// `ETag`, or else `Last-Modified`, of the first answer.
    pub validator: Option<String>,
    /// The page the file was first asked from; said again when it is asked for again.
    #[serde(skip)]
    pub referrer: Option<String>,
    /// Asked for with `GET`, so that it can be asked for again.
    pub repeatable: bool,
    /// When the row was added, in seconds since 1 January 1970; 0 for a row that was kept before
    /// the time was written down (rule CL2 of `docs/design/ux/history.md`).
    #[serde(default)]
    pub started: u64,
}

impl Entry {
    /// The file that the download ends as.
    pub fn path(&self) -> PathBuf {
        Path::new(&self.folder).join(&self.name)
    }

    /// The file while it arrives (rule DL4).
    pub fn part_path(&self) -> PathBuf {
        part_path(&self.path())
    }

    /// Whether a transfer that stopped can go on from where it ended (rule DL9).
    pub fn can_resume(&self) -> bool {
        self.repeatable && self.accepts_ranges && self.validator.is_some() && self.received > 0
    }

    /// Whether the transfer is going now, or waits for an answer.
    pub fn is_running(&self) -> bool {
        self.state == State::Running
    }

    /// Whether it ended without the whole file.
    pub fn is_failed(&self) -> bool {
        matches!(self.state, State::Failed(_))
    }

    /// The buttons of the row, in order (rule DL8).
    pub fn actions(&self) -> Vec<Action> {
        match &self.state {
            State::Waiting => vec![Action::Save, Action::Cancel],
            State::Running
                if self.repeatable && self.accepts_ranges && self.validator.is_some() =>
            {
                vec![Action::Pause, Action::Cancel]
            },
            State::Running => vec![Action::Cancel],
            State::Paused => {
                if self.can_resume() {
                    vec![Action::Resume, Action::Cancel]
                } else if self.repeatable {
                    vec![Action::Retry, Action::Cancel]
                } else {
                    vec![Action::Cancel]
                }
            },
            State::Finished => vec![Action::Open, Action::ShowInFolder, Action::Remove],
            State::Failed(_) | State::Cancelled => {
                let mut actions = Vec::new();
                if self.can_resume() && self.state != State::Cancelled {
                    actions.push(Action::Resume);
                }
                if self.repeatable {
                    actions.push(Action::Retry);
                }
                actions.push(Action::Remove);
                actions
            },
        }
    }

    /// What the row says of its state (rule DL6).
    pub fn state_words(&self) -> String {
        let received = human_size(self.received);
        let total = self.total.map(human_size);
        match (&self.state, total) {
            (State::Waiting, _) => words::STATE_WAITING.to_string(),
            (State::Running, Some(total)) => words::fill(
                words::STATE_RUNNING_OF,
                &[("received", &received), ("total", &total)],
            ),
            (State::Running, None) => words::fill(words::STATE_RUNNING, &[("received", &received)]),
            (State::Paused, Some(total)) => words::fill(
                words::STATE_PAUSED_OF,
                &[("received", &received), ("total", &total)],
            ),
            (State::Paused, None) => words::fill(words::STATE_PAUSED, &[("received", &received)]),
            (State::Finished, _) => words::fill(
                words::STATE_FINISHED,
                &[("total", &human_size(self.received))],
            ),
            (State::Cancelled, _) => words::STATE_CANCELLED.to_string(),
            (State::Failed(why), _) => words::fill(words::STATE_FAILED, &[("why", why)]),
        }
    }

    /// The fraction that has arrived, if the total is known.
    pub fn fraction(&self) -> Option<f32> {
        self.total
            .filter(|total| *total > 0)
            .map(|total| (self.received as f32 / total as f32).clamp(0.0, 1.0))
    }
}

/// What the engine says of a file before its first byte, as the window needs it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Head {
    /// Where the answer came from, after redirects, and the address first asked for.
    pub url: String,
    pub requested_url: String,
    /// The `Content-Disposition` header, as sent.
    pub disposition: Option<String>,
    pub length: Option<u64>,
    pub accepts_ranges: bool,
    /// `ETag`, or else `Last-Modified`.
    pub validator: Option<String>,
    pub referrer: Option<String>,
    /// Asked for with `GET`.
    pub repeatable: bool,
}

impl Entry {
    /// A row for a file that the engine offers, going to `folder` under `name`.
    pub fn new(head: &Head, folder: &Path, name: String, state: State) -> Entry {
        Entry {
            id: 0,
            name,
            folder: folder.to_string_lossy().into_owned(),
            url: shown_address(&head.url),
            ask_url: head.requested_url.clone(),
            host: host_of(&head.url),
            state,
            received: 0,
            total: head.length,
            accepts_ranges: head.accepts_ranges,
            validator: head.validator.clone(),
            referrer: head.referrer.clone(),
            repeatable: head.repeatable,
            started: 0,
        }
    }
}

/// A size in words: `0 B`, `12 kB`, `1.5 MB`. Powers of a thousand, as the file managers of
/// Windows and Linux's desktops now say them.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// The host of an address, for the row (rule DL6): the part after the scheme, without the user
/// name, with the port if there is one.
pub fn host_of(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(parsed) => match (parsed.host_str(), parsed.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_string(),
            _ => String::new(),
        },
        Err(_) => String::new(),
    }
}

/// The address as it is kept in the list (rule DL13): with no user name, no password, no query
/// and no fragment. A `data:` address is the file itself, so only its kind is kept.
pub fn shown_address(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(parsed) if parsed.scheme() == "data" => format!("data:{}", data_kind(&parsed)),
        Ok(mut parsed) => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.set_query(None);
            parsed.set_fragment(None);
            parsed.to_string()
        },
        Err(_) => String::new(),
    }
}

/// The media type that a `data:` address names, if it reads as one.
fn data_kind(url: &url::Url) -> String {
    let kind = url.path().split([';', ',']).next().unwrap_or_default();
    let fits = kind.len() <= 64 &&
        kind.contains('/') &&
        kind.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/+-.".contains(c));
    if fits {
        kind.to_ascii_lowercase()
    } else {
        String::new()
    }
}

/// The ending for the file of a `data:` address, which has no name to take one from.
pub fn data_ending(url: &url::Url) -> Option<&'static str> {
    if url.scheme() != "data" {
        return None;
    }
    Some(match data_kind(url).as_str() {
        "image/avif" => "avif",
        "image/bmp" => "bmp",
        "image/gif" => "gif",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/svg+xml" => "svg",
        "image/vnd.microsoft.icon" | "image/x-icon" => "ico",
        "image/webp" => "webp",
        _ => return None,
    })
}

// ---------- the name of the file (rule DL2) ----------

/// The longest name, in bytes.
pub const NAME_MAX: usize = 200;

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' &&
            at + 2 < bytes.len() &&
            let (Some(high), Some(low)) = (
                (bytes[at + 1] as char).to_digit(16),
                (bytes[at + 2] as char).to_digit(16),
            )
        {
            out.push((high * 16 + low) as u8);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

/// The value of one parameter of a `Content-Disposition` header, by the rules of RFC 6266 and
/// RFC 8187: `name*=UTF-8''percent-encoded`, `name="quoted"` or `name=token`.
fn parameter(disposition: &str, wanted: &str) -> Option<String> {
    let mut rest = disposition.split_once(';')?.1;
    loop {
        rest = rest.trim_start_matches([' ', '\t', ';']);
        if rest.is_empty() {
            return None;
        }
        let (name, after) = rest.split_once('=')?;
        let name = name.trim();
        let after = after.trim_start();
        let (value, tail) = if let Some(quoted) = after.strip_prefix('"') {
            let mut value = String::new();
            let mut chars = quoted.char_indices();
            let mut end = quoted.len();
            while let Some((index, c)) = chars.next() {
                match c {
                    '\\' => {
                        if let Some((_, escaped)) = chars.next() {
                            value.push(escaped);
                        }
                    },
                    '"' => {
                        end = index + 1;
                        break;
                    },
                    other => value.push(other),
                }
            }
            (value, &quoted[end.min(quoted.len())..])
        } else {
            let end = after.find(';').unwrap_or(after.len());
            (after[..end].trim().to_string(), &after[end..])
        };
        if name.eq_ignore_ascii_case(wanted) {
            return Some(value);
        }
        rest = tail;
    }
}

/// The name that `Content-Disposition` gives, if it gives one: `filename*` before `filename`.
pub fn disposition_name(disposition: &str) -> Option<String> {
    if let Some(extended) = parameter(disposition, "filename*") {
        // charset'language'value
        let mut parts = extended.splitn(3, '\'');
        let charset = parts.next().unwrap_or_default();
        let _language = parts.next();
        if let Some(value) = parts.next() &&
            charset.eq_ignore_ascii_case("utf-8")
        {
            let decoded = percent_decode(value);
            if let Ok(text) = String::from_utf8(decoded) &&
                !text.trim().is_empty()
            {
                return Some(text);
            }
        }
    }
    parameter(disposition, "filename").filter(|name| !name.trim().is_empty())
}

fn is_reserved(stem: &str) -> bool {
    let stem = stem.to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") ||
        ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|digit| digit.len() == 1 && matches!(digit.as_bytes()[0], b'1'..=b'9'))
        })
}

/// Takes out of a name what must not choose a folder or a device (rule DL2).
pub fn clean_name(raw: &str) -> String {
    // Only the last part: a server cannot choose a folder.
    let last = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut name: String = last
        .chars()
        .map(|c| {
            if c.is_control() ||
                matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') ||
                // Characters that change the direction of what is written next.
                matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    name = name
        .trim_start_matches(' ')
        .trim_end_matches([' ', '.'])
        .to_string();
    if name.starts_with('.') {
        // A leading dot would make a hidden file; "." and ".." are taken out above.
        name.insert(0, '_');
    }
    let stem = name.split('.').next().unwrap_or_default();
    if is_reserved(stem) {
        name.insert(0, '_');
    }
    if name.len() > NAME_MAX {
        // Keep the extension (at most 20 bytes of it) and cut the rest on a character edge.
        let (stem, extension) = match name.rfind('.') {
            Some(dot) if name.len() - dot <= 20 => {
                (name[..dot].to_string(), name[dot..].to_string())
            },
            _ => (name.clone(), String::new()),
        };
        let mut keep = NAME_MAX - extension.len();
        while !stem.is_char_boundary(keep) {
            keep -= 1;
        }
        name = format!("{}{extension}", &stem[..keep]);
    }
    if name.is_empty() {
        "download".to_string()
    } else {
        name
    }
}

/// The name of the file (rule DL2): the server's, else the last part of the address, else
/// `download`.
pub fn file_name(disposition: Option<&str>, url: &str) -> String {
    if let Some(name) = disposition.and_then(disposition_name) {
        let cleaned = clean_name(&name);
        if cleaned != "download" || name.trim() == "download" {
            return cleaned;
        }
    }
    let from_address = url::Url::parse(url)
        .ok()
        .and_then(|parsed| {
            parsed
                .path_segments()
                .and_then(|mut segments| segments.next_back().map(str::to_owned))
        })
        .map(|segment| String::from_utf8_lossy(&percent_decode(&segment)).into_owned())
        .unwrap_or_default();
    clean_name(&from_address)
}

/// A path in `folder` for `name` that nothing is at, nor at its `.part`, and that no row of the
/// list holds (`held`, the names of the rows that have not ended with a file or with nothing)
/// (rule DL2): `name`, then `stem (1).ext`, `stem (2).ext`. A row that has not written its first
/// byte has no `.part` yet, so the disk alone cannot say that its name is taken.
pub fn unique_path(folder: &Path, name: &str, held: &[String]) -> PathBuf {
    let taken = |candidate: &Path| {
        candidate.exists() ||
            part_path(candidate).exists() ||
            candidate.file_name().is_some_and(|file| {
                held.iter()
                    .any(|held| held.eq_ignore_ascii_case(&file.to_string_lossy()))
            })
    };
    let first = folder.join(name);
    if !taken(&first) {
        return first;
    }
    for number in 1.. {
        let candidate = folder.join(numbered(name, number));
        if !taken(&candidate) {
            return candidate;
        }
    }
    unreachable!("a counter that does not end")
}

/// `stem (number).ext`.
fn numbered(name: &str, number: u32) -> String {
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    format!("{stem} ({number}){extension}")
}

/// Gives the finished `part` the name `path`, and does not replace a file that is there (rule
/// DL2): when `path` is taken, the file takes the next free `stem (1).ext` of its folder. Answers
/// the path the file has now.
pub fn move_into_place(part: &Path, path: &Path) -> std::io::Result<PathBuf> {
    let folder = path.parent().unwrap_or(Path::new(""));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut candidate = path.to_path_buf();
    for number in 1..1000 {
        match rename_new(part, &candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                candidate = folder.join(numbered(&name, number));
            },
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "no free name",
    ))
}

/// Renames `from` to `to`, and fails with `AlreadyExists` if something is at `to`. A hard link
/// is made and the old name taken off where the system has them, because that is one step that
/// cannot replace; elsewhere the check and the rename are two steps.
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    match std::fs::hard_link(from, to) {
        Ok(()) => return std::fs::remove_file(from),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Err(error),
        // A file system with no hard links: the two steps.
        Err(_) => {},
    }
    if to.exists() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(from, to)
}

/// `name` and `name.part`.
pub fn part_path(path: &Path) -> PathBuf {
    let mut text = path.as_os_str().to_owned();
    text.push(".part");
    PathBuf::from(text)
}

/// The folder that downloads go to when the settings do not say (rule DL2): the account's
/// `Downloads`, where the system names it, and the home folder if there is none.
pub fn default_folder() -> PathBuf {
    default_folder_from(
        std::env::var_os("HOME").map(PathBuf::from),
        std::env::var_os("USERPROFILE").map(PathBuf::from),
        std::env::var_os("XDG_DOWNLOAD_DIR").map(PathBuf::from),
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
    )
}

/// [`default_folder`], with what it reads given.
pub fn default_folder_from(
    home: Option<PathBuf>,
    profile: Option<PathBuf>,
    xdg_download: Option<PathBuf>,
    xdg_config: Option<PathBuf>,
) -> PathBuf {
    if let Some(folder) = xdg_download.filter(|folder| folder.is_absolute()) {
        return folder;
    }
    let base = if cfg!(windows) {
        profile.or(home)
    } else {
        home.or(profile)
    };
    let Some(base) = base else {
        return std::env::temp_dir();
    };
    if !cfg!(windows) {
        // `user-dirs.dirs` names the folder as XDG_DOWNLOAD_DIR="$HOME/Downloads".
        let config = xdg_config.unwrap_or_else(|| base.join(".config"));
        if let Ok(text) = std::fs::read_to_string(config.join("user-dirs.dirs")) {
            for line in text.lines() {
                if let Some(value) = line.trim().strip_prefix("XDG_DOWNLOAD_DIR=") {
                    let value = value.trim().trim_matches('"');
                    let path = match value.strip_prefix("$HOME") {
                        Some(rest) => base.join(rest.trim_start_matches('/')),
                        None => PathBuf::from(value),
                    };
                    if path.is_absolute() && path != base {
                        return path;
                    }
                }
            }
        }
    }
    let downloads = base.join("Downloads");
    if downloads.is_dir() { downloads } else { base }
}

// ---------- the mark of the internet (rule DL12) ----------

/// What the stream `Zone.Identifier` holds: the zone of the internet, and the site the file
/// came from. Windows reads the stream, and may tell Microsoft where the file came from when
/// it checks it, so no path, name of a file or query is in it (rule DL12).
pub fn zone_text(address: &str) -> String {
    match site_of(address) {
        Some(site) => format!("[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={site}\r\n"),
        None => "[ZoneTransfer]\r\nZoneId=3\r\n".to_string(),
    }
}

/// The site of an address, with a slash at its end: scheme, host and a port that is not
/// the usual one. An address that names no host (`data:`, `file:`) has none; a `blob:` address
/// has that of the page that made it.
fn site_of(address: &str) -> Option<String> {
    let origin = url::Url::parse(address).ok()?.origin();
    origin
        .is_tuple()
        .then(|| format!("{}/", origin.ascii_serialization()))
}

/// Gives `file` the mark that says it came from the internet. On a system that has no such
/// stream this does nothing and says so with `Ok(false)`; on Windows it writes
/// `file:Zone.Identifier`, and says `Ok(true)`. A file system that has no streams (FAT) is an
/// error here; the caller does not tell the person (rule DL12).
pub fn mark_from_internet(file: &Path, address: &str) -> io::Result<bool> {
    #[cfg(windows)]
    {
        let mut stream = file.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        std::fs::write(PathBuf::from(stream), zone_text(address))?;
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        let _ = (file, address);
        Ok(false)
    }
}

/// What a file's mark says, if it has one (only Windows has it).
pub fn read_mark(file: &Path) -> Option<String> {
    #[cfg(windows)]
    {
        let mut stream = file.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        std::fs::read_to_string(PathBuf::from(stream)).ok()
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(state: State) -> Entry {
        Entry {
            id: 1,
            name: "a.zip".to_string(),
            folder: "/tmp".to_string(),
            url: "https://example.org/a.zip".to_string(),
            ask_url: "https://example.org/a.zip?token=1".to_string(),
            host: "example.org".to_string(),
            state,
            received: 12_000_000,
            total: Some(40_000_000),
            accepts_ranges: true,
            validator: Some("\"v1\"".to_string()),
            referrer: None,
            repeatable: true,
            started: 0,
        }
    }

    #[test]
    fn the_server_names_the_file_by_the_rules_of_rfc_6266() {
        assert_eq!(
            disposition_name("attachment; filename=\"a b.zip\"").as_deref(),
            Some("a b.zip")
        );
        assert_eq!(
            disposition_name("attachment; filename=a.zip").as_deref(),
            Some("a.zip")
        );
        assert_eq!(
            disposition_name(
                "attachment; filename=\"plain.txt\"; filename*=UTF-8''na%C3%AFve%20caf%C3%A9.txt"
            )
            .as_deref(),
            Some("naïve café.txt")
        );
        assert_eq!(
            disposition_name("attachment; filename=\"a\\\"b.zip\"").as_deref(),
            Some("a\"b.zip")
        );
        assert_eq!(disposition_name("attachment"), None);
        assert_eq!(disposition_name("attachment; filename=\"\""), None);
    }

    #[test]
    fn a_name_cannot_choose_a_folder_or_a_device() {
        assert_eq!(clean_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_name("..\\..\\boot.ini"), "boot.ini");
        assert_eq!(clean_name("a<b>c:d\"e|f?g*h.txt"), "a_b_c_d_e_f_g_h.txt");
        assert_eq!(clean_name("con.txt"), "_con.txt");
        assert_eq!(clean_name("COM1"), "_COM1");
        assert_eq!(clean_name("com10.txt"), "com10.txt");
        assert_eq!(clean_name("name. . "), "name");
        assert_eq!(clean_name(".bashrc"), "_.bashrc");
        assert_eq!(clean_name(".."), "download");
        assert_eq!(clean_name(""), "download");
        assert_eq!(clean_name("a\u{202e}b\nc.txt"), "a_b_c.txt");
    }

    #[test]
    fn a_long_name_is_cut_on_a_character_and_keeps_its_extension() {
        let name = format!("{}.tar.gz", "é".repeat(150));
        let cleaned = clean_name(&name);
        assert!(cleaned.len() <= NAME_MAX, "{}", cleaned.len());
        assert!(cleaned.ends_with(".gz"));
        assert!(cleaned.is_char_boundary(cleaned.len()));
    }

    #[test]
    fn the_name_comes_from_the_server_then_the_address_then_download() {
        assert_eq!(
            file_name(
                Some("attachment; filename=\"report.pdf\""),
                "https://e.org/x/y.bin"
            ),
            "report.pdf"
        );
        assert_eq!(file_name(None, "https://e.org/x/y%20z.bin?q=1"), "y z.bin");
        assert_eq!(
            file_name(Some("attachment"), "https://e.org/x/y.bin"),
            "y.bin"
        );
        assert_eq!(file_name(None, "https://e.org/"), "download");
        assert_eq!(file_name(None, "https://e.org"), "download");
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number_and_a_part_file_counts() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let first = unique_path(folder.path(), "a.zip", &[]);
        assert_eq!(first, folder.path().join("a.zip"));
        std::fs::write(&first, b"x").expect("a file");
        let second = unique_path(folder.path(), "a.zip", &[]);
        assert_eq!(second, folder.path().join("a (1).zip"));
        std::fs::write(part_path(&second), b"x").expect("a part file");
        assert_eq!(
            unique_path(folder.path(), "a.zip", &[]),
            folder.path().join("a (2).zip")
        );
        std::fs::write(folder.path().join("noext"), b"x").expect("a file");
        assert_eq!(
            unique_path(folder.path(), "noext", &[]),
            folder.path().join("noext (1)")
        );
    }

    #[test]
    fn a_name_that_a_row_holds_is_taken_before_its_part_file_is_made() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let held = vec!["a.zip".to_string(), "A (1).ZIP".to_string()];
        assert_eq!(
            unique_path(folder.path(), "a.zip", &held),
            folder.path().join("a (2).zip"),
            "nothing is on the disk, and both numbers are held (case aside)"
        );
        assert_eq!(
            unique_path(folder.path(), "b.zip", &held),
            folder.path().join("b.zip")
        );
    }

    #[test]
    fn a_finished_file_never_replaces_one_that_is_there() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let part = folder.path().join("a.zip.part");
        let path = folder.path().join("a.zip");
        std::fs::write(&part, b"new").expect("a part file");
        assert_eq!(move_into_place(&part, &path).expect("moved"), path);
        assert_eq!(std::fs::read(&path).expect("the file"), b"new");
        assert!(!part.exists());
        // The name is taken now: the next file takes the next free one, and the first stays.
        std::fs::write(&part, b"newer").expect("a part file");
        let second = move_into_place(&part, &path).expect("moved");
        assert_eq!(second, folder.path().join("a (1).zip"));
        assert_eq!(std::fs::read(&second).expect("the file"), b"newer");
        assert_eq!(std::fs::read(&path).expect("the file"), b"new");
        assert!(!part.exists());
    }

    #[test]
    fn the_address_that_is_kept_has_no_secret_in_it() {
        assert_eq!(
            shown_address("https://user:pw@example.org:8443/a/b.zip?token=1#frag"),
            "https://example.org:8443/a/b.zip"
        );
        assert_eq!(
            host_of("https://user:pw@example.org:8443/a"),
            "example.org:8443"
        );
        assert_eq!(shown_address("not an address"), "");
    }

    #[test]
    fn of_a_data_address_only_the_kind_is_kept() {
        assert_eq!(
            shown_address("data:image/PNG;base64,iVBORw0KGgo="),
            "data:image/png"
        );
        assert_eq!(shown_address("data:,secret"), "data:");
        assert_eq!(shown_address("data:secret%20words,more"), "data:");
    }

    #[test]
    fn a_data_address_gives_the_file_its_ending() {
        let ending = |address: &str| data_ending(&url::Url::parse(address).expect("an address"));
        assert_eq!(ending("data:image/png;base64,AA=="), Some("png"));
        assert_eq!(ending("data:image/jpeg,a"), Some("jpg"));
        assert_eq!(ending("data:text/plain,a"), None);
        assert_eq!(ending("https://example.org/image/png"), None);
    }

    #[test]
    fn the_mark_says_zone_3_and_names_the_site_alone() {
        let named = |site: &str| format!("[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={site}\r\n");
        for (address, site) in [
            (
                "https://example.org/a/b.zip?token=1#frag",
                "https://example.org/",
            ),
            ("http://127.0.0.1:8732/a.zip", "http://127.0.0.1:8732/"),
            (
                "blob:https://example.org/0f1e2d3c-0000-4000-8000-000000000000",
                "https://example.org/",
            ),
        ] {
            assert_eq!(zone_text(address), named(site), "{address}");
        }
        for address in ["", "data:text/plain,secret", "file:///srv/b.zip"] {
            assert_eq!(
                zone_text(address),
                "[ZoneTransfer]\r\nZoneId=3\r\n",
                "{address}"
            );
        }
    }

    /// Rule DL12, on the system that has the stream: the file is given the mark and it is read
    /// back with the zone and the host. Only the Windows job runs this.
    #[cfg(windows)]
    #[test]
    fn on_windows_a_file_carries_the_zone_identifier() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let file = folder.path().join("a.zip.part");
        std::fs::write(&file, b"bytes").expect("a file");
        assert!(mark_from_internet(&file, "https://example.org/a.zip?q=1").expect("the stream"));
        let mark = read_mark(&file).expect("the stream is there");
        assert!(mark.contains("ZoneId=3"), "{mark}");
        assert!(mark.contains("HostUrl=https://example.org/\r\n"), "{mark}");
        // The mark goes with the file when it takes its name.
        let named = folder.path().join("a.zip");
        std::fs::rename(&file, &named).expect("the new name");
        assert!(read_mark(&named).is_some_and(|mark| mark.contains("ZoneId=3")));
    }

    #[test]
    fn what_a_row_can_do_follows_its_state() {
        use Action::*;
        assert_eq!(entry(State::Waiting).actions(), vec![Save, Cancel]);
        assert_eq!(entry(State::Running).actions(), vec![Pause, Cancel]);
        assert_eq!(entry(State::Paused).actions(), vec![Resume, Cancel]);
        assert_eq!(
            entry(State::Finished).actions(),
            vec![Open, ShowInFolder, Remove]
        );
        assert_eq!(entry(State::Cancelled).actions(), vec![Retry, Remove]);
        assert_eq!(
            entry(State::Failed("x".into())).actions(),
            vec![Resume, Retry, Remove]
        );
        let mut no_ranges = entry(State::Running);
        no_ranges.accepts_ranges = false;
        assert_eq!(no_ranges.actions(), vec![Cancel]);
        no_ranges.state = State::Paused;
        assert_eq!(no_ranges.actions(), vec![Retry, Cancel]);
        no_ranges.state = State::Failed("x".into());
        assert_eq!(no_ranges.actions(), vec![Retry, Remove]);
        let mut post = entry(State::Failed("x".into()));
        post.repeatable = false;
        assert_eq!(post.actions(), vec![Remove]);
    }

    #[test]
    fn a_row_says_its_state_in_words() {
        assert_eq!(entry(State::Running).state_words(), "12.0 MB of 40.0 MB");
        assert_eq!(
            entry(State::Paused).state_words(),
            "Paused, 12.0 MB of 40.0 MB"
        );
        let mut unknown = entry(State::Running);
        unknown.total = None;
        assert_eq!(unknown.state_words(), "12.0 MB");
        assert_eq!(entry(State::Finished).state_words(), "12.0 MB, finished");
        assert_eq!(
            entry(State::Failed("the connection was cut".into())).state_words(),
            "Failed: the connection was cut"
        );
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(999), "999 B");
        assert_eq!(human_size(1500), "1.5 kB");
        assert_eq!(human_size(250_000_000), "250 MB");
        assert_eq!(entry(State::Running).fraction(), Some(0.3));
    }

    #[test]
    fn the_folder_is_the_systems_downloads_folder() {
        let home = tempfile::tempdir().expect("a home");
        assert_eq!(
            default_folder_from(Some(home.path().to_path_buf()), None, None, None),
            home.path().to_path_buf(),
            "no folder of that name: the home folder"
        );
        std::fs::create_dir(home.path().join("Downloads")).expect("a folder");
        if !cfg!(windows) {
            assert_eq!(
                default_folder_from(Some(home.path().to_path_buf()), None, None, None),
                home.path().join("Downloads")
            );
            std::fs::create_dir_all(home.path().join(".config")).expect("a folder");
            std::fs::write(
                home.path().join(".config/user-dirs.dirs"),
                "XDG_DOWNLOAD_DIR=\"$HOME/Fetched\"\n",
            )
            .expect("a file");
            assert_eq!(
                default_folder_from(Some(home.path().to_path_buf()), None, None, None),
                home.path().join("Fetched")
            );
        }
        let elsewhere = home.path().join("elsewhere");
        assert_eq!(
            default_folder_from(None, None, Some(elsewhere.clone()), None),
            elsewhere
        );
    }
}
