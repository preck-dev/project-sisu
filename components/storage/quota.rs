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
//! deleted to make room, the least recently used first. A site that is persistent or has a
//! database open stays, as does the writer's; if deleting the others is not enough, the write
//! fails, as in Firefox.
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
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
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
}

impl Entry {
    /// The size, measured now if nobody has done it. A failure is not remembered.
    fn size(&mut self, directory: &Path) -> u64 {
        if self.size.is_none() {
            self.size = measure(directory);
        }
        self.size.unwrap_or(0)
    }

    /// When the database was last opened, also before the start: its file has that time.
    fn last_used(&self, directory: &Path) -> SystemTime {
        self.used
            .or_else(|| {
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
    /// The sites that a page has open, waits to open, or has a transaction of.
    in_use: HashSet<String>,
    /// The sites that the person allowed to keep their data.
    persistent: HashSet<String>,
    /// Whether the persistent sites could not be listed. Nothing is deleted then.
    persistent_unknown: bool,
    /// The sites that a write has made room with, and that are to be deleted. What they keep
    /// no longer counts.
    doomed: HashSet<String>,
}

pub(crate) struct Quota {
    limits: Limits,
    ledger: Mutex<Ledger>,
}

impl Quota {
    pub fn new(limits: Limits) -> Quota {
        Quota {
            limits,
            ledger: Default::default(),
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

    /// Takes `databases` as the ones that there are. What is known about one is kept.
    pub fn sync(&self, databases: &[StoredDatabase]) {
        let mut ledger = self.ledger();
        let mut known = std::mem::take(&mut ledger.entries);
        for database in databases {
            let entry = known.remove(&database.path).unwrap_or_else(|| Entry {
                site: site_of(&database.origin),
                size: None,
                used: None,
            });
            ledger.entries.insert(database.path.clone(), entry);
        }
        let Ledger {
            entries, doomed, ..
        } = &mut *ledger;
        doomed.retain(|site| entries.values().any(|entry| &entry.site == site));
    }

    /// Takes the sites of `origins` as the ones in use.
    pub fn set_in_use(&self, origins: impl Iterator<Item = String>) {
        self.ledger().in_use = origins.map(|origin| site_of(&origin)).collect();
    }

    /// Takes `origins` as the persistent ones. `None` if they cannot be listed.
    pub fn set_persistent(&self, origins: Option<Vec<String>>) {
        let mut ledger = self.ledger();
        ledger.persistent_unknown = origins.is_none();
        if let Some(origins) = origins {
            ledger.persistent = origins.iter().map(|origin| site_of(origin)).collect();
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
            persistent,
            persistent_unknown,
            doomed,
        } = ledger;
        let limit = self.total_limit();
        let mut total = entries
            .iter_mut()
            .filter(|(other, entry)| other.as_path() != path && !doomed.contains(&entry.site))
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
        for (other, entry) in entries.iter_mut() {
            let site = entry.site.as_str();
            if site == writer ||
                in_use.contains(site) ||
                persistent.contains(site) ||
                doomed.contains(site)
            {
                continue;
            }
            let (size, used) = (entry.size(other), entry.last_used(other));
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

    /// Whether the database in `path` may have `size` bytes, and takes note if it may. One that
    /// does not grow always may.
    pub fn grow(&self, path: &Path, size: u64) -> bool {
        let mut ledger = self.ledger();
        let Some(entry) = ledger.entries.get_mut(path) else {
            // Deleted while it was written to.
            return true;
        };
        if size <= entry.size(path) {
            entry.size = Some(size);
            return true;
        }
        self.admit_in(&mut ledger, path, size)
    }

    /// Whether the new database in `path`, of `size` bytes, has room. Takes note if it has.
    pub fn admit(&self, path: &Path, size: u64) -> bool {
        self.admit_in(&mut self.ledger(), path, size)
    }

    fn admit_in(&self, ledger: &mut Ledger, path: &Path, size: u64) -> bool {
        let Some(site) = ledger.entries.get(path).map(|entry| entry.site.clone()) else {
            return true;
        };
        let of_site = Self::used(ledger, &site, Some(path));
        if of_site.saturating_add(size) > self.site_limit() {
            return false;
        }
        let Some(evicted) = self.sites_to_evict(ledger, path, &site, size) else {
            return false;
        };
        ledger.doomed.extend(evicted);
        if let Some(entry) = ledger.entries.get_mut(path) {
            entry.size = Some(size);
        }
        true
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
        assert!(quota.grow(e, 100));
        assert!(quota.doomed().is_empty());
        let quota = full(100);
        assert!(quota.grow(e, 100));
        assert_eq!(quota.doomed(), ["b.test"]);
        // What is to be deleted no longer counts, and is forgotten once it is gone.
        assert!(quota.grow(e, 100));
        quota.sync(&[databases[0].clone(), databases[2].clone()]);
        assert!(quota.doomed().is_empty());

        // Open ones stay. Nothing is left to delete, so the write fails and nothing goes.
        let quota = full(100);
        quota.set_in_use(names(&["https://a.test", "https://b.test"]).into_iter());
        assert!(!quota.grow(e, 100));
        assert!(quota.doomed().is_empty());
        assert_eq!(quota.estimate("https://e.test").0, 0);
        assert!(quota.grow(e, 50));
        // One is closed: it goes, though it was used last.
        quota.set_in_use(names(&["https://b.test"]).into_iter());
        assert!(quota.grow(e, 100));
        assert_eq!(quota.doomed(), ["a.test"]);

        // Persistent ones stay too.
        let quota = full(100);
        quota.set_persistent(Some(names(&["https://b.test"])));
        assert!(quota.grow(e, 100));
        assert_eq!(quota.doomed(), ["a.test"]);
        let quota = full(100);
        quota.set_persistent(None);
        assert!(!quota.grow(e, 100));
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
        assert!(quota.grow(&third, 20));
        assert_eq!(quota.doomed(), ["old.test"]);
    }
}
