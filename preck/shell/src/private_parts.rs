// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where the unfinished files of private downloads are (rules PV4 and PV7 of
//! `docs/design/ux/windows.md`): not `name.part`, but a number in a hidden folder of this run,
//! inside the folder for downloads. A run that ends takes its folder away. One that was killed
//! cannot, so the next one does: a folder whose lock nobody holds is nobody's.

use std::collections::HashMap;
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

/// The start of the name of each such folder.
const PREFIX: &str = ".unfinished-";
/// The file in it that its run holds locked.
const LOCK: &str = "lock";

/// The folders of this run.
#[derive(Default)]
pub struct PrivateParts {
    /// Under each folder for downloads, the folder of this run and its locked file.
    made: HashMap<PathBuf, (PathBuf, File)>,
}

impl PrivateParts {
    /// Where the file `id`, which is for `downloads`, arrives.
    pub fn place(&mut self, downloads: &Path, id: u64) -> io::Result<PathBuf> {
        let there = self
            .made
            .get(downloads)
            .is_some_and(|(folder, _)| folder.is_dir());
        if !there {
            let made = make(downloads)?;
            self.made.insert(downloads.to_owned(), made);
        }
        Ok(self.made[downloads].0.join(format!("{id}.part")))
    }

    /// The end of the private session: the folders of this run go, with what is in them.
    pub fn empty(&mut self) {
        for (folder, lock) in self.made.drain().map(|(_, made)| made) {
            remove(&folder, lock);
        }
    }
}

impl Drop for PrivateParts {
    fn drop(&mut self) {
        self.empty();
    }
}

/// Takes away what earlier runs left in `downloads`. A folder of a run that still goes is locked,
/// and is left alone.
pub fn sweep(downloads: &Path) {
    let Ok(entries) = std::fs::read_dir(downloads) else {
        return;
    };
    for entry in entries.flatten() {
        // Not `is_dir` of the path: a link is not followed.
        if !entry.file_name().to_string_lossy().starts_with(PREFIX) ||
            !entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            continue;
        }
        let folder = entry.path();
        match File::options().write(true).open(folder.join(LOCK)) {
            Ok(lock) => {
                if lock.try_lock().is_ok() {
                    remove(&folder, lock);
                }
            },
            // Ended between making the folder and its lock: only an empty one goes.
            Err(_) => {
                let _ = std::fs::remove_dir(&folder);
            },
        }
    }
}

/// A new folder in `downloads` for this run, and its lock.
fn make(downloads: &Path) -> io::Result<(PathBuf, File)> {
    let process = std::process::id();
    for number in 0..1000 {
        let folder = downloads.join(format!("{PREFIX}{process}-{number}"));
        let builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            let mut builder = builder;
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            builder
        };
        match builder.create(&folder) {
            Ok(()) => {},
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
        let lock = File::create(folder.join(LOCK))?;
        match lock.try_lock() {
            Ok(()) => return Ok((folder, lock)),
            // Another run is sweeping it away this moment.
            Err(TryLockError::WouldBlock) => continue,
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Removes a folder of a run whose `lock` we hold: the unfinished files, the lock and the folder,
/// and nothing that we did not put there.
fn remove(folder: &Path, lock: File) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.path().extension().is_some_and(|end| end == "part") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    // A program that is starting can hold a copy of the handle: the lock is let go by name.
    let _ = lock.unlock();
    drop(lock);
    let _ = std::fs::remove_file(folder.join(LOCK));
    let _ = std::fs::remove_dir(folder);
}
