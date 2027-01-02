// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The folder where the window keeps what a person does (`docs/design/ux/data-folder.md`, rules
//! DF1 to DF9): which folder it is, whether it can be used, the lock that lets one window at a
//! time use it, and how a second start hands its address to the first. Nothing here knows of
//! Iced or of the engine.

use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::strings::settings as words;

/// The name of the folder (rule DF1): what the program is, not what it is called.
pub const NAME: &str = "web-browser";

/// The number of the folder's layout (rule DF8). Raise it when a file changes in a way that an
/// older release cannot read, or would write over.
pub const LAYOUT: &str = "1";

const VERSION_FILE: &str = "version";
const LOCK_FILE: &str = "lock";
const INBOX: &str = "inbox";
/// What the engine keeps for websites.
pub const WEBSITES: &str = "websites";

/// The most that is read of an address that was handed over.
pub(crate) const MOST_OF_A_REQUEST: u64 = 64 * 1024;

/// How long a second start waits for the first window to take its address (rule DF6).
pub const HAND_OVER_WAIT: Duration = Duration::from_secs(10);

/// Why the window keeps nothing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Nothing {
    /// `--no-profile`, or a run of a check or for a picture (rule DF2).
    Asked,
    /// The system names no folder for this account.
    NoPlace,
    /// The folder cannot be made or written (rule DF7).
    CannotWrite(PathBuf),
    /// The folder is of a newer version (rule DF8).
    Newer(PathBuf),
    /// Another window uses the folder and did not take this start's address (rule DF6).
    InUse(PathBuf),
}

impl Nothing {
    /// What the window says of it; nothing where the person asked for it.
    pub fn said(&self) -> Option<String> {
        let (words, folder) = match self {
            Nothing::Asked => return None,
            Nothing::NoPlace => return Some(words::DATA_NO_PLACE.to_owned()),
            Nothing::CannotWrite(folder) => (words::DATA_CANNOT_WRITE, folder),
            Nothing::Newer(folder) => (words::DATA_NEWER, folder),
            Nothing::InUse(folder) => (words::DATA_IN_USE, folder),
        };
        Some(crate::strings::settings::fill(
            words,
            &[("folder", &folder.display().to_string())],
        ))
    }
}

/// A folder that this program uses. The lock lasts as long as this value.
#[derive(Debug)]
pub struct Held {
    pub folder: PathBuf,
    _lock: Lock,
}

/// The locked file. It is unlocked in so many words, not only closed (issue #1694): while
/// another thread starts a program, the new process has a copy of every open file until it has
/// become that program, and a lock that was only closed stays with the copy that long.
#[derive(Debug)]
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing the file, which comes next, is all that is left if this fails.
        let _ = self.0.unlock();
    }
}

#[derive(Debug)]
pub enum Opened {
    Use(Held),
    /// The first window has taken the address: this program has nothing left to do.
    HandedOver,
    Nothing(Nothing),
}

