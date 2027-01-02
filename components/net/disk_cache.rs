/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use log::error;
use malloc_size_of_derive::MallocSizeOf;
use net_traits::pub_domains::is_address_of_sites;
use rusqlite::Row;
use servo_config::pref;
use servo_url::ServoUrl;
use tokio::sync::{Mutex as TokioMutex, RwLock as TokioRwLock};

use crate::http_cache::{CacheEntry, CacheKey, CachedResource};

#[derive(MallocSizeOf)]
pub(crate) struct DiskCacheMetadata {
    /// The key as [`CacheKey::on_disk`] gives it.
    key: String,
    /// The size of the serialization or the exact size from the cache metadata.
    size: usize,
}

impl From<&Row<'_>> for DiskCacheMetadata {
    fn from(row: &Row) -> Self {
        Self {
            key: row.get_unwrap("key"),
            size: row.get_unwrap("size"),
        }
    }
}

/// The inner part of a `DiskCache`. This data structure stores the state of the cache, so if other
/// instances share the same underlying SQLite database, care must be taken to ensure consistency.
#[derive(MallocSizeOf)]
struct DiskCacheInner {
    entries: VecDeque<DiskCacheMetadata>,
    size: usize,
    #[ignore_malloc_size_of = "Find a better way"]
    db: rusqlite::Connection,
}

#[derive(MallocSizeOf)]
/// A struct representing the disk cache.
pub struct DiskCache {
    path: PathBuf,
    max_size: usize,
    // the non constant data.
    inner: TokioMutex<DiskCacheInner>,
}

impl DiskCache {
    /// Try to create a new [`DiskCache`], returning `None` if this fails. This creates the SQLite
    /// table in the cache file if it does not exist and starts a database connection.
    pub(crate) fn new(cache_directory: PathBuf) -> Option<Arc<DiskCache>> {
        let disk_cache_path = cache_directory.join("cache.sqlite3");
        let Ok(max_disk_cache_size) = pref!(network_http_disk_cache_size).try_into() else {
            return None;
        };

        let Ok(database) = rusqlite::Connection::open(&disk_cache_path) else {
            error!("Could not open disk cache database");
            return None;
        };

        let _ = database.execute("PRAGMA journal_mode = WAL;", ());
        // The table of the versions before, whose keys do not say with whom an answer is shared.
        // It has another name, because those versions stop at a key that is no address.
        if let Err(error) = database.execute("DROP TABLE IF EXISTS disk_cache", ()) {
            error!("Could not drop the old table of the disk cache: {error:?}");
        }
        if let Err(e) = database.execute(
            "CREATE TABLE IF NOT EXISTS disk_cache_by_site (
                 key TEXT NOT NULL PRIMARY KEY,
                 data BLOB NOT NULL,
                 size INTEGER NOT NULL,
                 insertion_timestamp INTEGER NOT NULL
             )",
            (),
        ) {
            error!("Could not create table. DB Error {:?}", e);
            return None;
        }

