// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The downloads of the window: takes the files that the engine hands over, writes them to the
//! folder, and does what each button of a row asks (`docs/design/ux/downloads.md`, rules DL1 to
//! DL13). The window shows [`Manager::list`]; it calls [`Manager::tick`] on every turn.

use std::collections::HashMap;
use std::ffi::OsStr;
#[cfg(any(windows, test))]
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::download::{
    Action, Entry, Head, State, data_ending, default_folder, file_name, part_path, unique_path,
};
use crate::download_list::{List, PRIVATE_IDS};
use crate::download_transfer::{Job, Outcome, Transfer};
use crate::engine::{Engine, Offered, PrivateSession, Source};
use crate::private_parts::{self, PrivateParts};
use crate::strings::downloads as words;
use crate::window_kind::WindowKind;

/// Called, on any thread, when a transfer has something to tell the window.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// A word for the folder that cannot be made (rule DL2).
const FOLDER_GONE: &str = words::WHY_FOLDER_GONE;

pub struct Manager {
    /// The rows of ordinary windows, which the profile keeps.
    pub list: List,
    /// The rows of private windows (rule PV2 of `docs/design/ux/windows.md`).
    private: List,
    /// The private session that each private row began in: it is asked for again with that
    /// session's cookies, and with no other (rule PV5).
    sessions: HashMap<u64, PrivateSession>,
    /// Where the unfinished file of each private row is: not `name.part` (rule PV7).
    parts: HashMap<u64, PathBuf>,
    private_parts: PrivateParts,
    folder: PathBuf,
    ask: bool,
    transfers: HashMap<u64, Transfer>,
    /// When each transfer began, and how far the file was then, for the time it still takes.
    began: HashMap<u64, (Instant, u64)>,
    wake: Wake,
    /// Set when a row changed in a way that the window shows.
    changed: bool,
    /// What the window said last for a screen reader (rule DL13's announcements): the rows that
    /// ended since the last [`Manager::take_said`], each with its number.
    said: Vec<(u64, String)>,
    /// The window that each row of this run belongs to, by the row's number.
    owners: HashMap<u64, u64>,
}

impl Manager {
    /// `profile` is the profile folder, whose `downloads.json` keeps the list (rule DL13); with
    /// none, the list is in memory only.
    pub fn new(profile: Option<&Path>, folder: Option<PathBuf>, ask: bool, wake: Wake) -> Self {
        let folder = folder.unwrap_or_else(default_folder);
        // What a run that was killed left of its private downloads (rule PV4).
        private_parts::sweep(&folder);
        Manager {
            list: match profile {
                Some(folder) => List::open(folder),
                None => List::in_memory(),
            },
            private: List::private(),
            sessions: HashMap::new(),
            parts: HashMap::new(),
            private_parts: PrivateParts::default(),
            folder,
            ask,
            transfers: HashMap::new(),
            began: HashMap::new(),
            wake,
            changed: false,
            said: Vec::new(),
            owners: HashMap::new(),
        }
    }

    /// The rows that a window of this kind shows: never those of the other kind.
    pub fn list_of(&self, kind: WindowKind) -> &List {
        match kind {
            WindowKind::Ordinary => &self.list,
            WindowKind::Private => &self.private,
        }
    }

    pub fn list_of_mut(&mut self, kind: WindowKind) -> &mut List {
        match kind {
            WindowKind::Ordinary => &mut self.list,
            WindowKind::Private => &mut self.private,
        }
    }

    /// The kind of window that the row `id` is of.
    fn kind_of(id: u64) -> WindowKind {
        if id >= PRIVATE_IDS {
            WindowKind::Private
        } else {
            WindowKind::Ordinary
        }
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.list_of(Self::kind_of(id)).get(id)
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.list_of_mut(Self::kind_of(id)).get_mut(id)
    }

    /// Whether a private download is going (rule PV5).
    pub fn has_private_running(&self) -> bool {
        self.private.running() > 0
    }

    /// The last private window was closed (rules PV4 and PV5): what is still arriving is
    /// cancelled, what was not finished leaves no `.part` file, and the rows go. A finished
    /// file stays (rule PV6).
    pub fn end_private(&mut self) {
        let rows: Vec<Entry> = self.private.all().cloned().collect();
        self.delete_parts(&rows);
        self.private = List::private();
        self.sessions.clear();
        self.parts.clear();
        self.private_parts.empty();
        self.began.retain(|id, _| *id < PRIVATE_IDS);
        self.said.retain(|(id, _)| *id < PRIVATE_IDS);
        self.owners.retain(|id, _| *id < PRIVATE_IDS);
        self.changed = true;
    }

