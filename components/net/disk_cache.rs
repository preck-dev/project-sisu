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
use sea_query::{
    ColumnDef, Expr, ExprTrait, Iden, OnConflict, Order, Query, SqliteQueryBuilder, Table,
};
use sea_query_rusqlite::RusqliteBinder;
use servo_config::pref;
use servo_url::ServoUrl;
use tokio::sync::{Mutex as TokioMutex, MutexGuard, RwLock as TokioRwLock};

use crate::clearings::{Clearings, Kept};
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
    /// Those of the [`HttpCache`](crate::http_cache::HttpCache) whose answers come here.
    #[ignore_malloc_size_of = "Shared with the HttpCache"]
    clearings: Arc<Clearings>,
}

/// Identifications for sea_query of the cache table.
enum DiskCacheTable {
    Table,
    Key,
    Data,
    Size,
    InsertionTimestamp,
}

// Mapping between Enum variant and its corresponding string value
impl Iden for DiskCacheTable {
    fn unquoted(&self) -> &str {
        match self {
            DiskCacheTable::Table => "disk_cache_by_site",
            DiskCacheTable::Key => "key",
            DiskCacheTable::Data => "data",
            DiskCacheTable::Size => "size",
            DiskCacheTable::InsertionTimestamp => "insertion_timestamp",
        }
    }
}

