// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What websites keep between two runs of the window (`docs/design/ux/data-folder.md`, section
//! 5). The engine writes the files into the folder; here is what the window does not keep of
//! them: cookies with no expiry, and the sign-ins to a server.

use std::path::{Path, PathBuf};
use std::{fs, io};

use servo::PageKind;

use super::{Core, Engine};

/// The engine's file of the sign-ins to a server (HTTP authentication), with the passwords.
const SIGN_INS: &str = "auth_cache.json";
/// The engine's file of the hosts that asked for encrypted connections only.
const ENCRYPTED_HOSTS: &str = "hsts_list.json";
/// The engine's file of the cookies.
const COOKIES: &str = "cookie_jar.json";
/// What the engine writes a file as before it renames it into place: left behind if the write
/// is cut off.
const UNFINISHED_SIGN_INS: &str = "auth_cache.json.new";
const UNFINISHED_ENCRYPTED_HOSTS: &str = "hsts_list.json.new";
const UNFINISHED_COOKIES: &str = "cookie_jar.json.new";

pub(super) struct Websites {
    folder: PathBuf,
    /// The person cleared the site data: the list of hosts, which the engine has no call to
    /// empty, is not to be there after the run.
    cleared: std::cell::Cell<bool>,
    /// Cookies and site data are deleted when the window closes: nothing that the engine
    /// writes is to stay.
    forget: std::cell::Cell<bool>,
}

/// Removes everything that websites have kept in `folder`; the folder itself stays, because
/// the engine writes into it. For the start of a window that deletes cookies and site data at
/// close: a run that was killed has deleted nothing.
pub fn forget_websites(folder: &Path) {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                note!(
                    "preck-shell: {} could not be emptied: {error}",
                    folder.display()
                );
            }
            return;
        },
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            if let Err(error) = fs::remove_dir_all(&path) {
                note!(
                    "preck-shell: {} could not be removed: {error}",
                    path.display()
                );
            }
        } else {
            remove(&path);
        }
    }
}

fn remove(path: &Path) {
    if let Err(error) = fs::remove_file(path) &&
        error.kind() != io::ErrorKind::NotFound
    {
        note!(
            "preck-shell: {} could not be removed: {error}",
            path.display()
        );
    }
}

impl Websites {
    pub(super) fn open(folder: PathBuf) -> Websites {
        // What a run that did not end in order may have left.
        remove(&folder.join(SIGN_INS));
        remove(&folder.join(UNFINISHED_SIGN_INS));
        Websites {
            folder,
            cleared: Default::default(),
            forget: Default::default(),
        }
    }

    pub(super) fn folder(&self) -> &Path {
        &self.folder
    }

    /// The files go at once, so that a window that is killed does not leave what was cleared.
    /// The engine writes what it has left while the window is open, within seconds of a change,
    /// and again when it closes. After all cookies are cleared, the list of HSTS hosts is
    /// written only at the close.
    pub(super) fn clear(&self) {
        self.cleared.set(true);
        for file in [
            COOKIES,
            ENCRYPTED_HOSTS,
            SIGN_INS,
            UNFINISHED_COOKIES,
            UNFINISHED_ENCRYPTED_HOSTS,
            UNFINISHED_SIGN_INS,
        ] {
            remove(&self.folder.join(file));
        }
    }
}

/// Runs after the engine has been dropped, and so after it has written its files.
impl Drop for Websites {
    fn drop(&mut self) {
        if self.forget.get() {
            forget_websites(&self.folder);
            return;
        }
        remove(&self.folder.join(SIGN_INS));
        remove(&self.folder.join(UNFINISHED_SIGN_INS));
        if self.cleared.get() {
            remove(&self.folder.join(ENCRYPTED_HOSTS));
        }
    }
}

impl Engine {
    /// Whether nothing that websites keep is to stay when the engine ends (the setting
    /// `site_data.clear_on_close`).
    pub fn forget_websites_at_close(&self, forget: bool) {
        if let Some(websites) = &self.websites {
            websites.forget.set(forget);
        }
    }
}

/// The engine writes its cookie file when it is dropped: a cookie with no expiry ends with the
/// last window, and is taken out before.
impl Drop for Core {
    fn drop(&mut self) {
        if self.websites.is_some() {
            self.servo
                .site_data_manager()
                .clear_session_cookies(PageKind::Both, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_ins_do_not_stay_and_a_clear_takes_the_files_of_the_engine() {
        let folder = tempfile::tempdir().expect("a folder");
        let all = [COOKIES, ENCRYPTED_HOSTS, SIGN_INS];
        let unfinished = [
            UNFINISHED_COOKIES,
            UNFINISHED_ENCRYPTED_HOSTS,
            UNFINISHED_SIGN_INS,
        ];
        let fill = || {
            for file in all {
                fs::write(folder.path().join(file), "{}").expect("written");
            }
        };
        let left = || all.map(|file| folder.path().join(file).exists());
        fill();
        let websites = Websites::open(folder.path().to_owned());
        assert_eq!(left(), [true, true, false], "at the start");
        fill();
        drop(websites);
        assert_eq!(left(), [true, true, false], "at the end");
        let websites = Websites::open(folder.path().to_owned());
        fill();
        websites.clear();
        assert_eq!(left(), [false, false, false], "when the person clears");
        // The engine writes all three when it ends.
        fill();
        drop(websites);
        assert_eq!(left(), [true, false, false], "after a clear");

        // A write that was cut off.
        let cut_off = || {
            for file in unfinished {
                fs::write(folder.path().join(file), "{}").expect("written");
            }
        };
        let cut_off_left = || unfinished.map(|file| folder.path().join(file).exists());
        cut_off();
        let websites = Websites::open(folder.path().to_owned());
        assert_eq!(cut_off_left(), [true, true, false], "at the start");
        cut_off();
        websites.clear();
        assert_eq!(
            cut_off_left(),
            [false, false, false],
            "when the person clears"
        );
        cut_off();
        drop(websites);
        assert_eq!(cut_off_left(), [true, true, false], "at the end");
    }
}