    /// Stops what still writes for these private rows, which are going, and takes away their
    /// `.part` files.
    fn delete_parts(&mut self, rows: &[Entry]) {
        let stopping: Vec<(u64, Transfer)> = rows
            .iter()
            .filter_map(|row| Some((row.id, self.transfers.remove(&row.id)?)))
            .collect();
        for (_, transfer) in &stopping {
            transfer.stop();
        }
        // The threads let go of their files within a moment.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline &&
            stopping
                .iter()
                .any(|(_, transfer)| transfer.progress().outcome.is_none())
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        for row in rows {
            // A finished or cancelled row holds its name no more: a file of that name may be
            // another row's by now. One whose thread was still there had not let go of it.
            if stopping.iter().any(|(id, _)| *id == row.id) ||
                !matches!(row.state, State::Finished | State::Cancelled)
            {
                let _ = std::fs::remove_file(self.part_of(row));
            }
        }
    }

    /// Where the bytes of the row arrive until the file is whole. Empty, which no file is, for
    /// a private row that has not started.
    fn part_of(&self, entry: &Entry) -> PathBuf {
        if Self::kind_of(entry.id).is_private() {
            self.parts.get(&entry.id).cloned().unwrap_or_default()
        } else {
            entry.part_path()
        }
    }

    /// Takes rows off the list of private windows with `take`. Nothing would find their `.part`
    /// files at the end of the session, so they go now.
    fn take_private(&mut self, take: impl FnOnce(&mut List) -> usize) -> usize {
        let mut rows: Vec<Entry> = self.private.all().cloned().collect();
        let taken = take(&mut self.private);
        rows.retain(|row| self.private.get(row.id).is_none());
        self.delete_parts(&rows);
        taken
    }

    /// The folder that the next download goes to (rule DL2).
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Changes the folder for the downloads that start from now on.
    pub fn set_folder(&mut self, folder: Option<PathBuf>) {
        self.folder = folder.unwrap_or_else(default_folder);
        private_parts::sweep(&self.folder);
    }

    /// Changes whether each new download waits for the person (rule DL3).
    pub fn set_ask(&mut self, ask: bool) {
        self.ask = ask;
    }

    /// Takes a file that the engine offers (rule DL1): it goes to the folder at once, or waits
    /// for "Save" if the person asked to be asked (rule DL3). Answers the number of its row.
    pub fn accept(&mut self, offered: Offered) -> u64 {
        let head = offered.head.clone();
        let id = self.add_row(
            if offered.private.is_some() {
                WindowKind::Private
            } else {
                WindowKind::Ordinary
            },
            &head,
            if self.ask {
                State::Waiting
            } else {
                State::Running
            },
        );
        if let Some(session) = offered.private {
            self.sessions.insert(id, session);
        }
        if self.ask {
            // Nothing is fetched while it waits (rule DL3): the transfer is stopped by dropping
            // the file, and asked for again after "Save".
            drop(offered);
        } else {
            let job = self.job_for(id, 0, false, false);
            self.start(id, job, offered.into_source());
        }
        id
    }

    /// "Save picture" and "Save page" (issue #2492): the person asked for the file at
    /// `address`. It is fetched at once, or waits for "Save" as every download does if the
    /// person asked to be asked (rule DL3). `ending` is given to a name that has none. Answers
    /// the number of its row.
    pub fn save(
        &mut self,
        engine: &Engine,
        address: &url::Url,
        page: Option<&url::Url>,
        ending: Option<&str>,
        private: Option<PrivateSession>,
    ) -> u64 {
        let name = file_name(None, address.as_str());
        let disposition = ending
            .or_else(|| data_ending(address))
            .filter(|_| !name.contains('.'))
            .map(|ending| format!("attachment; filename=\"{name}.{ending}\""));
        let head = Head {
            url: address.to_string(),
            requested_url: address.to_string(),
            disposition,
            length: None,
            accepts_ranges: false,
            validator: None,
            referrer: page.map(url::Url::to_string),
            repeatable: true,
        };
        let kind = if private.is_some() {
            WindowKind::Private
        } else {
            WindowKind::Ordinary
        };
        let state = if self.ask {
            State::Waiting
        } else {
            State::Running
        };
        let id = self.add_row(kind, &head, state);
        if let Some(session) = private {
            self.sessions.insert(id, session);
        }
        if self.get(id).is_some_and(|entry| entry.is_running()) {
            self.fetch(engine, id, 0);
        }
        id
    }