impl DiskCache {
    /// Try to create a new [`DiskCache`], returning `None` if this fails. This creates the SQLite
    /// table in the cache file if it does not exist and starts a database connection.
    pub(crate) fn new(
        cache_directory: PathBuf,
        clearings: Arc<Clearings>,
    ) -> Option<Arc<DiskCache>> {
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
        if let Err(error) = database.execute("DROP TABLE IF EXISTS disk_cache;", ()) {
            error!("Could not drop the old table of the disk cache: {error:?}");
        }
        let query = Table::create()
            .table(DiskCacheTable::Table)
            .if_not_exists()
            .col(
                ColumnDef::new(DiskCacheTable::Key)
                    .text()
                    .not_null()
                    .primary_key(),
            )
            .col(ColumnDef::new(DiskCacheTable::Data).blob().not_null())
            .col(ColumnDef::new(DiskCacheTable::Size).integer().not_null())
            .col(
                ColumnDef::new(DiskCacheTable::InsertionTimestamp)
                    .integer()
                    .not_null(),
            )
            .build(SqliteQueryBuilder);
        if let Err(e) = database.execute(query.as_str(), ()) {
            error!("Could not create table. DB Error {:?}", e);
            return None;
        }

        let (query, values) = Query::select()
            .columns([DiskCacheTable::Key, DiskCacheTable::Size])
            .from(DiskCacheTable::Table)
            .order_by(DiskCacheTable::InsertionTimestamp, Order::Asc)
            .build_rusqlite(SqliteQueryBuilder);

        let (entries, size) = {
            let Ok(mut st) = database.prepare(query.as_str()) else {
                error!("Could not get disk data");
                return None;
            };
            let entries = st
                .query_map(&*values.as_params(), |row| Ok(DiskCacheMetadata::from(row)))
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
            clearings,
        }))
    }

    /// Restores a cache entry from the disk if it exists.
    /// Deletes the entry from the disk cache
    #[servo_tracing::instrument(skip(self))]
    pub(crate) async fn get(&self, key: CacheKey) -> Option<Arc<TokioRwLock<Vec<CachedResource>>>> {
        let key = key.on_disk()?;
        let (bytes, now) = {
            // we lock the metadata before we update the sqlite database so that
            // the database and metadata are consistent when this lock is released.
            let mut inner = self.inner.lock().await;
            let (bytes, new_size) = {
                let _span = profile_traits::trace_span!("query disk cache").entered();
                let (query, query_values) = Query::select()
                    .columns([DiskCacheTable::Data])
                    .from(DiskCacheTable::Table)
                    .and_where(Expr::col(DiskCacheTable::Key).eq(key.as_str()))
                    .build_rusqlite(SqliteQueryBuilder);
                let (delete, delete_values) = Query::delete()
                    .from_table(DiskCacheTable::Table)
                    .and_where(Expr::col(DiskCacheTable::Key).eq(key.as_str()))
                    .build_rusqlite(SqliteQueryBuilder);

                let mut st = inner.db.prepare(query.as_str()).ok()?;
                let data: Vec<u8> = st
                    .query_one(&*query_values.as_params(), |row| Ok(row.get_unwrap("data")))
                    .ok()?;

                if inner
                    .db
                    .execute(delete.as_str(), &*delete_values.as_params())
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
            // Noted under the lock, which a clearing holds from before it is noted until the
            // answers are deleted: what is found here was not cleared before this moment.
            (bytes, self.clearings.now())
        };
        let _span = profile_traits::trace_span!("deserialize cache request").entered();
        let Ok(mut value) = postcard::from_bytes::<Vec<CachedResource>>(&bytes) else {
            error!("Could not deserialize cached resource");
            return None;
        };
        for resource in &mut value {
            resource.began = now;
        }
        let deserialized_vec_cached_response = Arc::new(TokioRwLock::new(value));

        Some(deserialized_vec_cached_response)
    }

    /// Stores a [`CacheEntry`]` to disk, unless its key is of this run alone, or was cleared since
    /// the answers were asked for: they may have left the memory before the clearing.
    #[servo_tracing::instrument(skip(self))]
    pub(crate) async fn store(&self, key: CacheKey, entry: CacheEntry) {
        let Some(key_on_disk) = key.on_disk() else {
            return;
        };
        let entry = entry.read().await;
        // An entry without answers does not say when it began. After any clearing of its site it
        // is not written: its key alone says what was visited.
        let began = entry
            .iter()
            .map(|resource| resource.began)
            .min()
            .unwrap_or_default();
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
            // Under the lock: a later clearing waits for it before it is noted, and deletes this.
            if self
                .clearings
                .is_cleared(began, Kept::Answers, |names| key.is_of_sites(names))
            {
                return;
            }
            let data_size = data.len();

            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_secs())
                .unwrap_or(0);
            let (query, params) = Query::insert()
                .into_table(DiskCacheTable::Table)
                .columns([
                    DiskCacheTable::Key,
                    DiskCacheTable::Data,
                    DiskCacheTable::Size,
                    DiskCacheTable::InsertionTimestamp,
                ])
                .on_conflict(
                    OnConflict::column(DiskCacheTable::Key)
                        .update_columns([
                            DiskCacheTable::Data,
                            DiskCacheTable::Data,
                            DiskCacheTable::Size,
                            DiskCacheTable::InsertionTimestamp,
                        ])
                        .to_owned(),
                )
                .values_panic([
                    key_on_disk.as_str().into(),
                    data.into(),
                    (data_size as u32).into(),
                    timestamp.into(),
                ])
                .build_rusqlite(SqliteQueryBuilder);

            if let Err(e) = inner.db.execute(query.as_str(), &*params.as_params()) {
                error!("Could not insert cache data. Error {}", e);
            }
            inner.entries.push_back(DiskCacheMetadata {
                key: key_on_disk,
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
        while self.max_size < inner.size {
            if let Some(metadata) = inner.entries.pop_front() {
                keys_to_delete.push(metadata.key);
                inner.size -= metadata.size;
            } else {
                break;
            }
        }

        let keys_ref = keys_to_delete.iter().map(String::as_str);
        let (query, values) = Query::delete()
            .from_table(DiskCacheTable::Table)
            .and_where(Expr::col(DiskCacheTable::Key).is_in(keys_ref))
            .build_rusqlite(SqliteQueryBuilder);

        if inner
            .db
            .execute(query.as_str(), &*values.as_params())
            .is_err()
        {
            error!("Could not delete old disk cache entries");
        }
    }

    /// Queries the current disk cache size from the sql database.
    #[servo_tracing::instrument(skip(self))]
    fn get_disk_cache_total_size(&self, conn: &rusqlite::Connection) -> Option<usize> {
        let (size, size_values) = Query::select()
            .expr(Expr::col(DiskCacheTable::Size).sum())
            .from(DiskCacheTable::Table)
            .build_rusqlite(SqliteQueryBuilder);
        let Ok(mut st) = conn.prepare(size.as_str()) else {
            return None;
        };

        // According to the sqlite documentation we will return NULL on an empty table.
        let query_result =
            st.query_one(&*size_values.as_params(), |row| Ok(row.get(0).unwrap_or(0)));
        if let Err(query_result) = query_result {
            error!("Could nto get new sum size {}", query_result);
            None
        } else {
            query_result.ok()
        }
    }

    /// Keeps everybody else from the disk cache, to clear it. To be taken before the clearing is
    /// noted in the [`Clearings`], which [`Self::get`] and [`Self::store`] ask under this lock.
    /// Should only be called in sync context and will panic.
    pub(crate) fn hold(&self) -> HeldDiskCache<'_> {
        HeldDiskCache {
            disk_cache: self,
            inner: self.inner.blocking_lock(),
        }
    }

    /// The keys in the database, as [`CacheKey::on_disk`] gives them.
    #[cfg(feature = "test-util")]
    pub fn keys_in_database(&self) -> Vec<String> {
        let (query, params) = Query::select()
            .columns([DiskCacheTable::Key])
            .from(DiskCacheTable::Table)
            .build_rusqlite(SqliteQueryBuilder);
        let inner = self.inner.blocking_lock();
        let mut statement = inner.db.prepare(query.as_str()).unwrap();
        statement
            .query_map(&*params.as_params(), |row| Ok(row.get_unwrap("key")))
            .unwrap()
            .flatten()
            .collect()
    }
}

