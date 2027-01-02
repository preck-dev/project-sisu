// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How much IndexedDB may keep: a limit for each site and one for all sites together
//! (issue #2765).
//!
//! Only the limit of its own site makes a write fail: else its answer would tell a site what the
//! others keep. When a write would take all sites together past their limit, whole sites are
//! deleted to make room, the least recently used first. A site that is persistent, has a
//! database open, requests that still run or a document in a tab stays, as does the writer's;
//! if deleting the others is not enough, the write fails, as in Firefox.
//!
//! A write that needs room is taken back, waits until the chosen sites are deleted and is then
//! done again: it holds no lock of its database while it waits. It stands only if all that is
//! left counts within the limit: a site that is to stay by then makes another one go, or the
//! write fails. A write that fails so may still have cost a site that was deleted before
//! another chosen one was kept.
//!
//! A site that is deleted loses its IndexedDB databases and its `localStorage`. Its caches
//! stay: they are held in memory only, are gone when the browser ends and count toward no
//! limit. Session storage belongs to a tab, and cookies are not what this standard stores.
//! A site of which a database could not be deleted keeps counting, and is not chosen again
//! before the next start.
//!
//! The limits are Firefox's for storage that a person has not made persistent: a site has a
//! tenth of the disk and at most 10 GiB, all sites together half of the disk
//! (<https://developer.mozilla.org/en-US/docs/Web/API/Storage_API/Storage_quotas_and_eviction_criteria>).
//! They come from the size of the disk and not from the free space, and on a disk of 100 GiB or
//! more every computer tells a site the same number. Private pages keep their data in memory, so
//! theirs are much smaller.
//!
//! What counts is the pages of a database that are in use, so that what a page deletes is free
//! at once. The file shrinks when the transaction has ended, and a long write-ahead log is cut.
//! A database that was made before there were limits cannot shrink, so all of its file counts.
//!
//! One ledger is shared by the client storage thread, which knows the databases and answers
//! `navigator.storage.estimate()`, and the IndexedDB threads, which write.

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

use net_traits::pub_domains::registered_domain_name;
use rusqlite::{Connection, OpenFlags};
use servo_config::pref;
use servo_url::ServoUrl;
use vedro::{DATABASE_FILE, StoredDatabase, database_in};

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

/// The most that one site may keep, however large the disk is.
const MOST_FOR_A_SITE: u64 = 10 * GIB;
/// What all sites together may keep where the size of the disk cannot be read.
const TOTAL_WITHOUT_A_DISK_SIZE: u64 = 50 * GIB;
const PRIVATE_SITE: u64 = 100 * MIB;
const PRIVATE_TOTAL: u64 = 500 * MIB;

/// How long measuring a database waits for one who writes to it.
const WAIT_TO_MEASURE: Duration = Duration::from_millis(100);

/// How often one write has room made for it. Each time, a chosen site was kept after all.
const ROUNDS_TO_MAKE_ROOM: usize = 8;

/// What a write gets that may need other sites to be deleted.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Room {
    /// It fits, and is noted.
    Made,
    /// It does not fit, and deleting does not help.
    Refused,
    /// The sites of [`Quota::doomed`] have to be deleted first.
    Wanted,
}

/// Has the sites of [`Quota::doomed`] deleted, and waits for it. `false` if it cannot.
type RoomMaker = Box<dyn Fn() -> bool + Send + Sync>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Limits {
    pub site: u64,
    pub total: u64,
}

impl Limits {
    /// For ordinary pages, whose data is on a disk of `disk` bytes.
    pub fn of_disk(disk: Option<u64>) -> Limits {
        match disk {
            Some(disk) => Limits {
                site: (disk / 10).min(MOST_FOR_A_SITE),
                total: disk / 2,
            },
            None => Limits {
                site: MOST_FOR_A_SITE,
                total: TOTAL_WITHOUT_A_DISK_SIZE,
            },
        }
    }

    pub fn private() -> Limits {
        Limits {
            site: PRIVATE_SITE,
            total: PRIVATE_TOTAL,
        }
    }
}