    /// The names that the rows of `folder` hold, apart from the row `except`: a row that has not
    /// ended with a file (finished) or with nothing (cancelled) has its name, with or without a
    /// `.part` on the disk yet (rule DL2).
    fn held_names(&self, folder: &str, except: Option<u64>) -> Vec<String> {
        self.list
            .all()
            .chain(self.private.all())
            .filter(|row| {
                Some(row.id) != except &&
                    row.folder == folder &&
                    !matches!(row.state, State::Finished | State::Cancelled)
            })
            .map(|row| row.name.clone())
            .collect()
    }

    fn add_row(&mut self, kind: WindowKind, head: &Head, state: State) -> u64 {
        let name = file_name(head.disposition.as_deref(), &head.url);
        let mut entry = Entry::new(head, &self.folder, name, state);
        match std::fs::create_dir_all(&self.folder) {
            Ok(()) => {
                let held = self.held_names(&entry.folder, None);
                let path = unique_path(&self.folder, &entry.name, &held);
                if let Some(unique) = path.file_name() {
                    entry.name = unique.to_string_lossy().into_owned();
                }
            },
            Err(_) => entry.state = State::Failed(FOLDER_GONE.to_string()),
        }
        self.changed = true;
        let started = entry.name.clone();
        let id = self.list_of_mut(kind).add(entry);
        if self.get(id).is_some_and(|entry| entry.is_running()) {
            self.said
                .push((id, words::fill(words::SAID_STARTED, &[("name", &started)])));
        }
        self.list.save();
        id
    }

    fn job_for(&mut self, id: u64, start_at: u64, expect_answer: bool, partial: bool) -> Job {
        let entry = self
            .get(id)
            .expect("the row of a download that starts")
            .clone();
        if Self::kind_of(id).is_private() {
            // With nowhere to put it the path stays empty, and the transfer fails: never
            // `name.part`, which would outlive a killed program.
            let part = self
                .private_parts
                .place(Path::new(&entry.folder), id)
                .unwrap_or_default();
            self.parts.insert(id, part);
        }
        Job {
            part: self.part_of(&entry),
            path: entry.path(),
            start_at,
            // The mark of a private file names no address (rule PV6).
            address: if id >= PRIVATE_IDS {
                String::new()
            } else {
                entry.url.clone()
            },
            expect_answer,
            partial,
            total: entry.total,
        }
    }

    fn start(&mut self, id: u64, job: Job, source: Source) {
        let wake = self.wake.clone();
        let transfer = Transfer::spawn(job, source, move || wake());
        self.transfers.insert(id, transfer);
        let from = self.get(id).map_or(0, |entry| entry.received);
        self.began.insert(id, (Instant::now(), from));
        if let Some(entry) = self.get_mut(id) {
            entry.state = State::Running;
        }
        self.changed = true;
    }

    /// Does what a button of a row says (rule DL8). A press on a row that is gone, or on a button
    /// that the row's state does not have, does nothing.
    pub fn press(&mut self, engine: &Engine, id: u64, action: Action) {
        let Some(entry) = self.get(id).cloned() else {
            return;
        };
        if action != Action::Remove && !entry.actions().contains(&action) {
            return;
        }
        match action {
            Action::Save => {
                // The name may be taken by now.
                self.take_a_free_name(id, &entry);
                self.fetch(engine, id, 0);
            },
            Action::Resume => {
                let from = std::fs::metadata(self.part_of(&entry))
                    .map(|meta| meta.len())
                    .unwrap_or(0)
                    .min(entry.received);
                self.fetch(engine, id, from);
            },
            Action::Retry => {
                // Again from the start: what the earlier try left is taken away first, so that
                // the name is the same.
                let _ = std::fs::remove_file(self.part_of(&entry));
                if let Some(row) = self.get_mut(id) {
                    row.received = 0;
                }
                // A cancelled row does not hold its name: another file may have it by now.
                self.take_a_free_name(id, &entry);
                self.fetch(engine, id, 0);
            },
            Action::Pause => {
                if let Some(transfer) = self.transfers.get(&id) {
                    transfer.stop();
                }
                self.set_state(id, State::Paused);
            },
            Action::Cancel => {
                if let Some(transfer) = self.transfers.get(&id) {
                    transfer.stop();
                } else {
                    let _ = std::fs::remove_file(self.part_of(&entry));
                }
                self.set_state(id, State::Cancelled);
                if let Some(row) = self.get_mut(id) {
                    row.received = 0;
                }
            },
            Action::Open => open_file(&entry.path()),
            Action::ShowInFolder => show_in_folder(&entry.path()),
            Action::Remove => self.remove(id),
        }
        self.list.save();
    }