        let (entries, size) = {
            let Ok(mut st) = database.prepare(
                "SELECT key, size FROM disk_cache_by_site ORDER BY insertion_timestamp ASC",
            ) else {
                error!("Could not get disk data");
                return None;
            };
            let entries = st
                .query_map((), |row| Ok(DiskCacheMetadata::from(row)))
                .unwrap()
                .map(|entry| entry.unwrap())
                .collect::<VecDeque<_>>();

            let size = entries.iter().map(|entry| entry.size).sum();
            (entries, size)
        };
        let inner = DiskCacheInner {
            entries,
            size,
            db: database,
        };
        Some(Arc::new(DiskCache {
            inner: TokioMutex::new(inner),
            path: disk_cache_path,
            max_size: max_disk_cache_size,
        }))
    }

    /// Restores a cache entry from the disk if it exists.
    /// Deletes the entry from the disk cache
    #[servo_tracing::instrument(skip(self))]
    pub(crate) async fn get(&self, key: CacheKey) -> Option<Arc<TokioRwLock<Vec<CachedResource>>>> {
        let key = key.on_disk()?;
        let bytes = {
            // we lock the metadata before we update the sqlite database so that
            // the database and metadata are consistent when this lock is released.
            let mut inner = self.inner.lock().await;
            let (bytes, new_size) = {
                let _span = profile_traits::trace_span!("query disk cache").entered();
                let mut st = inner
                    .db
                    .prepare_cached("SELECT data FROM disk_cache_by_site WHERE key = ?")
                    .ok()?;
                let data: Vec<u8> = st
                    .query_one([key.as_str()], |row| Ok(row.get_unwrap("data")))
                    .ok()?;

                if inner
                    .db
                    .prepare_cached("DELETE FROM disk_cache_by_site WHERE key = ?")
                    .and_then(|mut st| st.execute([key.as_str()]))
                    .is_err()
                {
                    error!("Could not delete cached data from disk");
                    return None;
                }

                (data, self.get_disk_cache_total_size(&inner.db))
            };

            {
                // update the metadata
                let entry_index = inner
                    .entries
                    .iter()
                    .position(|metadata| metadata.key == key);
                if let Some(entry_index) = entry_index {
                    inner.entries.remove(entry_index);
                }
                if let Some(new_size) = new_size {
                    inner.size = new_size;
                } else {
                    error!("Could not get disk cache size");
                }
            }
            bytes
        };
        let _span = profile_traits::trace_span!("deserialize cache request").entered();
        let Ok(value) = postcard::from_bytes(&bytes) else {
            error!("Could not deserialize cached resource");
            return None;
        };
        let deserialized_vec_cached_response = Arc::new(TokioRwLock::new(value));

        Some(deserialized_vec_cached_response)
    }

    /// Stores a [`CacheEntry`]` to disk, unless its key is of this run alone.
    #[servo_tracing::instrument(skip(self))]
    pub(crate) async fn store(&self, key: CacheKey, entry: CacheEntry) {
        let Some(key) = key.on_disk() else {
            return;
        };
        let entry = entry.read().await;
        let data_to_serialize: Vec<&CachedResource> = entry
            .iter()
            .filter(|cached_resource| cached_resource.is_complete())
            .collect();
        let Ok(data) = postcard::to_stdvec(&*data_to_serialize) else {
            error!("Could not deserialize value");
            return;
        };

        {
            let mut inner = self.inner.lock().await;
            let data_size = data.len();

            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_secs())
                .unwrap_or(0);
            let result = inner
                .db
                .prepare_cached(
                    "INSERT INTO disk_cache_by_site (key, data, size, insertion_timestamp)
                     VALUES (?, ?, ?, ?)
                     ON CONFLICT (key) DO UPDATE SET
                         data = excluded.data,
                         size = excluded.size,
                         insertion_timestamp = excluded.insertion_timestamp",
                )
                .and_then(|mut st| st.execute((key.as_str(), data, data_size, timestamp)));
            if let Err(e) = result {
                error!("Could not insert cache data. Error {}", e);
            }
            inner.entries.push_back(DiskCacheMetadata {
                key,
                size: data_size,
            });
            if let Some(new_cache_size) = self.get_disk_cache_total_size(&inner.db) {
                inner.size = new_cache_size;
            }
        }
        self.delete_until_cache_size().await;
    }

    /// Deletes data from the cache until the size is <= max_size
    #[servo_tracing::instrument(skip(self))]
    async fn delete_until_cache_size(&self) {
        let mut inner = self.inner.lock().await;
        let mut keys_to_delete = vec![];
        // TODO: Remove the metadata only after the delete succeeded. If it
        // fails, these entries stay in the database, and nothing evicts them
        // before the next start.
        while self.max_size < inner.size {
            if let Some(metadata) = inner.entries.pop_front() {
                keys_to_delete.push(metadata.key);
                inner.size -= metadata.size;
            } else {
                break;
            }
        }

        if keys_to_delete.is_empty() {
            return;
        }

        let result = inner.db.transaction().and_then(|transaction| {
            let mut st =
                transaction.prepare_cached("DELETE FROM disk_cache_by_site WHERE key = ?")?;
            for key in &keys_to_delete {
                st.execute([key.as_str()])?;
            }
            drop(st);
            transaction.commit()
        });
        if result.is_err() {
            error!("Could not delete old disk cache entries");
        }
    }

    /// Queries the current disk cache size from the sql database.
    #[servo_tracing::instrument(skip(self))]
    fn get_disk_cache_total_size(&self, conn: &rusqlite::Connection) -> Option<usize> {
        let Ok(mut st) = conn.prepare_cached("SELECT SUM(size) FROM disk_cache_by_site") else {
            return None;
        };

        // According to the sqlite documentation we will return NULL on an empty table.
        let query_result = st.query_one((), |row| Ok(row.get(0).unwrap_or(0)));
        if let Err(query_result) = query_result {
            error!("Could nto get new sum size {}", query_result);
            None
        } else {
            query_result.ok()
        }
    }

    /// Clears the disk cache.
    /// Should only be called in sync context and will panic.
    #[servo_tracing::instrument(skip(self))]
    pub(crate) fn clear(&self) {
        let mut inner = self.inner.blocking_lock();
        if inner
            .db
            .execute("DELETE FROM disk_cache_by_site", ())
            .is_err()
        {
            error!("Could not clear disk cache");
        }
        inner.entries.clear();
        inner.size = 0;
    }

    /// Deletes what is kept for the sites that are named `names`, and what their servers answered
    /// to any other, by the rules that `HttpCache::clear_sites` has for the keys in memory.
    /// Should only be called in sync context and will panic.
    #[servo_tracing::instrument(skip(self))]
    pub(crate) fn clear_sites(&self, names: &[String]) {
        // A key has its two sites, the second of which can be empty, and the address
        // ([`CacheKey::on_disk`]).
        let is_of_sites = |key: &str| {
            let mut parts = key.splitn(3, ' ');
            let is_their_own = parts
                .by_ref()
                .take(2)
                .filter_map(|site| site.split_once("://"))
                .any(|(_, host)| names.iter().any(|name| name == host));
            is_their_own ||
                parts
                    .next()
                    .and_then(|url| ServoUrl::parse(url).ok())
                    .is_some_and(|url| is_address_of_sites(&url, names))
        };
        let mut guard = self.inner.blocking_lock();
        let inner = &mut *guard;
        let mut keys = Vec::new();
        inner.entries.retain(|metadata| {
            let goes = is_of_sites(&metadata.key);
            if goes {
                keys.push(metadata.key.clone());
            }
            !goes
        });
        let result = inner.db.transaction().and_then(|transaction| {
            let mut st =
                transaction.prepare_cached("DELETE FROM disk_cache_by_site WHERE key = ?")?;
            for key in &keys {
                st.execute([key.as_str()])?;
            }
            drop(st);
            transaction.commit()
        });
        if result.is_err() {
            error!("Could not delete the answers of a site from the disk cache");
        }
        if let Some(size) = self.get_disk_cache_total_size(&inner.db) {
            inner.size = size;
        }
    }

    /// The keys in the database, as [`CacheKey::on_disk`] gives them.
    #[cfg(feature = "test-util")]
    pub fn keys_in_database(&self) -> Vec<String> {
        let inner = self.inner.blocking_lock();
        let mut statement = inner
            .db
            .prepare("SELECT key FROM disk_cache_by_site")
            .unwrap();
        statement
            .query_map((), |row| Ok(row.get_unwrap("key")))
            .unwrap()
            .flatten()
            .collect()
    }
}