/// The site that `origin` counts for, as clearing and the list of sites name it.
pub(crate) fn site_of(origin: &str) -> String {
    ServoUrl::parse(origin)
        .ok()
        .and_then(|url| registered_domain_name(&url))
        .map_or_else(|| origin.to_owned(), |host| host.to_string())
}

/// The bytes of the database of `connection` that count: the pages in use, or the whole file
/// if free pages cannot be given back to the disk.
pub(crate) fn live_size(connection: &Connection) -> rusqlite::Result<u64> {
    let read = |pragma: &str| connection.query_row(pragma, [], |row| row.get::<_, i64>(0));
    let free = if read("PRAGMA auto_vacuum;")? == 0 {
        0
    } else {
        read("PRAGMA freelist_count;")?
    };
    let pages = read("PRAGMA page_count;")?.saturating_sub(free);
    let bytes = pages.saturating_mul(read("PRAGMA page_size;")?);
    Ok(bytes.try_into().unwrap_or(0))
}

/// The size of a stored database that nobody has measured yet. `None` if it cannot be read now.
fn measure(directory: &Path) -> Option<u64> {
    let database = database_in(directory, DATABASE_FILE);
    // Without `SQLITE_OPEN_CREATE`: nothing is made by looking.
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE |
        OpenFlags::SQLITE_OPEN_URI |
        OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(database, flags)
        .and_then(|connection| {
            connection.busy_timeout(WAIT_TO_MEASURE)?;
            live_size(&connection)
        })
        .ok()
}

struct Entry {
    site: String,
    /// `None` until it is first needed.
    size: Option<u64>,
    /// When it was last opened. `None` if not since the start.
    used: Option<SystemTime>,
    /// Deleting it failed. Its site is not chosen to make room again.
    stuck: bool,
}

impl Entry {
    /// The size, measured now if nobody has done it. A failure is not remembered.
    fn size(&mut self, directory: &Path) -> u64 {
        if self.size.is_none() {
            self.size = measure(directory);
        }
        self.size.unwrap_or(0)
    }

    /// When the database was last opened, also before the start: with `files`, its file has
    /// that time.
    fn last_used(&self, directory: &Path, files: bool) -> SystemTime {
        self.used
            .or_else(|| {
                if !files {
                    return None;
                }
                std::fs::metadata(directory.join(DATABASE_FILE))
                    .and_then(|file| file.modified())
                    .ok()
            })
            .unwrap_or(SystemTime::UNIX_EPOCH)
    }
}

/// The databases of one group of storage threads, by their directory.
#[derive(Default)]
struct Ledger {
    entries: HashMap<PathBuf, Entry>,
    /// The sites that a page has open, waits to open, has a transaction of, or has requests
    /// running for.
    in_use: HashSet<String>,
    /// The sites that have a document in a tab.
    in_tabs: HashSet<String>,
    /// The sites that the person allowed to keep their data.
    persistent: HashSet<String>,
    /// Whether the persistent sites could not be listed. Nothing is deleted then.
    persistent_unknown: bool,
    /// The sites that are to be deleted for a write that waits. What they keep counts until
    /// they are gone.
    doomed: HashSet<String>,
}

pub(crate) struct Quota {
    limits: Limits,
    /// Whether the databases are files. Those of private pages are in memory, and nothing of
    /// the disk is looked at or written for them.
    files: bool,
    ledger: Mutex<Ledger>,
    /// Set by the IndexedDB thread, which has the databases open.
    room_maker: OnceLock<RoomMaker>,
    /// The IndexedDB thread waits for writes to end: none may wait for it.
    writes_awaited: AtomicBool,
}

impl Quota {
    pub fn new(limits: Limits) -> Quota {
        Quota {
            limits,
            files: true,
            ledger: Default::default(),
            room_maker: OnceLock::new(),
            writes_awaited: AtomicBool::new(false),
        }
    }

    /// For databases that are in memory.
    pub fn in_memory(limits: Limits) -> Quota {
        Quota {
            files: false,
            ..Quota::new(limits)
        }
    }