    /// "Remove": the row goes, and what still writes for it stops.
    fn remove(&mut self, id: u64) {
        if Self::kind_of(id).is_private() {
            self.take_private(|list| usize::from(list.remove(id).is_some()));
        } else {
            if let Some(transfer) = self.transfers.remove(&id) {
                transfer.stop();
                if let Some(entry) = self.list.get(id) {
                    let _ = std::fs::remove_file(entry.part_path());
                }
            }
            self.list.remove(id);
        }
        self.sessions.remove(&id);
        self.parts.remove(&id);
        self.changed = true;
    }

    /// About how many seconds the running download `id` still takes.
    pub fn seconds_left(&self, id: u64) -> Option<u64> {
        let entry = self.get(id).filter(|entry| entry.is_running())?;
        let (at, from) = self.began.get(&id)?;
        seconds_left(
            at.elapsed().as_secs_f64(),
            *from,
            entry.received,
            entry.total?,
        )
    }

    /// "Open folder": the folder that the next download goes to, in the system's file manager.
    pub fn open_folder(&self) {
        if std::fs::create_dir_all(&self.folder).is_ok() {
            open_file(&self.folder);
        }
    }

    /// "Clear the list" (rule DL13), which clears what the window shows.
    pub fn clear(&mut self, kind: WindowKind) {
        match kind {
            WindowKind::Ordinary => self.list.clear(),
            WindowKind::Private => {
                self.take_private(|list| {
                    list.clear();
                    0
                });
            },
        }
        self.changed = true;
        self.list.save();
    }

    /// Clears the rows that started in the time the form chose (rule CL2 of
    /// `docs/design/ux/history.md`); the files stay, and so does a download that is running.
    pub fn clear_since(&mut self, since: Option<u64>) {
        // Clearing browsing data clears both kinds alike (rule PV6).
        let private = self.take_private(|list| list.clear_since(since));
        if self.list.clear_since(since) + private > 0 {
            self.changed = true;
        }
        self.list.save();
    }

    /// Gives the row a name that nothing and no other row has (rule DL2), when its own is taken:
    /// before a file is asked for from the start, so that no two rows write one `.part`.
    fn take_a_free_name(&mut self, id: u64, entry: &Entry) {
        let held = self.held_names(&entry.folder, Some(id));
        let path = unique_path(Path::new(&entry.folder), &entry.name, &held);
        self.rename(id, &path);
    }

    fn rename(&mut self, id: u64, path: &Path) {
        let Some(name) = path.file_name() else {
            return;
        };
        if let Some(entry) = self.get_mut(id) {
            entry.name = name.to_string_lossy().into_owned();
        }
    }

    fn set_state(&mut self, id: u64, state: State) {
        if let Some(entry) = self.get_mut(id) {
            entry.state = state;
        }
        self.changed = true;
    }

    /// Asks for the file (again), from `from` on, and starts writing it.
    fn fetch(&mut self, engine: &Engine, id: u64, from: u64) {
        let Some(entry) = self.get(id).cloned() else {
            return;
        };
        let session = self.sessions.get(&id).copied();
        if id >= PRIVATE_IDS && session.is_none() {
            // Never with the cookies of an ordinary window.
            self.set_state(id, State::Failed(words::WHY_CUT.to_string()));
            return;
        }
        let range = (from > 0).then_some(from);
        let ask_url = if entry.ask_url.is_empty() {
            &entry.url
        } else {
            &entry.ask_url
        };
        match engine.fetch_download(
            ask_url,
            entry.referrer.as_deref(),
            range,
            if from > 0 {
                entry.validator.as_deref()
            } else {
                None
            },
            session,
        ) {
            Ok(source) => {
                if let Some(row) = self.get_mut(id) {
                    row.received = from;
                }
                let job = self.job_for(id, from, true, from > 0);
                self.start(id, job, source);
            },
            Err(why) => self.set_state(id, State::Failed(why)),
        }
    }