/// The folder of this account (rule DF1), from the environment that `variable` reads. A value
/// that is not a full path is as good as none, as the XDG rules say.
pub fn default_folder(variable: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let full = |name: &str| {
        variable(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = if cfg!(windows) {
        full("LOCALAPPDATA")
    } else {
        full("XDG_DATA_HOME").or_else(|| full("HOME").map(|home| home.join(".local/share")))
    };
    base.map(|base| base.join(NAME))
}

/// Takes the folder for this program. `hand_over` is what to give to the window that already
/// has it: the address, which may be empty; with none, this start does not hand over. `wait` is
/// how long that window has to take it.
pub fn open(folder: &Path, hand_over: Option<&str>, wait: Duration) -> Opened {
    match claim(folder) {
        Ok(Some(held)) => Opened::Use(held),
        Err(why) => Opened::Nothing(why),
        Ok(None) => match hand_over {
            None => Opened::Nothing(Nothing::InUse(folder.to_owned())),
            Some(address) => give(folder, address, wait),
        },
    }
}

/// Takes the folder; `None` while another program holds it. A folder of a newer version is not
/// touched, not even to lock it.
fn claim(folder: &Path) -> Result<Option<Held>, Nothing> {
    let cannot = |_: io::Error| Nothing::CannotWrite(folder.to_owned());
    check_version(folder)?;
    make_private(folder).map_err(cannot)?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join(LOCK_FILE))
        .map_err(cannot)?;
    match lock.try_lock() {
        Ok(()) => {},
        Err(TryLockError::WouldBlock) => return Ok(None),
        Err(TryLockError::Error(error)) => return Err(cannot(error)),
    }
    let lock = Lock(lock);
    // A newer program may have been here between the look and the lock.
    let marked = check_version(folder)?;
    // The engine ends the program where it cannot make or write its files: every folder that is
    // written to is tried now, the folder itself included.
    for part in [folder.to_owned(), folder.join(WEBSITES), folder.join(INBOX)] {
        make_private(&part).map_err(cannot)?;
        let probe = part.join(".probe");
        fs::write(&probe, b"probe").map_err(cannot)?;
        fs::remove_file(&probe).map_err(cannot)?;
    }
    if !marked {
        put(&folder.join(VERSION_FILE), LAYOUT).map_err(cannot)?;
    }
    forget_old_requests(folder);
    Ok(Some(Held {
        folder: folder.to_owned(),
        _lock: lock,
    }))
}

/// Whether the folder says which version it is of; an error if it is one that this program
/// does not know.
fn check_version(folder: &Path) -> Result<bool, Nothing> {
    match fs::read_to_string(folder.join(VERSION_FILE)) {
        Ok(text) if text.trim() == LAYOUT => Ok(true),
        Ok(_) => Err(Nothing::Newer(folder.to_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        // What is there under this name is not a text of ours.
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            Err(Nothing::Newer(folder.to_owned()))
        },
        Err(_) => Err(Nothing::CannotWrite(folder.to_owned())),
    }
}

/// Makes the folder, for its owner only where the system has such rights (rule DF3). A folder
/// that is there is left with the rights it has.
fn make_private(folder: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

/// Writes a file beside its place and renames it there, so that it is never seen half written.
fn put(path: &Path, text: &str) -> io::Result<()> {
    let temporary = path.with_extension("new");
    let mut file = File::create(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&temporary, path)
}

fn give(folder: &Path, address: &str, wait: Duration) -> Opened {
    let in_use = || Opened::Nothing(Nothing::InUse(folder.to_owned()));
    let request = folder
        .join(INBOX)
        .join(format!("{:032}-{}.open", now(), std::process::id()));
    if put(&request, address).is_err() {
        return in_use();
    }
    let end = Instant::now() + wait;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
        if !request.exists() {
            return Opened::HandedOver;
        }
        // The first window may have been closing: then the folder is free now.
        match claim(folder) {
            Ok(Some(held)) => {
                // This start shows the address itself.
                let _ = fs::remove_file(&request);
                return Opened::Use(held);
            },
            Ok(None) => {},
            Err(why) => return Opened::Nothing(why),
        }
    }
    // Whoever removes the request has it: if it is gone, the first window took it just now.
    match fs::remove_file(&request) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Opened::HandedOver,
        _ => in_use(),
    }
}

fn requests(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(folder.join(INBOX)) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "open")
        })
        .collect();
    found.sort();
    found
}

/// Nanoseconds since 1970: the name of a request begins with it, so that they sort by age.
fn now() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