    fn ledger(&self) -> MutexGuard<'_, Ledger> {
        self.ledger.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The limit of one site. A preference lowers it for tests.
    fn site_limit(&self) -> u64 {
        match u64::try_from(pref!(dom_indexeddb_site_limit_bytes)) {
            Ok(limit) if limit > 0 => limit,
            _ => self.limits.site,
        }
    }

    /// The limit of all sites together. A preference lowers it for tests.
    fn total_limit(&self) -> u64 {
        match u64::try_from(pref!(dom_indexeddb_total_limit_bytes)) {
            Ok(limit) if limit > 0 => limit,
            _ => self.limits.total,
        }
    }

    /// Takes `room_maker` as what [`Quota::make_room`] has sites deleted with.
    pub fn set_room_maker(&self, room_maker: impl Fn() -> bool + Send + Sync + 'static) {
        let _ = self.room_maker.set(Box::new(room_maker));
    }

    pub fn set_writes_awaited(&self, awaited: bool) {
        self.writes_awaited.store(awaited, Ordering::SeqCst);
    }

    pub fn writes_awaited(&self) -> bool {
        self.writes_awaited.load(Ordering::SeqCst)
    }

    /// Whether the site is one to keep for a tab or for being persistent.
    pub fn stays(&self, site: &str) -> bool {
        let ledger = self.ledger();
        ledger.persistent_unknown ||
            ledger.in_tabs.contains(site) ||
            ledger.persistent.contains(site)
    }

    /// Takes `databases` as the ones that there are. What is known about one is kept.
    pub fn sync(&self, databases: &[StoredDatabase]) {
        let mut ledger = self.ledger();
        let mut known = std::mem::take(&mut ledger.entries);
        for database in databases {
            let entry = known.remove(&database.path).unwrap_or_else(|| Entry {
                site: site_of(&database.origin),
                size: None,
                used: None,
                stuck: false,
            });
            ledger.entries.insert(database.path.clone(), entry);
        }
        // One that could not be deleted counts for as long as it is on the disk, also when
        // the list has let go of it.
        ledger
            .entries
            .extend(known.into_iter().filter(|(path, entry)| {
                entry.stuck && self.files && path.try_exists().unwrap_or(true)
            }));
        let Ledger {
            entries, doomed, ..
        } = &mut *ledger;
        doomed.retain(|site| entries.values().any(|entry| &entry.site == site));
    }

    /// Takes the sites of `origins` as the ones in use.
    pub fn set_in_use(&self, origins: impl Iterator<Item = String>) {
        self.ledger().in_use = origins.map(|origin| site_of(&origin)).collect();
    }

    /// The `sites` are in use after all: those that were to be deleted stay.
    pub fn keep_in_use(&self, sites: &[String]) {
        let mut ledger = self.ledger();
        for site in sites {
            ledger.doomed.remove(site);
            ledger.in_use.insert(site.clone());
        }
    }

    /// Takes the sites of `origins` as the ones that have a document in a tab. One of them that
    /// was to be deleted stays.
    pub fn set_in_tabs(&self, origins: impl Iterator<Item = String>) {
        let mut ledger = self.ledger();
        let Ledger {
            in_tabs, doomed, ..
        } = &mut *ledger;
        *in_tabs = origins.map(|origin| site_of(&origin)).collect();
        doomed.retain(|site| !in_tabs.contains(site));
    }

    /// Takes `origins` as the persistent ones. `None` if they cannot be listed. A site that
    /// was to be deleted and is persistent now stays.
    pub fn set_persistent(&self, origins: Option<Vec<String>>) {
        let mut ledger = self.ledger();
        ledger.persistent_unknown = origins.is_none();
        let Some(origins) = origins else {
            ledger.doomed.clear();
            return;
        };
        let Ledger {
            persistent, doomed, ..
        } = &mut *ledger;
        *persistent = origins.iter().map(|origin| site_of(origin)).collect();
        doomed.retain(|site| !persistent.contains(site));
    }