    /// A transfer of the row `id` whose file has arrived, for the next [`Manager::tick`].
    #[cfg(test)]
    pub(crate) fn end_transfer_of(&mut self, id: u64) {
        use crate::download_transfer::{Incoming, Poll};

        let job = self.job_for(id, 0, false, false);
        let done = |_| Poll::Event(Incoming::Done);
        self.transfers.insert(id, Transfer::spawn(job, done, || {}));
    }

    /// Reads how far the transfers are, and the ones that ended. Answers whether anything
    /// changed that the window shows.
    pub fn tick(&mut self) -> bool {
        let mut changed = std::mem::take(&mut self.changed);
        let mut ended = Vec::new();
        for (id, transfer) in &self.transfers {
            let progress = transfer.progress();
            let list = match Self::kind_of(*id) {
                WindowKind::Ordinary => &mut self.list,
                WindowKind::Private => &mut self.private,
            };
            if let Some(entry) = list.get_mut(*id) &&
                entry.received != progress.received
            {
                entry.received = progress.received;
                changed = true;
            }
            if let Some(outcome) = progress.outcome {
                ended.push((*id, outcome, progress.received, progress.moved_to));
            }
        }
        for (id, outcome, received, moved_to) in ended {
            self.transfers.remove(&id);
            let kind = Self::kind_of(id);
            let list = match kind {
                WindowKind::Ordinary => &mut self.list,
                WindowKind::Private => &mut self.private,
            };
            let Some(entry) = list.get_mut(id) else {
                continue;
            };
            entry.received = received;
            // The name was taken while the file arrived: it took another (rule DL2).
            if let Some(name) = moved_to.as_deref().and_then(Path::file_name) {
                entry.name = name.to_string_lossy().into_owned();
            }
            let name = entry.name.clone();
            match (outcome, entry.state.clone()) {
                (Outcome::Finished, _) => {
                    entry.state = State::Finished;
                    entry.total = Some(received);
                    self.said
                        .push((id, words::fill(words::SAID_FINISHED, &[("name", &name)])));
                },
                (Outcome::Failed(why), State::Running) => {
                    entry.state = State::Failed(why);
                    self.said
                        .push((id, words::fill(words::SAID_FAILED, &[("name", &name)])));
                },
                // Stopped on purpose: the row already says what the person asked for. A part
                // file that was cancelled is taken away now that the thread has let go of it.
                (_, State::Cancelled) => {
                    entry.received = 0;
                    // Not `self.part_of`: `entry` is borrowed from the list.
                    let part = match kind {
                        WindowKind::Ordinary => part_path(&entry.path()),
                        WindowKind::Private => self.parts.get(&id).cloned().unwrap_or_default(),
                    };
                    let _ = std::fs::remove_file(part);
                },
                _ => {},
            }
            changed = true;
            self.list.save();
        }
        changed
    }

    /// The row `id` belongs to the window with the number `window`, which alone is told what
    /// becomes of it.
    pub fn belongs_to(&mut self, id: u64, window: u64) {
        self.owners.insert(id, window);
    }

    /// The window is closed: its rows belong to none.
    pub fn window_gone(&mut self, window: u64) {
        self.owners.retain(|_, owner| *owner != window);
    }

    /// The announcements for a screen reader of the window with the number `window`, of this
    /// kind, made since its last call: those of its rows, and of the rows of its kind that
    /// belong to no window. The name of a private file is never said in an ordinary window.
    pub fn take_said(&mut self, window: u64, kind: WindowKind) -> Vec<String> {
        let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.said)
            .into_iter()
            .partition(|(id, _)| match self.owners.get(id) {
                Some(owner) => *owner == window,
                None => Self::kind_of(*id) == kind,
            });
        self.said = others;
        mine.into_iter().map(|(_, said)| said).collect()
    }

    /// Makes an announcement about the row `id`, as the end of its transfer does.
    #[cfg(test)]
    pub(crate) fn say(&mut self, id: u64, words: &str) {
        self.said.push((id, words.to_owned()));
    }

    /// Whether a transfer is going (the window must keep turning).
    pub fn is_busy(&self) -> bool {
        !self.transfers.is_empty()
    }

    /// Stops every transfer, at the end of the window (rule DL10); the rows keep their part
    /// files, and the list is written.
    pub fn stop_all(&mut self) {
        for transfer in self.transfers.values() {
            transfer.stop();
        }
        self.list.save();
    }
}

