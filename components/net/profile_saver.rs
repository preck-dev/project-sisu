// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Writes the files of the ordinary pages while the browser runs, so that an end that was not
//! in order (a crash, a power cut) loses little and brings nothing back that was cleared.
//!
//! The sign-ins to a server are not written here: nothing in the engine adds to them.
//!
//! A thread of its own writes the cookies and the list of HSTS hosts after a change, at most
//! once in [`SAVE_INTERVAL`]. After a clearing the files are written on the thread that was
//! asked to clear, before it answers. Every file is written beside and renamed into place
//! ([`servo_base::write_json_to_file`]). Private pages have none of this.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use log::warn;
use parking_lot::Mutex;
use servo_base::write_json_to_file;

use crate::hsts::HstsList;
use crate::http_loader::HttpState;

/// How long a change waits for the disk at most, and how often the files are written at most.
const SAVE_INTERVAL: Duration = Duration::from_secs(5);

/// What the files hold.
struct Written {
    /// The count of changes of the cookie store.
    cookies: u64,
    hsts: HstsList,
    /// All cookies were cleared. The list of HSTS hosts still names the hosts of before, and
    /// an embedder may have removed its file, so the list is left to the orderly end.
    hsts_left_to_the_end: bool,
}

struct Files {
    state: Arc<HttpState>,
    directory: PathBuf,
    /// Held for as long as a file is written: an older content never replaces a newer one.
    written: Mutex<Written>,
}

impl Files {
    /// Write the cookies and the HSTS hosts, each if it changed or if `all` is set.
    fn save(&self, written: &mut Written, all: bool) {
        // The stores are locked for the copy only, not while it is written.
        let cookies = {
            let jar = self.state.cookie_jar.read();
            (all || jar.changes() != written.cookies).then(|| (jar.for_disk(), jar.changes()))
        };
        if let Some((jar, changes)) = cookies &&
            write_json_to_file(&jar, &self.directory, "cookie_jar.json")
        {
            written.cookies = changes;
        }

        if written.hsts_left_to_the_end {
            return;
        }
        let hsts = {
            let list = self.state.hsts_list.read();
            (all || list.entries_map != written.hsts.entries_map).then(|| list.clone())
        };
        if let Some(list) = hsts &&
            write_json_to_file(&list, &self.directory, "hsts_list.json")
        {
            written.hsts = list;
        }
    }
}

/// The thread ends, after a write that is under way, when this is dropped.
pub(crate) struct ProfileSaver {
    files: Arc<Files>,
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl ProfileSaver {
    pub(crate) fn new(state: Arc<HttpState>, directory: PathBuf) -> ProfileSaver {
        // Nothing has changed yet: the stores hold what the files do.
        let written = Written {
            cookies: state.cookie_jar.read().changes(),
            hsts: state.hsts_list.read().clone(),
            hsts_left_to_the_end: false,
        };
        let files = Arc::new(Files {
            state,
            directory,
            written: Mutex::new(written),
        });
        let (stop, stopped) = channel();
        let of_thread = files.clone();
        let thread = thread::Builder::new()
            .name("ProfileSaver".to_owned())
            .spawn(move || {
                while stopped.recv_timeout(SAVE_INTERVAL) == Err(RecvTimeoutError::Timeout) {
                    of_thread.save(&mut of_thread.written.lock(), false);
                }
            })
            .inspect_err(|error| warn!("no thread to write the profile: {error}"))
            .ok();
        ProfileSaver {
            files,
            stop: Some(stop),
            thread,
        }
    }

    /// Put on the disk what is left after a clearing, before returning.
    pub(crate) fn save_after_clearing(&self, all_cookies: bool) {
        let mut written = self.files.written.lock();
        written.hsts_left_to_the_end |= all_cookies;
        self.files.save(&mut written, true);
    }
}

impl Drop for ProfileSaver {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() &&
            thread.join().is_err()
        {
            warn!("the thread that writes the profile panicked");
        }
    }
}