    /// Takes note that the databases that `failed` names, by directory and site, could not be
    /// deleted. They count on, and their sites are not to be deleted any more.
    pub fn not_deleted(&self, failed: impl Fn(&Path, &str) -> bool) {
        let mut ledger = self.ledger();
        let Ledger {
            entries, doomed, ..
        } = &mut *ledger;
        for (path, entry) in entries {
            if failed(path, &entry.site) {
                // Known now, as it may not be readable later.
                entry.size(path);
                entry.stuck = true;
                doomed.remove(&entry.site);
            }
        }
    }

    /// The sites that are to be deleted.
    pub fn doomed(&self) -> Vec<String> {
        let mut doomed: Vec<_> = self.ledger().doomed.iter().cloned().collect();
        doomed.sort();
        doomed
    }

    /// Takes note that the database in `path` was opened. The time of its file keeps it for the
    /// next start; a database in memory has no file.
    pub fn opened(&self, path: &Path) {
        let now = SystemTime::now();
        if let Some(entry) = self.ledger().entries.get_mut(path) {
            entry.used = Some(now);
        }
        if !self.files {
            return;
        }
        let file = std::fs::File::options()
            .write(true)
            .open(path.join(DATABASE_FILE));
        if let Err(error) = file.and_then(|file| file.set_modified(now)) &&
            error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("The time a database was opened is not kept: {error}");
        }
    }

    /// The bytes that `site` keeps, without the database in `except`.
    fn used(ledger: &mut Ledger, site: &str, except: Option<&Path>) -> u64 {
        ledger
            .entries
            .iter_mut()
            .filter(|(path, entry)| entry.site == site && except != Some(path.as_path()))
            .fold(0, |sum, (path, entry)| sum.saturating_add(entry.size(path)))
    }

    /// The sites to delete so that all together keep no more than they may, with `size` bytes
    /// in the database in `path`: the least recently used ones that may go. `None` if deleting
    /// all of those is not enough.
    fn sites_to_evict(
        &self,
        ledger: &mut Ledger,
        path: &Path,
        writer: &str,
        size: u64,
    ) -> Option<Vec<String>> {
        let Ledger {
            entries,
            in_use,
            in_tabs,
            persistent,
            persistent_unknown,
            ..
        } = ledger;
        let limit = self.total_limit();
        let mut total = entries
            .iter_mut()
            .filter(|(other, _)| other.as_path() != path)
            .fold(size, |sum, (other, entry)| {
                sum.saturating_add(entry.size(other))
            });
        if total <= limit {
            return Some(Vec::new());
        }
        if *persistent_unknown {
            return None;
        }
        // For each site that may go: what it keeps, and when it was last used.
        let mut sites: HashMap<&str, (u64, SystemTime)> = HashMap::new();
        let stuck: HashSet<String> = entries
            .values()
            .filter(|entry| entry.stuck)
            .map(|entry| entry.site.clone())
            .collect();
        for (other, entry) in entries.iter_mut() {
            let site = entry.site.as_str();
            if site == writer ||
                in_use.contains(site) ||
                in_tabs.contains(site) ||
                stuck.contains(site) ||
                persistent.contains(site)
            {
                continue;
            }
            let (size, used) = (entry.size(other), entry.last_used(other, self.files));
            let kept = sites
                .entry(entry.site.as_str())
                .or_insert((0, SystemTime::UNIX_EPOCH));
            kept.0 = kept.0.saturating_add(size);
            kept.1 = kept.1.max(used);
        }
        let mut sites: Vec<_> = sites
            .into_iter()
            .filter(|(_, (size, _))| *size > 0)
            .collect();
        sites.sort_by(|(a, (_, used_a)), (b, (_, used_b))| (used_a, a).cmp(&(used_b, b)));
        let mut evicted = Vec::new();
        for (site, (size, _)) in sites {
            if total <= limit {
                break;
            }
            total = total.saturating_sub(size);
            evicted.push(site.to_owned());
        }
        (total <= limit).then_some(evicted)
    }

    /// `navigator.storage.estimate()`: what the site of `origin` keeps, and its limit.
    pub fn estimate(&self, origin: &str) -> (u64, u64) {
        let used = Self::used(&mut self.ledger(), &site_of(origin), None);
        (used, self.site_limit())
    }

    /// Has the sites of [`Quota::doomed`] deleted by the room maker, and waits for it.
    pub fn make_room(&self) -> bool {
        self.room_maker.get().is_some_and(|make_room| make_room())
    }

    /// Whether the database in `path` may have `size` bytes, and takes note if it may. One that
    /// does not grow always may. Sites that have to go for it are deleted before this returns.
    #[cfg(test)]
    pub fn grow(&self, path: &Path, size: u64) -> bool {
        self.admit(path, size, || self.make_room())
    }

    /// As [`Quota::grow`], with `make_room` to delete the sites of [`Quota::doomed`].
    pub fn admit(&self, path: &Path, size: u64, make_room: impl FnMut() -> bool) -> bool {
        let attempt = || Ok::<_, Infallible>(self.try_grow(path, size));
        self.with_room(attempt, make_room) == Ok(true)
    }

    /// Runs `attempt`, which asks [`Quota::try_grow`], until it has its room or cannot get it.
    /// `make_room` runs between two attempts, when `attempt` has let go of all that it holds.
    pub fn with_room<E>(
        &self,
        mut attempt: impl FnMut() -> Result<Room, E>,
        mut make_room: impl FnMut() -> bool,
    ) -> Result<bool, E> {
        for _ in 0..ROUNDS_TO_MAKE_ROOM {
            match attempt()? {
                Room::Made => return Ok(true),
                Room::Refused => return Ok(false),
                Room::Wanted => {
                    if !make_room() {
                        break;
                    }
                },
            }
        }
        // What is still chosen stays: its write is refused.
        self.ledger().doomed.clear();
        Ok(false)
    }

    /// Takes note of `size` bytes in the database in `path` if they fit now, and chooses the
    /// sites to delete if they would fit without those.
    pub fn try_grow(&self, path: &Path, size: u64) -> Room {
        let mut ledger = self.ledger();
        let Some(entry) = ledger.entries.get_mut(path) else {
            // Deleted while it was written to.
            return Room::Made;
        };
        if size <= entry.size(path) {
            entry.size = Some(size);
            return Room::Made;
        }
        let site = entry.site.clone();
        let of_site = Self::used(&mut ledger, &site, Some(path));
        if of_site.saturating_add(size) > self.site_limit() {
            return Room::Refused;
        }
        let Some(evicted) = self.sites_to_evict(&mut ledger, path, &site, size) else {
            return Room::Refused;
        };
        if !evicted.is_empty() {
            ledger.doomed.extend(evicted);
            return Room::Wanted;
        }
        if let Some(entry) = ledger.entries.get_mut(path) {
            entry.size = Some(size);
        }
        Room::Made
    }

    /// Takes note of what a database has after it was written to, whatever the limits.
    pub fn record(&self, path: &Path, size: u64) {
        if let Some(entry) = self.ledger().entries.get_mut(path) {
            entry.size = Some(size);
        }
    }
}