/// What is left of a transfer that began `elapsed` seconds ago at byte `from`, at the speed it
/// has had since. Nothing in the first two seconds, when the speed says little, or without a
/// byte since.
fn seconds_left(elapsed: f64, from: u64, received: u64, total: u64) -> Option<u64> {
    let arrived = received.checked_sub(from).filter(|arrived| *arrived > 0)?;
    let left = total.checked_sub(received).filter(|left| *left > 0)?;
    (elapsed >= 2.0).then(|| (left as f64 * elapsed / arrived as f64).ceil() as u64)
}

/// Asks the system to open a folder in its file manager.
pub fn open(folder: &Path) {
    open_file(&std::path::absolute(folder).unwrap_or_else(|_| folder.to_owned()));
}

/// Asks the system to open a file as it would from its own file manager (rule DL8). A file is
/// never opened by itself.
fn open_file(path: &Path) {
    #[cfg(windows)]
    start_explorer(&for_explorer("", path));
    #[cfg(target_os = "macos")]
    start(Path::new("open"), &[path.as_os_str()]);
    #[cfg(not(any(windows, target_os = "macos")))]
    start(Path::new("xdg-open"), &[path.as_os_str()]);
}

/// Asks the system to show a file in its folder (rule DL8).
fn show_in_folder(path: &Path) {
    #[cfg(windows)]
    start_explorer(&for_explorer("/select,", path));
    #[cfg(target_os = "macos")]
    start(Path::new("open"), &[OsStr::new("-R"), path.as_os_str()]);
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let folder = path.parent().unwrap_or(path);
        start(Path::new("xdg-open"), &[folder.as_os_str()]);
    }
}

/// What Windows' file manager reads after its name: `switch` and then `path`, always in quotes,
/// also when it holds no space. The file manager cuts its line into arguments by rules of its
/// own, so the line is passed as written. A path on Windows holds no quotation mark.
#[cfg(any(windows, test))]
fn for_explorer(switch: &str, path: &Path) -> OsString {
    let mut line = OsString::from(switch);
    line.push("\"");
    line.push(path);
    line.push("\"");
    line
}

/// Windows' file manager, by its path: nothing is searched for.
#[cfg(windows)]
fn explorer() -> PathBuf {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(windows).join("explorer.exe")
}

#[cfg(windows)]
fn start_explorer(arguments: &OsStr) {
    let _ = preck_process::start_program_with_line(&explorer(), arguments);
}

