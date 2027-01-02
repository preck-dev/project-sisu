// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How much IndexedDB may keep: a limit for each site and one for all sites together
//! (issue #2765).
//!
//! The limits are Firefox's for storage that a person has not made persistent: a site has a
//! tenth of the disk and at most 10 GiB, all sites together half of the disk
//! (<https://developer.mozilla.org/en-US/docs/Web/API/Storage_API/Storage_quotas_and_eviction_criteria>).
//! They come from the size of the disk and not from the free space, and on a disk of 100 GiB or
//! more every computer tells a site the same number. Private pages keep their data in memory, so
//! theirs are much smaller.
//!
//! What counts is the pages of a database that are in use, so that what a page deletes is free
//! at once. The file shrinks when the transaction has ended, and a long write-ahead log is cut. A database that was made before
//! there were limits cannot shrink, so all of its file counts.
//!
//! One ledger is shared by the client storage thread, which knows the databases and answers
//! `navigator.storage.estimate()`, and the IndexedDB threads, which write.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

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

/// The size of a stored database that nobody has measured yet. 0 if there is none to read.
fn measure(directory: &Path) -> u64 {
    let database = database_in(directory, DATABASE_FILE);
    // Without `SQLITE_OPEN_CREATE`: nothing is made by looking.
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE |
        OpenFlags::SQLITE_OPEN_URI |
        OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(database, flags)
        .and_then(|connection| live_size(&connection))
        .unwrap_or(0)
}

struct Entry {
    site: String,
    /// `None` until it is first needed.
    size: Option<u64>,
}

/// The databases of one group of storage threads, by their directory.
type Ledger = HashMap<PathBuf, Entry>;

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

    /// Takes `databases` as the ones that there are. A size that is known is kept.
    pub fn sync(&self, databases: &[StoredDatabase]) {
        let mut ledger = self.ledger();
        let mut known = std::mem::take(&mut *ledger);
        for database in databases {
            let size = known.remove(&database.path).and_then(|entry| entry.size);
            ledger.insert(
                database.path.clone(),
                Entry {
                    site: site_of(&database.origin),
                    size,
                },
            );
        }
    }

    /// The bytes that `site` and that all sites keep, without the database in `except`.
    fn used(ledger: &mut Ledger, site: &str, except: Option<&Path>) -> (u64, u64) {
        let (mut of_site, mut total) = (0_u64, 0_u64);
        for (path, entry) in ledger.iter_mut() {
            if except == Some(path.as_path()) {
                continue;
            }
            let size = *entry.size.get_or_insert_with(|| measure(path));
            total = total.saturating_add(size);
            if entry.site == site {
                of_site = of_site.saturating_add(size);
            }
        }
        (of_site, total)
    }

    /// `navigator.storage.estimate()`: what the site of `origin` keeps, and its limit.
    pub fn estimate(&self, origin: &str) -> (u64, u64) {
        let (used, _) = Self::used(&mut self.ledger(), &site_of(origin), None);
        (used, self.site_limit())
    }

    /// Whether the database in `path` may have `size` bytes, and takes note if it may. One that
    /// does not grow always may.
    pub fn grow(&self, path: &Path, size: u64) -> bool {
        let mut ledger = self.ledger();
        let Some(entry) = ledger.get_mut(path) else {
            // Deleted while it was written to.
            return true;
        };
        let old = *entry.size.get_or_insert_with(|| measure(path));
        if size <= old {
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
        let Some(site) = ledger.get(path).map(|entry| entry.site.clone()) else {
            return true;
        };
        let (of_site, total) = Self::used(ledger, &site, Some(path));
        if of_site.saturating_add(size) > self.site_limit() ||
            total.saturating_add(size) > self.limits.total
        {
            return false;
        }
        if let Some(entry) = ledger.get_mut(path) {
            entry.size = Some(size);
        }
        true
    }

    /// Takes note of what a database has after it was written to, whatever the limits.
    pub fn record(&self, path: &Path, size: u64) {
        if let Some(entry) = self.ledger().get_mut(path) {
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
    fn a_site_and_all_sites_have_a_limit() {
        let quota = Quota::new(Limits {
            site: 100,
            total: 150,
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
        // The other site has its own limit, but there is room for 50 only.
        assert!(!quota.grow(c, 51));
        assert!(quota.grow(c, 50));
        assert_eq!(quota.estimate("https://example.org"), (50, 100));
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
}