/// Removes what a start that was killed while it waited left behind: no start waits that long.
fn forget_old_requests(folder: &Path) {
    let oldest = now().saturating_sub(2 * HAND_OVER_WAIT.as_nanos());
    for path in requests(folder) {
        let made = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.split('-').next())
            .and_then(|time| time.parse::<u128>().ok());
        if made.is_none_or(|made| made < oldest) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Whether a second start is waiting.
pub fn has_requests(folder: &Path) -> bool {
    !requests(folder).is_empty()
}

/// Takes what second starts have handed over, oldest first: each is an address, or empty.
pub fn take_requests(folder: &Path) -> Vec<String> {
    requests(folder)
        .into_iter()
        .filter_map(|path| {
            let mut text = String::new();
            let read = File::open(&path)
                .and_then(|file| file.take(MOST_OF_A_REQUEST).read_to_string(&mut text));
            // Removed by us: taken. A start that gave up has removed its own.
            fs::remove_file(&path).ok()?;
            read.ok().map(|_| text)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOON: Duration = Duration::from_millis(200);

    fn folder() -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().expect("a temporary folder");
        let folder = directory.path().join("data");
        (directory, folder)
    }

    fn held(folder: &Path) -> Held {
        match open(folder, None, SOON) {
            Opened::Use(held) => held,
            other => panic!("the folder is free: {other:?}"),
        }
    }

    #[test]
    fn the_folder_of_an_account_is_where_the_system_says() {
        let root = std::env::temp_dir();
        let with = |names: &'static [&'static str]| {
            let root = root.clone();
            default_folder(move |name| {
                names
                    .contains(&name)
                    .then(|| root.join(name).into_os_string())
            })
        };
        if cfg!(windows) {
            assert_eq!(
                with(&["LOCALAPPDATA", "HOME"]),
                Some(root.join("LOCALAPPDATA").join(NAME))
            );
            assert_eq!(with(&["HOME"]), None);
        } else {
            assert_eq!(
                with(&["XDG_DATA_HOME", "HOME"]),
                Some(root.join("XDG_DATA_HOME").join(NAME))
            );
            assert_eq!(
                with(&["HOME", "LOCALAPPDATA"]),
                Some(root.join("HOME").join(".local/share").join(NAME))
            );
            // A value that is not a full path does not count.
            assert_eq!(
                default_folder(|name| (name == "XDG_DATA_HOME").then(|| "here".into())),
                None
            );
        }
        assert_eq!(default_folder(|_| None), None);
        assert!(!NAME.to_lowercase().contains("preck") && !NAME.contains("sisu"));
    }

    #[test]
    fn a_folder_is_made_for_its_owner_and_marked() {
        let (_directory, folder) = folder();
        let _held = held(&folder);
        assert_eq!(
            fs::read_to_string(folder.join(VERSION_FILE)).expect("marked"),
            "1"
        );
        assert!(folder.join(WEBSITES).is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&folder).expect("there").permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn a_second_start_cannot_take_a_folder_that_is_held_and_can_after_it() {
        let (_directory, folder) = folder();
        let first = held(&folder);
        assert!(matches!(
            open(&folder, None, SOON),
            Opened::Nothing(Nothing::InUse(_))
        ));
        drop(first);
        let _second = held(&folder);
    }

    #[test]
    fn a_folder_is_free_although_a_copy_of_its_lock_file_is_still_open() {
        let (_directory, folder) = folder();
        let first = held(&folder);
        // What a process that is being started has: the same open file, not a new one.
        let _copy = first._lock.0.try_clone().expect("a copy");
        drop(first);
        let _second = held(&folder);
    }

    #[test]
    fn a_second_start_hands_its_address_to_the_first() {
        let (_directory, folder) = folder();
        let _first = held(&folder);
        let taker = {
            let folder = folder.clone();
            std::thread::spawn(move || {
                let mut taken = Vec::new();
                while taken.len() < 2 {
                    taken.extend(take_requests(&folder));
                    std::thread::sleep(Duration::from_millis(10));
                }
                taken
            })
        };
        let wait = Duration::from_secs(20);
        for address in ["https://example.org/a?b#c", ""] {
            let started = Instant::now();
            assert!(matches!(
                open(&folder, Some(address), wait),
                Opened::HandedOver
            ));
            // At once when it is taken, not when the time is up.
            assert!(started.elapsed() < wait / 2);
        }
        assert_eq!(
            taker.join().expect("taken"),
            ["https://example.org/a?b#c", ""]
        );
    }

    #[test]
    fn an_address_that_nothing_takes_is_taken_back() {
        let (_directory, folder) = folder();
        let _first = held(&folder);
        assert!(matches!(
            open(&folder, Some("https://example.org/"), SOON),
            Opened::Nothing(Nothing::InUse(_))
        ));
        assert!(!has_requests(&folder));
    }

    #[test]
    fn a_second_start_takes_the_folder_when_the_first_ends_meanwhile() {
        let (_directory, folder) = folder();
        let first = held(&folder);
        let ending = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(first);
        });
        let opened = open(&folder, Some("x"), Duration::from_secs(20));
        ending.join().expect("ended");
        assert!(matches!(opened, Opened::Use(_)), "{opened:?}");
        assert!(!has_requests(&folder));
    }

    #[test]
    fn what_a_killed_start_left_long_ago_is_not_opened() {
        let (_directory, folder) = folder();
        drop(held(&folder));
        let inbox = folder.join(INBOX);
        fs::write(inbox.join(format!("{:032}-1.open", 1)), "old").expect("written");
        fs::write(inbox.join(format!("{:032}-2.open", now())), "new").expect("written");
        let _held = held(&folder);
        assert_eq!(take_requests(&folder), ["new"]);
    }

    #[test]
    fn a_folder_of_a_newer_version_is_left_as_it_is() {
        for version in [&b"2"[..], b"", b"\xff"] {
            let (_directory, folder) = folder();
            fs::create_dir_all(&folder).expect("a folder");
            fs::write(folder.join(VERSION_FILE), version).expect("written");
            assert!(matches!(
                open(&folder, Some("x"), SOON),
                Opened::Nothing(Nothing::Newer(_))
            ));
            let names: Vec<_> = fs::read_dir(&folder)
                .expect("listed")
                .map(|entry| entry.expect("an entry").file_name())
                .collect();
            assert_eq!(names, [VERSION_FILE]);
            assert_eq!(fs::read(folder.join(VERSION_FILE)).expect("kept"), version);
        }
    }

    #[test]
    fn a_folder_that_cannot_be_made_or_written_is_not_used() {
        let (directory, folder) = folder();
        // A file stands where the folder should be.
        fs::write(directory.path().join("data"), "a file").expect("written");
        assert!(matches!(
            open(&folder, None, SOON),
            Opened::Nothing(Nothing::CannotWrite(_))
        ));
        // And where the engine's folder should be.
        fs::remove_file(&folder).expect("removed");
        fs::create_dir_all(&folder).expect("a folder");
        fs::write(folder.join(WEBSITES), "a file").expect("written");
        assert!(matches!(
            open(&folder, None, SOON),
            Opened::Nothing(Nothing::CannotWrite(_))
        ));
    }
}