/// Starts a program of the system. Not with Rust's `Command`: on Windows a program that it
/// starts while a content process is starting can inherit that process's first channels (issue
/// #1066). A failure is that nothing opens.
#[cfg(not(windows))]
fn start(program: &Path, arguments: &[&OsStr]) {
    let _ = preck_process::start_program(program, arguments);
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command as Process;
    use std::time::{Duration, Instant};

    use super::{Manager, PRIVATE_IDS, for_explorer, seconds_left};
    use crate::download::{Head, State};
    use crate::download_transfer::{Incoming, Poll};
    use crate::window_kind::WindowKind;

    /// A private row in this state, with nothing written for it.
    fn bare_row(manager: &mut Manager, state: State) -> u64 {
        let head = Head {
            url: "http://example.org/a.bin".to_owned(),
            ..Head::default()
        };
        let id = manager.add_row(WindowKind::Private, &head, state);
        assert!(id >= PRIVATE_IDS);
        id
    }

    /// A private row in this state with a `.part` file, in `folder`.
    fn row(manager: &mut Manager, state: State) -> (u64, std::path::PathBuf) {
        let id = bare_row(manager, state);
        let part = manager.job_for(id, 0, false, false).part;
        std::fs::write(&part, b"sesame").expect("written");
        (id, part)
    }

    #[test]
    fn a_private_row_that_goes_takes_its_part_file() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut manager = Manager::new(
            None,
            Some(folder.path().to_owned()),
            false,
            std::sync::Arc::new(|| {}),
        );
        let gone = |part: &Path| assert!(!part.exists(), "{}", part.display());

        for state in [State::Paused, State::Failed("cut".to_owned())] {
            let (_, part) = row(&mut manager, state.clone());
            manager.clear(WindowKind::Private);
            gone(&part);
            let (_, part) = row(&mut manager, state);
            manager.clear_since(None);
            gone(&part);
        }
        let (id, part) = row(&mut manager, State::Paused);
        manager.remove(id);
        gone(&part);

        // Cancelled, and the window closes before the thread was looked at.
        let (id, part) = row(&mut manager, State::Running);
        manager.end_transfer_of(id);
        manager.set_state(id, State::Cancelled);
        manager.end_private();
        gone(&part);

        // The same, cleared from the list first.
        let (id, part) = row(&mut manager, State::Running);
        manager.end_transfer_of(id);
        manager.set_state(id, State::Cancelled);
        manager.clear(WindowKind::Private);
        gone(&part);
    }

    fn manager(folder: &Path) -> Manager {
        Manager::new(
            None,
            Some(folder.to_owned()),
            false,
            std::sync::Arc::new(|| {}),
        )
    }

    /// The unfinished files under `folder`, hidden folders included, that have bytes.
    fn unfinished(folder: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(folder).expect("read").flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(unfinished(&path));
            } else if path.extension().is_some_and(|end| end == "part") &&
                entry.metadata().is_ok_and(|file| file.len() > 0)
            {
                found.push(path);
            }
        }
        found
    }

    /// The folder for downloads of the run that is to be killed.
    const KILLED: &str = "PRECK_TEST_KILLED_PRIVATE_DOWNLOAD";

    #[test]
    fn a_killed_private_download_is_gone_at_the_next_start() {
        if let Some(folder) = std::env::var_os(KILLED) {
            // A private download of a file that never ends.
            let mut manager = manager(Path::new(&folder));
            // No file with bytes before the transfer: the parent takes the first one it sees
            // for the transfer's, and kills this run.
            let id = bare_row(&mut manager, State::Running);
            let job = manager.job_for(id, 0, false, false);
            let mut sent = false;
            let source = move |wait| {
                if std::mem::replace(&mut sent, true) {
                    std::thread::sleep(wait);
                    Poll::Idle
                } else {
                    Poll::Event(Incoming::Data(b"sesame".to_vec()))
                }
            };
            let _transfer = crate::download_transfer::Transfer::spawn(job, source, || {});
            std::thread::sleep(Duration::from_secs(120));
            return;
        }
        let folder = tempfile::tempdir().expect("a folder");
        let mut child = Process::new(std::env::current_exe().expect("this program"))
            .args([
                "--exact",
                "download_manager::tests::a_killed_private_download_is_gone_at_the_next_start",
            ])
            .env(KILLED, folder.path())
            .spawn()
            .expect("started");
        let deadline = Instant::now() + Duration::from_secs(60);
        while unfinished(folder.path()).is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        child.kill().expect("killed");
        child.wait().expect("ended");

        assert_eq!(
            unfinished(folder.path()).len(),
            1,
            "what the killed run left"
        );
        let _next = manager(folder.path());
        assert_eq!(std::fs::read_dir(folder.path()).expect("read").count(), 0);
    }

    #[test]
    fn a_private_part_of_a_run_that_goes_is_left_alone() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut first = manager(folder.path());
        let (_, part) = row(&mut first, State::Paused);
        // Its name says nothing of the file.
        assert!(
            !part.to_string_lossy().contains("a.bin"),
            "{}",
            part.display()
        );
        assert!(!folder.path().join("a.bin.part").exists());

        let _second = manager(folder.path());
        assert!(part.is_file());
        first.end_private();
        assert_eq!(std::fs::read_dir(folder.path()).expect("read").count(), 0);
    }

    #[test]
    fn the_time_left_is_at_the_speed_since_the_transfer_began() {
        // 20 of the 100 bytes came in 4 seconds, from byte 40 on: 40 are left.
        assert_eq!(seconds_left(4.0, 40, 60, 100), Some(8));
        assert_eq!(seconds_left(1.0, 40, 60, 100), None);
        assert_eq!(seconds_left(4.0, 40, 40, 100), None);
        assert_eq!(seconds_left(4.0, 40, 100, 100), None);
    }

    #[test]
    fn the_file_manager_gets_a_path_always_in_quotes() {
        for path in [r"C:\d\a,b.txt", r"C:\d e\a;b=c.txt"] {
            assert_eq!(for_explorer("", Path::new(path)), *format!("\"{path}\""));
            assert_eq!(
                for_explorer("/select,", Path::new(path)),
                *format!("/select,\"{path}\"")
            );
        }
    }
}