/// The size of the disk that holds `path`, in bytes.
#[cfg(unix)]
pub(crate) fn disk_size(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;

    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` ends in a zero byte, and `stat` has room for one `statvfs`.
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: the call succeeded, so it filled `stat`.
    let stat = unsafe { stat.assume_init() };
    #[allow(clippy::unnecessary_cast)] // The types differ between systems.
    let size = (stat.f_blocks as u64).saturating_mul(stat.f_frsize as u64);
    Some(size)
}

/// The size of the disk that holds `path`, in bytes.
#[cfg(windows)]
pub(crate) fn disk_size(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut size = 0_u64;
    // SAFETY: `path` ends in a zero, `size` is a `u64`, and the other two are not asked for.
    let found = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
        )
    };
    (found != 0).then_some(size)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn disk_size(_: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    // Which part of a name is the site is read from a resource.
    use servo_default_resources as _;

    use super::*;

    fn database(origin: &str, path: &str) -> StoredDatabase {
        StoredDatabase {
            bottle_id: 1,
            name: "db".to_owned(),
            origin: origin.to_owned(),
            path: PathBuf::from(path),
        }
    }

    /// Deletes what is chosen, as the storage threads do, among `databases`.
    fn delete_chosen(quota: &Quota, databases: &mut Vec<StoredDatabase>) -> bool {
        let chosen = quota.doomed();
        databases.retain(|database| !chosen.contains(&site_of(&database.origin)));
        quota.sync(databases);
        true
    }

    #[test]
    fn limits_follow_the_disk() {
        assert_eq!(
            Limits::of_disk(Some(40 * GIB)),
            Limits {
                site: 4 * GIB,
                total: 20 * GIB
            }
        );
        assert_eq!(Limits::of_disk(Some(1000 * GIB)).site, 10 * GIB);
        assert_eq!(Limits::of_disk(Some(1000 * GIB)).total, 500 * GIB);
        assert_eq!(Limits::of_disk(None).site, 10 * GIB);
    }

    #[test]
    fn the_disk_of_a_directory_has_a_size() {
        assert!(disk_size(&std::env::temp_dir()).is_some_and(|size| size > 0));
    }

    #[test]
    fn a_site_has_a_limit() {
        let quota = Quota::new(Limits {
            site: 100,
            total: 1000,
        });
        quota.sync(&[
            database("https://a.example.com", "/none/a"),
            database("https://b.example.com", "/none/b"),
            database("https://example.org", "/none/c"),
        ]);
        let [a, b, c] = ["/none/a", "/none/b", "/none/c"].map(Path::new);
        assert!(quota.grow(a, 60));
        assert!(quota.grow(b, 40));
        // The two origins are one site.
        assert!(!quota.grow(b, 41));
        assert_eq!(quota.estimate("https://example.com"), (100, 100));
        assert!(quota.grow(c, 100));
        assert_eq!(quota.estimate("https://example.org"), (100, 100));
        // What is deleted is free again, and a database that does not grow may always be kept.
        quota.record(a, 10);
        assert!(quota.grow(b, 90));
        quota.record(a, 500);
        assert!(quota.grow(b, 90));
        assert!(!quota.grow(b, 91));
        // A database that is gone counts no more.
        quota.sync(&[database("https://b.example.com", "/none/b")]);
        assert_eq!(quota.estimate("https://example.com"), (90, 100));
    }

    /// In both kinds of window: they differ in their limits only.
    #[test]
    fn room_is_made_by_the_oldest_site_or_the_write_fails() {
        let [a, b, e] = ["/none/a", "/none/b", "/none/e"].map(Path::new);
        let databases = [
            database("https://a.test", "/none/a"),
            database("https://b.test", "/none/b"),
            database("https://e.test", "/none/e"),
        ];
        let limits = Limits {
            site: 100,
            total: 250,
        };
        let full = |of_b| {
            let quota = Quota::new(limits);
            quota.sync(&databases);
            quota.opened(b);
            // Apart, also where the clock is coarse.
            std::thread::sleep(Duration::from_millis(20));
            quota.opened(a);
            assert!(quota.grow(a, 100));
            assert!(quota.grow(b, of_b));
            quota
        };
        let names = |sites: &[&str]| {
            sites
                .iter()
                .map(|&site| site.to_owned())
                .collect::<Vec<_>>()
        };

        // What the others keep does not change the answer, while one of them can go.
        let quota = full(0);
        assert_eq!(quota.try_grow(e, 100), Room::Made);
        assert!(quota.doomed().is_empty());
        let quota = full(100);
        assert_eq!(quota.try_grow(e, 100), Room::Wanted);
        assert_eq!(quota.doomed(), ["b.test"]);
        // Nothing is noted before it is gone, and it is forgotten once it is.
        assert_eq!(quota.estimate("https://e.test").0, 0);
        quota.sync(&[databases[0].clone(), databases[2].clone()]);
        assert!(quota.doomed().is_empty());
        assert_eq!(quota.try_grow(e, 100), Room::Made);

        // Open ones stay. Nothing is left to delete, so the write fails and nothing goes.
        let quota = full(100);
        quota.set_in_use(names(&["https://a.test", "https://b.test"]).into_iter());
        assert_eq!(quota.try_grow(e, 100), Room::Refused);
        assert!(quota.doomed().is_empty());
        assert_eq!(quota.estimate("https://e.test").0, 0);
        assert_eq!(quota.try_grow(e, 50), Room::Made);
        // One is closed: it goes, though it was used last.
        quota.set_in_use(names(&["https://b.test"]).into_iter());
        assert_eq!(quota.try_grow(e, 100), Room::Wanted);
        assert_eq!(quota.doomed(), ["a.test"]);

        // Persistent ones stay too.
        let quota = full(100);
        quota.set_persistent(Some(names(&["https://b.test"])));
        assert_eq!(quota.try_grow(e, 100), Room::Wanted);
        assert_eq!(quota.doomed(), ["a.test"]);
        let quota = full(100);
        quota.set_persistent(None);
        assert_eq!(quota.try_grow(e, 100), Room::Refused);

        // One with a document in a tab stays, without an open database.
        let quota = full(100);
        quota.set_in_tabs(names(&["https://b.test"]).into_iter());
        assert_eq!(quota.try_grow(e, 100), Room::Wanted);
        assert_eq!(quota.doomed(), ["a.test"]);
    }

    /// A chosen site that gets a tab before it is deleted: no write stands without its room.
    #[test]
    fn a_write_stands_only_when_its_room_is_made() {
        let [a, b, e] = ["/none/a", "/none/b", "/none/e"].map(Path::new);
        let all = vec![
            database("https://a.test", "/none/a"),
            database("https://b.test", "/none/b"),
            database("https://e.test", "/none/e"),
        ];
        let full = || {
            let quota = Quota::new(Limits {
                site: 100,
                total: 200,
            });
            quota.sync(&all);
            quota.record(a, 100);
            quota.record(b, 100);
            quota
        };
        let kept = |quota: &Quota| {
            ["a", "b", "e"].map(|name| quota.estimate(&format!("https://{name}.test")).0)
        };
        // The first time, `tabs` are there before anything is deleted.
        let write = |quota: &Quota, tabs: &[&str]| {
            let mut databases = all.clone();
            let mut first = true;
            quota.admit(e, 100, || {
                if std::mem::take(&mut first) {
                    assert_eq!(quota.doomed(), ["a.test"]);
                    quota.set_in_tabs(tabs.iter().map(|&tab| tab.to_owned()));
                }
                delete_chosen(quota, &mut databases)
            })
        };

        // Another one goes instead.
        let quota = full();
        assert!(write(&quota, &["https://a.test"]));
        assert_eq!(kept(&quota), [100, 0, 100]);
        // Or the write fails.
        let quota = full();
        assert!(!write(&quota, &["https://a.test", "https://b.test"]));
        assert_eq!(kept(&quota), [100, 100, 0]);
        // It fails too where nothing can be deleted, and nothing stays chosen.
        let quota = full();
        assert!(!quota.grow(e, 100));
        assert!(quota.doomed().is_empty());
        assert_eq!(kept(&quota), [100, 100, 0]);
    }

    #[test]
    fn a_site_that_is_to_be_deleted_can_still_be_kept() {
        let quota = Quota::new(Limits {
            site: 100,
            total: 100,
        });
        quota.sync(&[
            database("https://a.test", "/none/a"),
            database("https://e.test", "/none/e"),
        ]);
        let [a, e] = ["/none/a", "/none/e"].map(Path::new);
        let names = |name: &str| vec![name.to_owned()];
        quota.record(a, 100);
        assert_eq!(quota.try_grow(e, 100), Room::Wanted);
        assert_eq!(quota.doomed(), ["a.test"]);
        quota.set_persistent(Some(names("https://a.test")));
        assert!(quota.doomed().is_empty());

        quota.set_persistent(Some(Vec::new()));
        assert_eq!(quota.try_grow(e, 100), Room::Wanted);
        assert_eq!(quota.doomed(), ["a.test"]);
        quota.set_in_tabs(names("https://a.test").into_iter());
        assert!(quota.doomed().is_empty());
    }

    #[test]
    fn a_site_that_could_not_be_deleted_counts_and_is_not_chosen_again() {
        let directory = tempfile::tempdir().unwrap();
        let a = directory.path().join("a");
        std::fs::create_dir(&a).unwrap();
        let b = directory.path().join("b");
        let e = directory.path().join("e");
        let databases = [
            database("https://a.test", a.to_str().unwrap()),
            database("https://b.test", b.to_str().unwrap()),
            database("https://e.test", e.to_str().unwrap()),
        ];
        let quota = Quota::new(Limits {
            site: 100,
            total: 200,
        });
        quota.sync(&databases);
        quota.record(&a, 100);
        quota.record(&b, 100);
        assert_eq!(quota.try_grow(&e, 50), Room::Wanted);
        assert_eq!(quota.doomed(), ["a.test"]);
        quota.not_deleted(|_, site| site == "a.test");
        assert!(quota.doomed().is_empty());
        // Gone from the list, but not from the disk.
        quota.sync(&databases[1..]);
        assert_eq!(quota.estimate("https://a.test").0, 100);
        // It counts, so another one goes, and it is not chosen again.
        assert_eq!(quota.try_grow(&e, 100), Room::Wanted);
        assert_eq!(quota.doomed(), ["b.test"]);
        // Gone from the disk too.
        std::fs::remove_dir(&a).unwrap();
        quota.sync(&databases[1..]);
        assert_eq!(quota.estimate("https://a.test").0, 0);
    }

    #[test]
    fn nothing_of_the_disk_is_touched_for_databases_in_memory() {
        let directory = tempfile::tempdir().unwrap();
        let [old, new] = ["a", "b"].map(|name| {
            let path = directory.path().join(name);
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join(DATABASE_FILE), b"").unwrap();
            path
        });
        let time = |path: &Path| {
            std::fs::metadata(path.join(DATABASE_FILE))
                .unwrap()
                .modified()
                .unwrap()
        };
        let limits = Limits {
            site: 100,
            total: 100,
        };
        let third = directory.path().join("third");
        let databases = [
            database("https://z.test", old.to_str().unwrap()),
            database("https://a.test", new.to_str().unwrap()),
            database("https://third.test", third.to_str().unwrap()),
        ];
        let quota = Quota::in_memory(limits);
        quota.sync(&databases);
        let before = time(&old);
        std::thread::sleep(Duration::from_millis(20));
        quota.opened(&old);
        assert_eq!(time(&old), before);

        // The times of the files do not order them either: by name, `a.test` goes first.
        let quota = Quota::in_memory(limits);
        quota.sync(&databases);
        let later = std::fs::File::options()
            .write(true)
            .open(new.join(DATABASE_FILE))
            .unwrap();
        later
            .set_modified(before + Duration::from_secs(60))
            .unwrap();
        quota.record(&old, 40);
        quota.record(&new, 40);
        assert_eq!(quota.try_grow(&third, 30), Room::Wanted);
        assert_eq!(quota.doomed(), ["a.test"]);
    }

    #[test]
    fn the_order_of_use_is_kept_for_the_next_start() {
        let directory = tempfile::tempdir().unwrap();
        let [old, new] = ["z", "a"].map(|name| {
            let path = directory.path().join(name);
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join(DATABASE_FILE), b"").unwrap();
            path
        });
        let databases = [
            database("https://old.test", old.to_str().unwrap()),
            database("https://new.test", new.to_str().unwrap()),
        ];
        let limits = Limits {
            site: 100,
            total: 100,
        };
        let quota = Quota::new(limits);
        quota.sync(&databases);
        quota.opened(&new);
        std::thread::sleep(Duration::from_millis(20));
        quota.opened(&old);
        std::thread::sleep(Duration::from_millis(20));
        quota.opened(&new);

        let quota = Quota::new(limits);
        quota.sync(&databases);
        quota.record(&old, 80);
        let third = directory.path().join("third");
        quota.sync(&[
            databases[0].clone(),
            databases[1].clone(),
            database("https://third.test", third.to_str().unwrap()),
        ]);
        quota.record(&new, 10);
        assert_eq!(quota.try_grow(&third, 20), Room::Wanted);
        assert_eq!(quota.doomed(), ["old.test"]);
    }
}