/// A [`DiskCache`] that nobody else can read or write: see [`DiskCache::hold`].
pub(crate) struct HeldDiskCache<'a> {
    disk_cache: &'a DiskCache,
    inner: MutexGuard<'a, DiskCacheInner>,
}

impl HeldDiskCache<'_> {
    /// Clears the disk cache.
    #[servo_tracing::instrument(skip(self))]
    pub(crate) fn clear(&mut self) {
        let inner = &mut *self.inner;
        let (query, params) = Query::delete()
            .from_table(DiskCacheTable::Table)
            .build_rusqlite(SqliteQueryBuilder);
        if inner
            .db
            .execute(query.as_str(), &*params.as_params())
            .is_err()
        {
            error!("Could not clear disk cache");
        }
        inner.entries.clear();
        inner.size = 0;
    }

    /// Deletes what is kept for the sites that are named `names`, and what their servers answered
    /// to any other, by the rules that `HttpCache::clear_sites` has for the keys in memory.
    #[servo_tracing::instrument(skip(self))]
    pub(crate) fn clear_sites(&mut self, names: &[String]) {
        /// SQLite bounds the values that one statement can have.
        const KEYS_AT_ONCE: usize = 500;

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
        let inner = &mut *self.inner;
        let mut keys = Vec::new();
        inner.entries.retain(|metadata| {
            let goes = is_of_sites(&metadata.key);
            if goes {
                keys.push(metadata.key.clone());
            }
            !goes
        });
        for keys in keys.chunks(KEYS_AT_ONCE) {
            let (query, params) = Query::delete()
                .from_table(DiskCacheTable::Table)
                .and_where(Expr::col(DiskCacheTable::Key).is_in(keys.iter().map(String::as_str)))
                .build_rusqlite(SqliteQueryBuilder);
            if inner
                .db
                .execute(query.as_str(), &*params.as_params())
                .is_err()
            {
                error!("Could not delete the answers of a site from the disk cache");
            }
        }
        if let Some(size) = self.disk_cache.get_disk_cache_total_size(&inner.db) {
            inner.size = size;
        }
    }
}
