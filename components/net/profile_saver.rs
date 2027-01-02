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
//! once in [`SAVE_INTERVAL`], and at once after a clearing, which it then answers: the thread
//! that loads the pages never waits for the disk. Every file is written beside and renamed into
//! place ([`servo_base::try_write_json_to_file`]). Private pages have none of this.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SendError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use log::warn;
use serde::Serialize;
use servo_base::try_write_json_to_file;

use crate::hsts::HstsList;
use crate::http_loader::HttpState;

/// How long a change waits for the disk at most, and how often the files are written at most.
const SAVE_INTERVAL: Duration = Duration::from_secs(5);

/// A clearing whose outcome has to be put on the disk.
struct Clearing {
    all_cookies: bool,
    /// Told whether the files hold what is left.
    answer: Box<dyn FnOnce(bool) + Send>,
}

/// What the files hold. Only the saver's thread writes them, so an older content never replaces
/// a newer one.
struct Files {
    state: Arc<HttpState>,
    directory: PathBuf,
    /// The count of changes of the cookie store.
    cookies: u64,
    hsts: HstsList,
    /// All cookies were cleared. The list of HSTS hosts still names the hosts of before, and
    /// an embedder may have removed its file, so the list is left to the orderly end.
    hsts_left_to_the_end: bool,
    /// The last write of the cookies failed, and that of the list.
    cookies_failing: bool,
    hsts_failing: bool,
}

/// Write one file. A failure is logged once, not at every try until one succeeds.
fn write<T: Serialize>(data: &T, directory: &Path, file: &str, failing: &mut bool) -> bool {
    let written = try_write_json_to_file(data, directory, file);
    if let Err(why) = &written &&
        !*failing
    {
        let path = directory.join(file);
        warn!("couldn't write {}: {why}", path.display());
    }
    *failing = written.is_err();
    written.is_ok()
}

impl Files {
    /// Write the cookies and the HSTS hosts, each if it changed or if `all` is set. Returns
    /// false if one of them could not be written.
    fn save(&mut self, all: bool) -> bool {
        let mut saved = true;
        // The stores are locked for the copy only, not while it is written.
        let cookies = {
            let jar = self.state.cookie_jar.read();
            (all || jar.changes() != self.cookies).then(|| (jar.for_disk(), jar.changes()))
        };
        if let Some((jar, changes)) = cookies {
            if write(
                &jar,
                &self.directory,
                "cookie_jar.json",
                &mut self.cookies_failing,
            ) {
                self.cookies = changes;
            } else {
                saved = false;
            }
        }

        if self.hsts_left_to_the_end {
            return saved;
        }
        let hsts = {
            let list = self.state.hsts_list.read();
            (all || list.entries_map != self.hsts.entries_map).then(|| list.clone())
        };
        if let Some(list) = hsts {
            if write(
                &list,
                &self.directory,
                "hsts_list.json",
                &mut self.hsts_failing,
            ) {
                self.hsts = list;
            } else {
                saved = false;
            }
        }
        saved
    }

    /// Runs until the saver is dropped. Clearings that were asked for before are still done.
    fn run(mut self, asked: Receiver<Clearing>) {
        let mut next = Instant::now() + SAVE_INTERVAL;
        loop {
            match asked.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(clearing) => {
                    self.hsts_left_to_the_end |= clearing.all_cookies;
                    let saved = self.save(true);
                    (clearing.answer)(saved);
                },
                Err(RecvTimeoutError::Timeout) => {
                    self.save(false);
                    next = Instant::now() + SAVE_INTERVAL;
                },
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// The thread ends, after the writes that are under way or asked for, when this is dropped.
pub(crate) struct ProfileSaver {
    ask: Option<Sender<Clearing>>,
    thread: Option<JoinHandle<()>>,
}

impl ProfileSaver {
    pub(crate) fn new(state: Arc<HttpState>, directory: PathBuf) -> ProfileSaver {
        // Nothing has changed yet: the stores hold what the files do.
        let cookies = state.cookie_jar.read().changes();
        let hsts = state.hsts_list.read().clone();
        let files = Files {
            cookies,
            hsts,
            state,
            directory,
            hsts_left_to_the_end: false,
            cookies_failing: false,
            hsts_failing: false,
        };
        let (ask, asked) = channel();
        let thread = thread::Builder::new()
            .name("ProfileSaver".to_owned())
            .spawn(move || files.run(asked))
            .inspect_err(|error| warn!("no thread to write the profile: {error}"))
            .ok();
        ProfileSaver {
            ask: Some(ask),
            thread,
        }
    }

    /// Have what is left after a clearing put on the disk. `answer` is told, on the saver's
    /// thread, whether it is there. This returns at once.
    pub(crate) fn save_after_clearing(
        &self,
        all_cookies: bool,
        answer: Box<dyn FnOnce(bool) + Send>,
    ) {
        let clearing = Clearing {
            all_cookies,
            answer,
        };
        let Some(ask) = &self.ask else {
            return (clearing.answer)(false);
        };
        // There is no thread to take it.
        if let Err(SendError(clearing)) = ask.send(clearing) {
            (clearing.answer)(false);
        }
    }
}

impl Drop for ProfileSaver {
    fn drop(&mut self) {
        drop(self.ask.take());
        if let Some(thread) = self.thread.take() &&
            thread.join().is_err()
        {
            warn!("the thread that writes the profile panicked");
        }
    }
}
