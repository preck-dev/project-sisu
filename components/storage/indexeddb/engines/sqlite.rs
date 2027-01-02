/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use log::{info, warn};
use malloc_size_of::{MallocSizeOf, MallocSizeOfOps};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::types::Type;
use rusqlite::{Connection, Error, OptionalExtension, params};
use sea_query::{Condition, Expr, ExprTrait, IntoCondition, SqliteQueryBuilder};
use sea_query_rusqlite::RusqliteBinder;
use servo_base::threadpool::ThreadPool;
use storage_traits::indexeddb::{
    AsyncOperation, AsyncReadOnlyOperation, AsyncReadWriteOperation, AsyncSchemaOperation,
    BackendError, CreateObjectResult, IndexKeys, IndexedDBIndex, IndexedDBKeyRange,
    IndexedDBKeyType, IndexedDBRecord, IndexedDBTxnMode, IterationLimit, KeyPath, PutItemResult,
};
use vedro::{DATABASE_FILE, database_in, is_held_in_memory, keep_in_memory};

use crate::indexeddb::engines::{KvsEngine, KvsTransaction};
use crate::indexeddb::{IndexedDBDescription, backend_error_from_sqlite_error};
use crate::shared::{DB_INIT_PRAGMAS, DB_PRAGMAS};

mod create;
mod database_model;
mod encoding;
mod index;
mod object_data_model;
mod object_store_index_model;
mod object_store_model;

fn range_to_query(range: IndexedDBKeyRange) -> Condition {
    // Special case for optimization
    if let Some(singleton) = range.as_singleton() {
        let encoded = encoding::serialize(singleton);
        return Expr::column(object_data_model::Column::Key)
            .eq(encoded)
            .into_condition();
    }
    let mut parts = vec![];
    if let Some(upper) = range.upper.as_ref() {
        let upper_bytes = encoding::serialize(upper);
        let query = if range.upper_open {
            Expr::column(object_data_model::Column::Key).lt(upper_bytes)
        } else {
            Expr::column(object_data_model::Column::Key).lte(upper_bytes)
        };
        parts.push(query);
    }
    if let Some(lower) = range.lower.as_ref() {
        let lower_bytes = encoding::serialize(lower);
        let query = if range.lower_open {
            Expr::column(object_data_model::Column::Key).gt(lower_bytes)
        } else {
            Expr::column(object_data_model::Column::Key).gte(lower_bytes)
        };
        parts.push(query);
    }
    let mut condition = Condition::all();
    for part in parts {
        condition = condition.add(part);
    }
    condition
}

/// The error for stored data that does not have the form it was written in. A damaged file must
/// give the request an error, not end the thread that serves every page.
fn unreadable(what: &str) -> Error {
    Error::FromSqlConversionFailure(
        0,
        Type::Blob,
        format!("the stored {what} cannot be read").into(),
    )
}

fn read_key(stored: &[u8]) -> Result<IndexedDBKeyType, Error> {
    encoding::deserialize(stored).ok_or_else(|| unreadable("key"))
}

fn read_key_path(stored: &[u8]) -> Result<KeyPath, Error> {
    postcard::from_bytes(stored).map_err(|_| unreadable("key path"))
}

/// The transaction of the database's file that the requests of one readwrite or upgrade
/// transaction run in, batch after batch. What is written in it is part of the database only once
/// it is committed: rolling it back, or ending the process, leaves the database as it was.
///
/// A database held in memory lets nobody read it while a transaction writes in it, so there the
/// requests run in a copy of it, and the commit puts the copy in its place.
#[derive(Clone, Default)]
pub struct Writer(Arc<Mutex<WriterState>>);

#[derive(Default)]
enum WriterState {
    /// Nothing has run yet.
    #[default]
    NotBegun,
    Open(Connection),
    /// Committed or rolled back: nothing more is written through it.
    Ended,
}

impl Writer {
    fn lock(&self) -> MutexGuard<'_, WriterState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes back all that was written. Waits for a batch of requests that is running, and one
    /// that has not started yet writes nothing.
    pub fn roll_back(&self) {
        // SQLite rolls back a connection that is closed in a transaction.
        *self.lock() = WriterState::Ended;
    }
}

impl WriterState {
    /// The connection to write through, which is opened at the first use. `None` once ended.
    fn begin(&mut self, path: &Path) -> Result<Option<&Connection>, Error> {
        if matches!(self, WriterState::NotBegun) {
            let mut connection = open_database(path)?;
            if is_held_in_memory(path) {
                let mut copy = Connection::open_in_memory()?;
                copy.execute_batch("PRAGMA encoding = 'UTF-16'; PRAGMA temp_store = MEMORY;")?;
                copy_database(&connection, &mut copy)?;
                connection = copy;
            }
            connection.execute_batch("PRAGMA synchronous = NORMAL; BEGIN IMMEDIATE;")?;
            *self = WriterState::Open(connection);
        }
        match self {
            WriterState::Open(connection) => Ok(Some(connection)),
            _ => Ok(None),
        }
    }
}

fn open_database(path: &Path) -> Result<Connection, Error> {
    let connection = Connection::open(path)?;
    keep_in_memory(&connection, path)?;
    Ok(connection)
}

/// Puts what the database of `from` holds in the place of what the one of `to` holds. A database
/// in memory takes nothing while another connection reads it, so this waits for the readers.
fn copy_database(from: &Connection, to: &mut Connection) -> Result<(), Error> {
    let backup = Backup::new(from, to)?;
    let started = Instant::now();
    loop {
        match backup.step(-1)? {
            StepResult::Done => return Ok(()),
            _ if started.elapsed() < Duration::from_secs(5) => {
                std::thread::sleep(Duration::from_millis(1));
            },
            _ => {
                return Err(Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                    None,
                ));
            },
        }
    }
}

/// The error for a commit of a transaction that SQLite or an abort has already rolled back.
fn rolled_back() -> Error {
    Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ABORT),
        Some("the transaction was rolled back".to_owned()),
    )
}

fn write_version(connection: &Connection, version: u64) -> Result<(), Error> {
    let rows_affected = connection.execute(
        "UPDATE database SET version = ?",
        params![i64::from_ne_bytes(version.to_ne_bytes())],
    )?;
    if rows_affected == 0 {
        return Err(Error::QueryReturnedNoRows);
    }
    Ok(())
}

pub struct SqliteEngine {
    db_path: PathBuf,
    connection: Connection,
    read_pool: Arc<ThreadPool>,
    write_pool: Arc<ThreadPool>,
    created_db_path: bool,
}

impl SqliteEngine {
    /// An error if the key path of an index of the store cannot be read.
    fn check_index_key_paths(connection: &Connection, object_store_id: i32) -> Result<(), Error> {
        let mut statement = connection
            .prepare("SELECT key_path FROM object_store_index WHERE object_store_id = ?")?;
        let mut rows = statement.query(params![object_store_id])?;
        while let Some(row) = rows.next()? {
            read_key_path(&row.get::<_, Vec<u8>>(0)?)?;
        }
        Ok(())
    }

    fn object_store_by_name(
        connection: &Connection,
        store_name: &str,
    ) -> Result<object_store_model::Model, Error> {
        connection.query_row(
            "SELECT * FROM object_store WHERE name = ?",
            params![store_name.to_string()],
            |row| object_store_model::Model::try_from(row),
        )
    }

    // TODO: intake dual pools
    pub fn new(
        path: PathBuf,
        created: bool,
        db_info: &IndexedDBDescription,
        pool: Arc<ThreadPool>,
    ) -> Result<Self, Error> {
        let db_path = database_in(&path, DATABASE_FILE);
        let connection = Self::init_db(&db_path, db_info)?;

        for stmt in DB_PRAGMAS {
            // TODO: Handle errors properly
            let _ = connection.execute(stmt, ());
        }
        keep_in_memory(&connection, &db_path)?;

        Ok(Self {
            connection,
            db_path,
            read_pool: pool.clone(),
            write_pool: pool,
            created_db_path: created,
        })
    }

    /// Returns whether the physical db was created as part of `new`.
    pub(crate) fn created_db_path(&self) -> bool {
        self.created_db_path
    }

    fn init_db(path: &Path, db_info: &IndexedDBDescription) -> Result<Connection, Error> {
        let connection = Connection::open(path)?;
        keep_in_memory(&connection, path)?;
        if connection.table_exists(None, "database")? {
            // Database already exists, no need to initialize
            create::check_format(&connection)?;
            return Ok(connection);
        }
        info!("Initializing indexeddb database at {:?}", path);
        for stmt in DB_INIT_PRAGMAS {
            // FIXME(arihant2math): this fails occasionally
            let _ = connection.execute(stmt, ());
        }
        // Again: the statements above choose a journal for a file.
        keep_in_memory(&connection, path)?;
        // All or nothing: half made tables would be taken for an old database.
        let creation = connection.unchecked_transaction()?;
        create::create_tables(&connection)?;
        // From https://w3c.github.io/IndexedDB/#database-version:
        // "When a database is first created, its version is 0 (zero)."
        connection.execute(
            "INSERT INTO database (name, origin, version, engine) VALUES (?, ?, ?, ?)",
            params![
                db_info.name.to_owned(),
                db_info.origin.ascii_serialization().into_owned(),
                i64::from_ne_bytes(0_u64.to_ne_bytes()),
                create::ENGINE
            ],
        )?;
        creation.commit()?;
        Ok(connection)
    }

    fn get(
        connection: &Connection,
        store: object_store_model::Model,
        key_range: IndexedDBKeyRange,
    ) -> Result<Option<object_data_model::Model>, Error> {
        let query = range_to_query(key_range);
        let (sql, values) = sea_query::Query::select()
            .from(object_data_model::Column::Table)
            .columns(vec![
                object_data_model::Column::ObjectStoreId,
                object_data_model::Column::Key,
                object_data_model::Column::Data,
            ])
            .and_where(query.and(Expr::col(object_data_model::Column::ObjectStoreId).is(store.id)))
            .limit(1)
            .build_rusqlite(SqliteQueryBuilder);
        connection
            .prepare(&sql)?
            .query_one(&*values.as_params(), |row| {
                object_data_model::Model::try_from(row)
            })
            .optional()
    }

    fn get_key(
        connection: &Connection,
        store: object_store_model::Model,
        key_range: IndexedDBKeyRange,
    ) -> Result<Option<Vec<u8>>, Error> {
        Self::get(connection, store, key_range).map(|opt| opt.map(|model| model.key))
    }

    fn get_item(
        connection: &Connection,
        store: object_store_model::Model,
        key_range: IndexedDBKeyRange,
    ) -> Result<Option<Vec<u8>>, Error> {
        Self::get(connection, store, key_range).map(|opt| opt.map(|model| model.data))
    }

    fn get_all(
        connection: &Connection,
        store: object_store_model::Model,
        key_range: IndexedDBKeyRange,
        count: Option<u32>,
    ) -> Result<Vec<object_data_model::Model>, Error> {
        let query = range_to_query(key_range);
        let mut sql_query = sea_query::Query::select();
        sql_query
            .from(object_data_model::Column::Table)
            .columns(vec![
                object_data_model::Column::ObjectStoreId,
                object_data_model::Column::Key,
                object_data_model::Column::Data,
            ])
            .and_where(query.and(Expr::col(object_data_model::Column::ObjectStoreId).is(store.id)));
        if let Some(count) = count {
            sql_query.limit(count as u64);
        }
        let (sql, values) = sql_query.build_rusqlite(SqliteQueryBuilder);
        let mut stmt = connection.prepare(&sql)?;
        let models = stmt
            .query_and_then(&*values.as_params(), |row| {
                object_data_model::Model::try_from(row)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(models)
    }

    fn get_all_keys(
        connection: &Connection,
        store: object_store_model::Model,
        key_range: IndexedDBKeyRange,
        count: Option<u32>,
    ) -> Result<Vec<Vec<u8>>, Error> {
        Self::get_all(connection, store, key_range, count)
            .map(|models| models.into_iter().map(|m| m.key).collect())
    }

    fn get_all_items(
        connection: &Connection,
        store: object_store_model::Model,
        key_range: IndexedDBKeyRange,
        count: Option<u32>,
    ) -> Result<Vec<Vec<u8>>, Error> {
        Self::get_all(connection, store, key_range, count)
            .map(|models| models.into_iter().map(|m| m.data).collect())
    }

    #[expect(clippy::type_complexity)]
    fn get_all_records(
        connection: &Connection,
        store: object_store_model::Model,
        key_range: IndexedDBKeyRange,
        limit: Option<IterationLimit>,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, Error> {
        let Some(limit) = limit else {
            return Self::get_all(connection, store, key_range, None)
                .map(|models| models.into_iter().map(|m| (m.key, m.data)).collect());
        };
        // Only the records the iteration can use: the first or the last `count` of the range.
        let mut sql_query = sea_query::Query::select();
        sql_query
            .from(object_data_model::Column::Table)
            .columns(vec![
                object_data_model::Column::ObjectStoreId,
                object_data_model::Column::Key,
                object_data_model::Column::Data,
            ])
            .and_where(
                range_to_query(key_range)
                    .and(Expr::col(object_data_model::Column::ObjectStoreId).is(store.id)),
            )
            .order_by(
                object_data_model::Column::Key,
                if limit.from_end {
                    sea_query::Order::Desc
                } else {
                    sea_query::Order::Asc
                },
            )
            .limit(limit.count as u64);
        let (sql, values) = sql_query.build_rusqlite(SqliteQueryBuilder);
        let mut stmt = connection.prepare(&sql)?;
        let mut records = stmt
            .query_and_then(&*values.as_params(), |row| {
                object_data_model::Model::try_from(row)
            })?
            .map(|model| model.map(|m| (m.key, m.data)))
            .collect::<Result<Vec<_>, _>>()?;
        if limit.from_end {
            records.reverse();
        }
        Ok(records)
    }

    fn put_item(
        connection: &Connection,
        store: object_store_model::Model,
        key: IndexedDBKeyType,
        value: Vec<u8>,
        should_overwrite: bool,
        key_generator_current_number: Option<i64>,
        index_keys: Vec<IndexKeys>,
    ) -> Result<PutItemResult, Error> {
        let no_overwrite = !should_overwrite;
        let serialized_key: Vec<u8> = encoding::serialize(&key);
        let existing_item = connection
            .prepare("SELECT * FROM object_data WHERE key = ? AND object_store_id = ?")
            .and_then(|mut stmt| {
                stmt.query_row(params![serialized_key, store.id], |row| {
                    object_data_model::Model::try_from(row)
                })
                .optional()
            })?;
        if existing_item.is_some() && no_overwrite {
            return Ok(PutItemResult::CannotOverwrite);
        }
        // Every unique index is asked before anything is written.
        let Some(entries) = index::entries(connection, store.id, &serialized_key, &index_keys)?
        else {
            return Ok(PutItemResult::CannotOverwrite);
        };
        // The record and its index entries are written together or not at all. A savepoint,
        // so that it also works inside a transaction.
        let savepoint = index::Savepoint::new(connection)?;
        if existing_item.is_some() {
            // Preserve `put()` semantics by replacing the stored value when the primary
            // key already exists.
            connection.execute(
                "UPDATE object_data SET data = ? WHERE object_store_id = ? AND key = ?",
                params![value, store.id, serialized_key],
            )?;
        } else {
            connection.execute(
                "INSERT INTO object_data (object_store_id, key, data) VALUES (?, ?, ?)",
                params![store.id, serialized_key, value],
            )?;
        }
        if let Some(next_key_generator_current_number) = key_generator_current_number {
            connection.execute(
                "UPDATE object_store SET auto_increment = ? WHERE id = ?",
                params![next_key_generator_current_number, store.id],
            )?;
        }
        index::remove_record(connection, store.id, &serialized_key)?;
        index::add(connection, store.id, &serialized_key, &entries)?;
        savepoint.release()?;
        Ok(PutItemResult::Key(key))
    }

    fn delete_item(
        connection: &Connection,
        store: object_store_model::Model,
        key_range: IndexedDBKeyRange,
    ) -> Result<(), Error> {
        let removed = Self::get_all(connection, store.clone(), key_range.clone(), None)?;
        let savepoint = index::Savepoint::new(connection)?;
        for record in removed {
            index::remove_record(connection, store.id, &record.key)?;
        }
        let query = range_to_query(key_range);
        let (sql, values) = sea_query::Query::delete()
            .from_table(object_data_model::Column::Table)
            .and_where(query.and(Expr::col(object_data_model::Column::ObjectStoreId).is(store.id)))
            .build_rusqlite(SqliteQueryBuilder);
        connection.prepare(&sql)?.execute(&*values.as_params())?;
        savepoint.release()
    }

    fn clear(connection: &Connection, store: object_store_model::Model) -> Result<(), Error> {
        let savepoint = index::Savepoint::new(connection)?;
        connection.execute(
            "DELETE FROM index_data WHERE object_store_id = ?",
            params![store.id],
        )?;
        connection.execute(
            "DELETE FROM object_data WHERE object_store_id = ?",
            params![store.id],
        )?;
        savepoint.release()
    }

    fn count(
        connection: &Connection,
        store: object_store_model::Model,
        key_range: IndexedDBKeyRange,
    ) -> Result<usize, Error> {
        let query = range_to_query(key_range);
        let (sql, values) = sea_query::Query::select()
            .expr(Expr::col(object_data_model::Column::Key).count())
            .from(object_data_model::Column::Table)
            .and_where(query.and(Expr::col(object_data_model::Column::ObjectStoreId).is(store.id)))
            .build_rusqlite(SqliteQueryBuilder);
        connection
            .prepare(&sql)?
            .query_row(&*values.as_params(), |row| row.get(0))
            .map(|count: i64| count as usize)
    }

    fn create_store(
        connection: &Connection,
        store_name: &str,
        key_path: Option<KeyPath>,
        auto_increment: bool,
    ) -> Result<CreateObjectResult, Error> {
        let mut stmt = connection.prepare("SELECT * FROM object_store WHERE name = ?")?;
        if stmt.exists(params![store_name.to_string()])? {
            // Store already exists
            return Ok(CreateObjectResult::AlreadyExists);
        }
        connection.execute(
            "INSERT INTO object_store (name, key_path, auto_increment) VALUES (?, ?, ?)",
            params![
                store_name.to_string(),
                key_path.map(|v| postcard::to_stdvec(&v).unwrap()),
                auto_increment as i32
            ],
        )?;
        Ok(CreateObjectResult::Created)
    }

    fn delete_store(connection: &Connection, store_name: &str) -> Result<(), Error> {
        // https://www.w3.org/TR/IndexedDB-3/#dom-idbdatabase-deleteobjectstore
        // Step 7. Destroy store.
        let object_store = Self::object_store_by_name(connection, store_name)?;

        connection.execute(
            "DELETE FROM index_data WHERE object_store_id = ?",
            params![object_store.id],
        )?;
        connection.execute(
            "DELETE FROM object_store_index WHERE object_store_id = ?",
            params![object_store.id],
        )?;
        connection.execute(
            "DELETE FROM object_data WHERE object_store_id = ?",
            params![object_store.id],
        )?;
        let result = connection.execute(
            "DELETE FROM object_store WHERE id = ?",
            params![object_store.id],
        )?;
        if result == 0 {
            Err(Error::QueryReturnedNoRows)
        } else if result > 1 {
            Err(Error::QueryReturnedMoreThanOneRow)
        } else {
            Ok(())
        }
    }

    fn rename_store(
        connection: &Connection,
        store_name: &str,
        new_name: &str,
    ) -> Result<(), Error> {
        let result = connection.execute(
            "UPDATE object_store SET name = ? WHERE name = ?",
            params![new_name, store_name],
        )?;
        if result == 0 {
            Err(Error::QueryReturnedNoRows)
        } else {
            Ok(())
        }
    }

    fn create_index(
        connection: &Connection,
        store_name: &str,
        index_name: String,
        key_path: KeyPath,
        unique: bool,
        multi_entry: bool,
    ) -> Result<CreateObjectResult, Error> {
        let object_store = connection.query_row(
            "SELECT * FROM object_store WHERE name = ?",
            params![store_name.to_string()],
            |row| object_store_model::Model::try_from(row),
        )?;

        let index_exists: bool = connection.query_row(
            "SELECT EXISTS(SELECT * FROM object_store_index WHERE name = ? AND object_store_id = ?)",
            params![index_name, object_store.id],
            |row| row.get(0),
        )?;
        if index_exists {
            return Ok(CreateObjectResult::AlreadyExists);
        }

        connection.execute(
            "INSERT INTO object_store_index (object_store_id, name, key_path, unique_index, multi_entry_index)\
            VALUES (?, ?, ?, ?, ?)",
            params![
                object_store.id,
                index_name,
                postcard::to_stdvec(&key_path).unwrap(),
                unique,
                multi_entry,
            ],
        )?;
        Ok(CreateObjectResult::Created)
    }

    fn rename_index(
        connection: &Connection,
        store_name: &str,
        index_name: &str,
        new_name: &str,
    ) -> Result<(), Error> {
        let object_store = connection.query_row(
            "SELECT * FROM object_store WHERE name = ?",
            params![store_name],
            |row| object_store_model::Model::try_from(row),
        )?;

        // Rename the index if it exists
        let _ = connection.execute(
            "UPDATE object_store_index SET name = ? WHERE name = ? AND object_store_id = ?",
            params![new_name, index_name, object_store.id],
        )?;
        Ok(())
    }

    fn delete_index(
        connection: &Connection,
        store_name: &str,
        index_name: String,
    ) -> Result<(), Error> {
        let object_store = connection.query_row(
            "SELECT * FROM object_store WHERE name = ?",
            params![store_name.to_string()],
            |row| object_store_model::Model::try_from(row),
        )?;

        // Delete the index if it exists, its entries first: they refer to it.
        connection.execute(
            "DELETE FROM index_data WHERE index_id IN \
             (SELECT id FROM object_store_index WHERE name = ? AND object_store_id = ?)",
            params![index_name, object_store.id],
        )?;
        let _ = connection.execute(
            "DELETE FROM object_store_index WHERE name = ? AND object_store_id = ?",
            params![index_name, object_store.id],
        )?;
        Ok(())
    }
}

impl KvsEngine for SqliteEngine {
    type Error = Error;

    #[cfg(test)]
    fn create_store(
        &self,
        store_name: &str,
        key_path: Option<KeyPath>,
        auto_increment: bool,
    ) -> Result<CreateObjectResult, Self::Error> {
        Self::create_store(&self.connection, store_name, key_path, auto_increment)
    }
    #[cfg(test)]
    fn delete_store(&self, store_name: &str) -> Result<(), Self::Error> {
        Self::delete_store(&self.connection, store_name)
    }

    fn close_store(&self, _store_name: &str) -> Result<(), Self::Error> {
        // TODO: do something
        Ok(())
    }

    fn process_transaction(
        &self,
        transaction: KvsTransaction,
        writer: Option<Writer>,
        on_complete: Box<dyn FnOnce() + Send + 'static>,
    ) {
        let spawning_pool = if transaction.mode == IndexedDBTxnMode::Readonly {
            self.read_pool.clone()
        } else {
            self.write_pool.clone()
        };
        let path = self.db_path.clone();
        spawning_pool.spawn(move || {
            let mut own_connection = None;
            let mut writing;
            let opened = match &writer {
                Some(writer) => {
                    writing = writer.lock();
                    writing.begin(&path)
                },
                None => Connection::open(&path).and_then(|connection| {
                    keep_in_memory(&connection, &path)?;
                    Ok(Some(&*own_connection.insert(connection)))
                }),
            };
            let connection = match opened {
                Ok(Some(connection)) => connection,
                failed => {
                    let error = match failed {
                        Err(error) => BackendError::DbErr(format!("{error:?}")),
                        Ok(_) => BackendError::Abort,
                    };
                    for request in transaction.requests {
                        request.operation.notify_error(error.clone());
                    }
                    on_complete();
                    return;
                },
            };
            for request in transaction.requests {
                // Some errors, a full disk among them, make SQLite roll the transaction back.
                // What came after would be written outside of it.
                if writer.is_some() && connection.is_autocommit() {
                    request.operation.notify_error(BackendError::Abort);
                    continue;
                }

                if let AsyncOperation::Schema(AsyncSchemaOperation::CreateObjectStore {
                    callback,
                    key_path,
                    auto_increment
                }) = &request.operation {
                    if let Err(error) =
                        Self::create_store(connection, &request.store_name, key_path.clone(), *auto_increment)
                    {
                        let _ = callback.send(BackendError::DbErr(format!("{error:?}")));
                    }
                    continue;
                }

                let object_store = connection
                    .prepare("SELECT * FROM object_store WHERE name = ?")
                    .and_then(|mut stmt| {
                        stmt.query_row(params![request.store_name.to_string()], |row| {
                            object_store_model::Model::try_from(row)
                        })
                        .optional()
                    });
                let object_store = match object_store {
                    Ok(Some(store)) => store,
                    Ok(None) => {
                        request.operation.notify_error(BackendError::StoreNotFound);
                        continue;
                    },
                    Err(error) => {
                        request
                            .operation
                            .notify_error(BackendError::DbErr(format!("{error:?}")));
                        continue;
                    },
                };

                if !matches!(request.operation, AsyncOperation::Schema(_)) &&
                    let Some(Err(error)) = object_store.key_path.as_deref().map(read_key_path)
                {
                    request
                        .operation
                        .notify_error(BackendError::DbErr(format!("{error:?}")));
                    continue;
                }

                match request.operation {
                    AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                        callback,
                        key,
                        value,
                        should_overwrite,
                        key_generator_current_number,
                        index_keys,
                    }) => {
                        // A script gets no key path for a store with a damaged index, and so
                        // does not refuse what the key path would.
                        if let Err(error) = Self::check_index_key_paths(connection, object_store.id)
                        {
                            let _ = callback.send(Err(BackendError::DbErr(format!("{error:?}"))));
                            continue;
                        }
                        let (key, key_generator_current_number) = match key {
                            Some(key) => (key, key_generator_current_number),
                            None => {
                                if object_store.auto_increment == 0 {
                                    if let Err(error) = callback.send(Err(BackendError::DbErr(
                                        "Missing key for PutItem request".to_string(),
                                    ))) {
                                        warn!("Failed to send PutItem missing key error: {error:?}");
                                    }
                                    continue;
                                }
                                let Some(next_key_generator_current_number) =
                                    object_store.auto_increment.checked_add(1)
                                else {
                                    if let Err(error) = callback.send(Err(BackendError::DbErr(
                                        "Key generator overflow".to_string(),
                                    ))) {
                                        warn!(
                                            "Failed to send PutItem key generator overflow error: {error:?}"
                                        );
                                    }
                                    continue;
                                };
                                (
                                    IndexedDBKeyType::Number(object_store.auto_increment as f64),
                                    Some(next_key_generator_current_number),
                                )
                            },
                        };
                        let _ = callback.send(
                            Self::put_item(
                                connection,
                                object_store,
                                key,
                                value,
                                should_overwrite,
                                key_generator_current_number,
                                index_keys,
                            )
                            .map_err(|e| BackendError::DbErr(format!("{:?}", e))),
                        );
                    },
                    AsyncOperation::ReadWrite(AsyncReadWriteOperation::FillIndex {
                        callback,
                        index_name,
                        records,
                    }) => {
                        let _ = callback.send(index::fill(
                            &connection,
                            object_store.id,
                            index_name,
                            records,
                        ));
                    },
                    AsyncOperation::ReadOnlyIndex {
                        index_name,
                        operation,
                    } => index::read(&connection, object_store.id, &index_name, operation),
                    AsyncOperation::ReadOnly(AsyncReadOnlyOperation::GetItem {
                        callback,
                        key_range,
                    }) => {
                        let _ = callback.send(
                            Self::get_item(connection, object_store, key_range)
                                .map_err(|e| BackendError::DbErr(format!("{:?}", e))),
                        );
                    },
                    AsyncOperation::ReadOnly(AsyncReadOnlyOperation::GetAllKeys {
                        callback,
                        key_range,
                        count,
                    }) => {
                        let _ = callback.send(
                            Self::get_all_keys(connection, object_store, key_range, count)
                                .and_then(|keys| keys.iter().map(|k| read_key(k)).collect())
                                .map_err(|e| BackendError::DbErr(format!("{:?}", e))),
                        );
                    },
                    AsyncOperation::ReadOnly(AsyncReadOnlyOperation::GetAllItems {
                        callback,
                        key_range,
                        count,
                    }) => {
                        let _ = callback.send(
                            Self::get_all_items(connection, object_store, key_range, count)
                                .map_err(|e| BackendError::DbErr(format!("{:?}", e))),
                        );
                    },
                    AsyncOperation::ReadWrite(AsyncReadWriteOperation::RemoveItem {
                        callback,
                        key_range,
                    }) => {
                        let _ = callback.send(
                            Self::delete_item(connection, object_store, key_range)
                                .map_err(|e| BackendError::DbErr(format!("{:?}", e))),
                        );
                    },
                    AsyncOperation::ReadOnly(AsyncReadOnlyOperation::Count {
                        callback,
                        key_range,
                    }) => {
                        let _ = callback.send(
                            Self::count(connection, object_store, key_range)
                                .map(|r| r as u64)
                                .map_err(|e| BackendError::DbErr(format!("{:?}", e))),
                        );
                    },
                    AsyncOperation::ReadOnly(AsyncReadOnlyOperation::Iterate {
                        callback,
                        key_range,
                        limit,
                    }) => {
                        let _ = callback.send(
                            Self::get_all_records(connection, object_store, key_range, limit)
                                .and_then(|records| {
                                    records
                                        .into_iter()
                                        .map(|(key, data)| {
                                            let key = read_key(&key)?;
                                            Ok(IndexedDBRecord {
                                                primary_key: key.clone(),
                                                key,
                                                value: data,
                                            })
                                        })
                                        .collect::<Result<Vec<_>, Error>>()
                                })
                                .map_err(|e| BackendError::DbErr(format!("{:?}", e))),
                        );
                    },
                    AsyncOperation::ReadWrite(AsyncReadWriteOperation::Clear(sender)) => {
                        let _ = sender.send(
                            Self::clear(connection, object_store)
                                .map_err(|e| BackendError::DbErr(format!("{:?}", e))),
                        );
                    },
                    AsyncOperation::ReadOnly(AsyncReadOnlyOperation::GetKey {
                        callback,
                        key_range,
                    }) => {
                        let _ = callback.send(
                            Self::get_key(connection, object_store, key_range)
                                .and_then(|key| key.map(|k| read_key(&k)).transpose())
                                .map_err(|e| BackendError::DbErr(format!("{:?}", e))),
                        );
                    },
                    AsyncOperation::Schema(AsyncSchemaOperation::CreateIndex {
                        callback,
                        index_name,
                        key_path,
                        unique,
                        multi_entry
                    }) => {
                        if let Err(error) = Self::create_index(
                            connection,
                            &request.store_name,
                            index_name,
                            key_path,
                            unique,
                            multi_entry
                        ) {
                            let _ = callback.send(BackendError::DbErr(format!("{error:?}")));
                        }
                    },
                    AsyncOperation::Schema(AsyncSchemaOperation::CreateObjectStore { .. }) => {
                        unreachable!("Should be handled above");
                    },
                    AsyncOperation::Schema(AsyncSchemaOperation::DeleteIndex { index_name, callback }) => {
                        if let Err(error) = Self::delete_index(connection, &request.store_name, index_name) {
                            let _ = callback.send(BackendError::DbErr(format!("{error:?}")));
                        }
                    },
                    AsyncOperation::Schema(AsyncSchemaOperation::RenameObjectStore { callback, new_name }) => {
                        if let Err(error) = Self::rename_store(connection, &request.store_name, &new_name) {
                            let _ = callback.send(BackendError::DbErr(format!("{error:?}")));
                        }
                    },
                    AsyncOperation::Schema(AsyncSchemaOperation::DeleteObjectStore { callback }) => {
                        if let Err(error) = Self::delete_store(connection, &request.store_name) {
                            let _ = callback.send(BackendError::DbErr(format!("{error:?}")));
                        }
                    },
                    AsyncOperation::Schema(AsyncSchemaOperation::RenameIndex { index_name, new_name, callback }) =>  {
                        if let Err(error) = Self::rename_index(
                            connection,
                            &request.store_name,
                            &index_name,
                            &new_name
                        ) {
                            let _ = callback.send(BackendError::DbErr(format!("{error:?}")));
                        }
                    },
                }
            }
            on_complete();
        });
    }

    fn key_generator_current_number(&self, store_name: &str) -> Result<Option<i64>, Self::Error> {
        let object_store = Self::object_store_by_name(&self.connection, store_name).optional()?;
        Ok(object_store
            .map(|object_store| object_store.auto_increment)
            .filter(|current_number| *current_number != 0))
    }

    fn key_path(&self, store_name: &str) -> Result<Option<KeyPath>, Self::Error> {
        // TODO: Wrong, same issues as has_key_generator
        let object_store = Self::object_store_by_name(&self.connection, store_name).optional()?;
        object_store
            .and_then(|object_store| object_store.key_path)
            .map(|key_path| read_key_path(&key_path))
            .transpose()
    }

    fn object_store_names(&self) -> Result<Vec<String>, Self::Error> {
        let mut stmt = self.connection.prepare("SELECT name FROM object_store")?;
        stmt.query_map([], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()
    }

    fn object_store_ids(&self) -> Result<Vec<(i64, String)>, Self::Error> {
        let mut stmt = self
            .connection
            .prepare("SELECT id, name FROM object_store")?;
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()
    }

    fn indexes(&self, store_name: &str) -> Result<Vec<IndexedDBIndex>, Self::Error> {
        let object_store = self.connection.query_row(
            "SELECT * FROM object_store WHERE name = ?",
            params![store_name.to_string()],
            |row| object_store_model::Model::try_from(row),
        )?;

        let mut stmt = self
            .connection
            .prepare("SELECT * FROM object_store_index WHERE object_store_id = ?")?;
        let indexes = stmt
            .query_map(params![object_store.id], |row| {
                let model = object_store_index_model::Model::try_from(row)?;
                Ok(IndexedDBIndex {
                    name: model.name,
                    key_path: read_key_path(&model.key_path)?,
                    unique: model.unique_index,
                    multi_entry: model.multi_entry_index,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(indexes)
    }

    fn version(&self) -> Result<u64, Self::Error> {
        let version: i64 =
            self.connection
                .query_row("SELECT version FROM database LIMIT 1", [], |row| row.get(0))?;
        Ok(u64::from_ne_bytes(version.to_ne_bytes()))
    }

    fn set_version(&self, version: u64) -> Result<(), Self::Error> {
        write_version(&self.connection, version)
    }

    fn commit(&self, writer: Writer, version: Option<u64>) -> Result<(), BackendError> {
        self.commit_writer(writer, version)
            .map_err(backend_error_from_sqlite_error)
    }
}

impl SqliteEngine {
    fn commit_writer(&self, writer: Writer, version: Option<u64>) -> Result<(), Error> {
        // Whatever comes of this, the transaction is over: a connection that is dropped
        // without having committed rolls back.
        let mut writing = std::mem::replace(&mut *writer.lock(), WriterState::Ended);
        match &writing {
            WriterState::NotBegun if version.is_none() => return Ok(()),
            WriterState::Open(connection) if connection.is_autocommit() => {
                return Err(rolled_back());
            },
            _ => {},
        }
        let Some(connection) = writing.begin(&self.db_path)? else {
            return Err(rolled_back());
        };
        if let Some(version) = version {
            write_version(connection, version)?;
        }
        connection.execute_batch("COMMIT;")?;
        if is_held_in_memory(&self.db_path) {
            copy_database(connection, &mut open_database(&self.db_path)?)?;
        }
        Ok(())
    }
}

fn get_db_status(connection: &Connection, op: i32) -> Result<i32, i32> {
    let mut p_curr = 0;
    let mut p_hiwater = 0;
    let res = unsafe {
        rusqlite::ffi::sqlite3_db_status(connection.handle(), op, &mut p_curr, &mut p_hiwater, 0)
    };
    if res != 0 { Err(res) } else { Ok(p_curr) }
}

impl MallocSizeOf for SqliteEngine {
    fn size_of(&self, ops: &mut MallocSizeOfOps) -> usize {
        // 48 KB (3.3.1 at https://sqlite.org/malloc.html)
        const DEFAULT_LOOKASIDE_SIZE: usize = 48 * 1024;
        self.created_db_path.size_of(ops) +
            DEFAULT_LOOKASIDE_SIZE +
            get_db_status(
                &self.connection,
                rusqlite::ffi::SQLITE_DBSTATUS_CACHE_USED_SHARED,
            )
            .unwrap_or_default() as usize +
            get_db_status(&self.connection, rusqlite::ffi::SQLITE_DBSTATUS_SCHEMA_USED)
                .unwrap_or_default() as usize +
            get_db_status(&self.connection, rusqlite::ffi::SQLITE_DBSTATUS_STMT_USED)
                .unwrap_or_default() as usize
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::sync::Arc;

    use profile_traits::generic_callback::GenericCallback;
    use serde::{Deserialize, Serialize};
    use servo_base::generic_channel::{self, GenericReceiver, GenericSender};
    use servo_base::id::{PIPELINE_NAMESPACE, PipelineNamespace, PipelineNamespaceId, WebViewId};
    use servo_base::threadpool::ThreadPool;
    use servo_url::ImmutableOrigin;
    use servo_url::origin::Scheme;
    use storage_traits::client_storage::{
        ClientStorageThreadHandle, StorageIdentifier, StorageProxyMap, StorageType,
    };
    use storage_traits::indexeddb::{
        AsyncOperation, AsyncReadOnlyOperation, AsyncReadWriteOperation, CreateObjectResult,
        IndexedDBKeyRange, IndexedDBKeyType, IndexedDBTxnMode, IterationLimit, KeyPath,
        PutItemResult,
    };
    use url::Host;

    use crate::indexeddb::IndexedDBDescription;
    use crate::indexeddb::engines::sqlite::encoding;
    use crate::indexeddb::engines::{KvsEngine, KvsOperation, KvsTransaction, SqliteEngine};
    use crate::{ClientStorageThreadFactory, DataDirectory};

    fn install_test_namespace() {
        PipelineNamespace::install(PipelineNamespaceId(1));
    }

    fn test_origin() -> ImmutableOrigin {
        ImmutableOrigin::Tuple(
            Scheme::Other("test_origin".to_string()),
            Host::Domain("localhost".to_string()),
            80,
        )
    }

    fn get_pool() -> Arc<ThreadPool> {
        ThreadPool::global()
    }

    fn create_db(
        db_name: String,
    ) -> (
        DataDirectory,
        PathBuf,
        bool,
        StorageProxyMap,
        ClientStorageThreadHandle,
    ) {
        if PIPELINE_NAMESPACE.get().is_none() {
            install_test_namespace();
        }
        let storage_directory = DataDirectory::temporary_with_fallback(None);
        let handle: ClientStorageThreadHandle = ClientStorageThreadFactory::new(
            &storage_directory,
            servo_base::generic_channel::channel().expect("a channel"),
        );

        let storage_proxy_map = handle
            .obtain_a_storage_bottle_map(
                StorageType::Local,
                Some(WebViewId::new(servo_base::id::TEST_PAINTER_ID)),
                StorageIdentifier::IndexedDB,
                test_origin(),
            )
            .recv()
            .unwrap()
            .unwrap();
        let (path, created) = handle
            .create_database(storage_proxy_map.bottle_id, db_name)
            .recv()
            .unwrap()
            .unwrap();
        (storage_directory, path, created, storage_proxy_map, handle)
    }

    #[test]
    fn test_cycle() {
        let (_data_directory, path, created, proxy_map, handle) = create_db("test_db".to_string());
        let thread_pool = get_pool();
        // Test create
        let db = SqliteEngine::new(
            path.clone(),
            created,
            &IndexedDBDescription {
                name: "test_db".to_string(),
                origin: test_origin(),
            },
            thread_pool.clone(),
        )
        .unwrap();
        drop(db);

        // Test open
        let db = SqliteEngine::new(
            path,
            created,
            &IndexedDBDescription {
                name: "test_db".to_string(),
                origin: test_origin(),
            },
            thread_pool.clone(),
        )
        .unwrap();
        let version = db.version().expect("Failed to get version");
        assert_eq!(version, 0);
        db.set_version(5).unwrap();
        let new_version = db.version().expect("Failed to get new version");
        assert_eq!(new_version, 5);
        drop(db);
        handle
            .delete_database(proxy_map.bottle_id, "test_db".to_string())
            .recv()
            .unwrap()
            .expect("Failed to delete database");
    }

    #[test]
    fn test_create_store() {
        let (_data_directory, path, created, _proxy_map, _handle) =
            create_db("test_db".to_string());
        let thread_pool = get_pool();
        let db = SqliteEngine::new(
            path,
            created,
            &IndexedDBDescription {
                name: "test_db".to_string(),
                origin: test_origin(),
            },
            thread_pool,
        )
        .unwrap();
        let store_name = "test_store";
        let result = db.create_store(store_name, None, true);
        assert!(result.is_ok());
        let create_result = result.unwrap();
        assert_eq!(create_result, CreateObjectResult::Created);
        // Try to create the same store again
        let result = db.create_store(store_name, None, false);
        assert!(result.is_ok());
        let create_result = result.unwrap();
        assert_eq!(create_result, CreateObjectResult::AlreadyExists);
        // Ensure store was not overwritten
        assert!(
            db.key_generator_current_number(store_name)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn test_create_store_empty_name() {
        let (_data_directory, path, created, _proxy_map, _handle) =
            create_db("test_db".to_string());
        let thread_pool = get_pool();
        let db = SqliteEngine::new(
            path,
            created,
            &IndexedDBDescription {
                name: "test_db".to_string(),
                origin: test_origin(),
            },
            thread_pool,
        )
        .unwrap();
        let store_name = "";
        let result = db.create_store(store_name, None, true);
        assert!(result.is_ok());
        let create_result = result.unwrap();
        assert_eq!(create_result, CreateObjectResult::Created);
    }

    #[test]
    fn test_injection() {
        let (_data_directory, path, created, _proxy_map, _handle) =
            create_db("test_db".to_string());
        let thread_pool = get_pool();
        let db = SqliteEngine::new(
            path,
            created,
            &IndexedDBDescription {
                name: "test_db".to_string(),
                origin: test_origin(),
            },
            thread_pool,
        )
        .unwrap();
        // Create a normal store
        let store_name1 = "test_store";
        let result = db.create_store(store_name1, None, true);
        assert!(result.is_ok());
        let create_result = result.unwrap();
        assert_eq!(create_result, CreateObjectResult::Created);
        // Injection
        let store_name2 = "' OR 1=1 -- -";
        let result = db.create_store(store_name2, None, false);
        assert!(result.is_ok());
        let create_result = result.unwrap();
        assert_eq!(create_result, CreateObjectResult::Created);
    }

    #[test]
    fn test_key_path() {
        let (_data_directory, path, created, _proxy_map, _handle) =
            create_db("test_db".to_string());
        let thread_pool = get_pool();
        let db = SqliteEngine::new(
            path,
            created,
            &IndexedDBDescription {
                name: "test_db".to_string(),
                origin: test_origin(),
            },
            thread_pool,
        )
        .unwrap();
        let store_name = "test_store";
        let result = db.create_store(store_name, Some(KeyPath::String("test".to_string())), true);
        assert!(result.is_ok());
        assert_eq!(
            db.key_path(store_name).unwrap(),
            Some(KeyPath::String("test".to_string()))
        );
    }

    #[test]
    fn test_delete_store() {
        let (_data_directory, path, created, _proxy_map, _handle) =
            create_db("test_db".to_string());
        let thread_pool = get_pool();
        let db = SqliteEngine::new(
            path,
            created,
            &IndexedDBDescription {
                name: "test_db".to_string(),
                origin: test_origin(),
            },
            thread_pool,
        )
        .unwrap();
        db.create_store("test_store", None, false)
            .expect("Failed to create store");
        // Delete the store
        db.delete_store("test_store")
            .expect("Failed to delete store");
        // Try to delete the same store again
        let result = db.delete_store("test_store");
        assert!(result.is_err());
        // Try to delete a non-existing store
        let result = db.delete_store("test_store");
        // Should work as per spec
        assert!(result.is_err());
    }

    #[test]
    fn test_delete_store_removes_store_records() {
        let (_data_directory, path, created, _proxy_map, _handle) =
            create_db("test_db".to_string());
        let thread_pool = get_pool();
        let db = SqliteEngine::new(
            path,
            created,
            &IndexedDBDescription {
                name: "test_db".to_string(),
                origin: test_origin(),
            },
            thread_pool,
        )
        .unwrap();

        db.create_store("test_store", None, false)
            .expect("Failed to create store");
        let object_store = SqliteEngine::object_store_by_name(&db.connection, "test_store")
            .expect("Failed to fetch store metadata");
        SqliteEngine::put_item(
            &db.connection,
            object_store.clone(),
            IndexedDBKeyType::Number(1.0),
            vec![1, 2, 3],
            true,
            None,
            Vec::new(),
        )
        .expect("Failed to insert item");

        let row_count_before: i64 = db
            .connection
            .query_row(
                "SELECT COUNT(*) FROM object_data WHERE object_store_id = ?",
                rusqlite::params![object_store.id],
                |row| row.get(0),
            )
            .expect("Failed to count rows before delete");
        assert_eq!(row_count_before, 1);

        db.delete_store("test_store")
            .expect("Failed to delete store");

        let row_count_after: i64 = db
            .connection
            .query_row(
                "SELECT COUNT(*) FROM object_data WHERE object_store_id = ?",
                rusqlite::params![object_store.id],
                |row| row.get(0),
            )
            .expect("Failed to count rows after delete");
        assert_eq!(row_count_after, 0);
    }

    #[test]
    fn test_async_operations() {
        fn get_channel<T>() -> (GenericSender<T>, GenericReceiver<T>)
        where
            T: for<'de> Deserialize<'de> + Serialize,
        {
            generic_channel::channel().unwrap()
        }

        fn get_callback<T>(chan: GenericSender<T>) -> GenericCallback<T>
        where
            T: for<'de> Deserialize<'de> + Serialize + Send + Sync,
        {
            GenericCallback::new(move |r| {
                assert!(chan.send(r.unwrap()).is_ok());
            })
            .expect("Could not construct callback")
        }

        let (_data_directory, path, created, _proxy_map, _handle) =
            create_db("test_db".to_string());
        let thread_pool = get_pool();
        let db = SqliteEngine::new(
            path,
            created,
            &IndexedDBDescription {
                name: "test_db".to_string(),
                origin: test_origin(),
            },
            thread_pool,
        )
        .unwrap();
        let store_name = "test_store";
        db.create_store(store_name, None, false)
            .expect("Failed to create store");
        let put = get_channel();
        let put2 = get_channel();
        let put3 = get_channel();
        let put_dup = get_channel();
        let put_overwrite = get_channel();
        let get_item_some = get_channel();
        let get_item_none = get_channel();
        let get_all_items = get_channel();
        let count = get_channel();
        let remove = get_channel();
        let clear = get_channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        db.process_transaction(
            KvsTransaction {
                mode: IndexedDBTxnMode::Readwrite,
                requests: VecDeque::from(vec![
                    KvsOperation {
                        store_name: store_name.to_owned(),
                        operation: AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                            callback: get_callback(put.0),
                            key: Some(IndexedDBKeyType::Number(1.0)),
                            value: vec![1, 2, 3],
                            should_overwrite: false,
                            key_generator_current_number: None,
                            index_keys: vec![],
                        }),
                    },
                    KvsOperation {
                        store_name: store_name.to_owned(),
                        operation: AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                            callback: get_callback(put2.0),
                            key: Some(IndexedDBKeyType::String("2.0".to_string())),
                            value: vec![4, 5, 6],
                            should_overwrite: false,
                            key_generator_current_number: None,
                            index_keys: vec![],
                        }),
                    },
                    KvsOperation {
                        store_name: store_name.to_owned(),
                        operation: AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                            callback: get_callback(put3.0),
                            key: Some(IndexedDBKeyType::Array(vec![
                                IndexedDBKeyType::String("3".to_string()),
                                IndexedDBKeyType::Number(0.0),
                            ])),
                            value: vec![7, 8, 9],
                            should_overwrite: false,
                            key_generator_current_number: None,
                            index_keys: vec![],
                        }),
                    },
                    // Try to put a duplicate key without overwrite
                    KvsOperation {
                        store_name: store_name.to_owned(),
                        operation: AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                            callback: get_callback(put_dup.0),
                            key: Some(IndexedDBKeyType::Number(1.0)),
                            value: vec![10, 11, 12],
                            should_overwrite: false,
                            key_generator_current_number: None,
                            index_keys: vec![],
                        }),
                    },
                    KvsOperation {
                        store_name: store_name.to_owned(),
                        operation: AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                            callback: get_callback(put_overwrite.0),
                            key: Some(IndexedDBKeyType::Number(1.0)),
                            value: vec![13, 14, 15],
                            should_overwrite: true,
                            key_generator_current_number: None,
                            index_keys: vec![],
                        }),
                    },
                    KvsOperation {
                        store_name: store_name.to_owned(),
                        operation: AsyncOperation::ReadOnly(AsyncReadOnlyOperation::GetItem {
                            callback: get_callback(get_item_some.0),
                            key_range: IndexedDBKeyRange::only(IndexedDBKeyType::Number(1.0)),
                        }),
                    },
                    KvsOperation {
                        store_name: store_name.to_owned(),
                        operation: AsyncOperation::ReadOnly(AsyncReadOnlyOperation::GetItem {
                            callback: get_callback(get_item_none.0),
                            key_range: IndexedDBKeyRange::only(IndexedDBKeyType::Number(5.0)),
                        }),
                    },
                    KvsOperation {
                        store_name: store_name.to_owned(),
                        operation: AsyncOperation::ReadOnly(AsyncReadOnlyOperation::GetAllItems {
                            callback: get_callback(get_all_items.0),
                            key_range: IndexedDBKeyRange::lower_bound(
                                IndexedDBKeyType::Number(0.0),
                                false,
                            ),
                            count: None,
                        }),
                    },
                    KvsOperation {
                        store_name: store_name.to_owned(),
                        operation: AsyncOperation::ReadOnly(AsyncReadOnlyOperation::Count {
                            callback: get_callback(count.0),
                            key_range: IndexedDBKeyRange::only(IndexedDBKeyType::Number(1.0)),
                        }),
                    },
                    KvsOperation {
                        store_name: store_name.to_owned(),
                        operation: AsyncOperation::ReadWrite(AsyncReadWriteOperation::RemoveItem {
                            callback: get_callback(remove.0),
                            key_range: IndexedDBKeyRange::only(IndexedDBKeyType::Number(1.0)),
                        }),
                    },
                    KvsOperation {
                        store_name: store_name.to_owned(),
                        operation: AsyncOperation::ReadWrite(AsyncReadWriteOperation::Clear(
                            get_callback(clear.0),
                        )),
                    },
                ]),
            },
            None,
            Box::new(move || {
                let _ = done_tx.send(());
            }),
        );
        let _ = done_rx.recv().unwrap();
        put.1.recv().unwrap().unwrap();
        put2.1.recv().unwrap().unwrap();
        put3.1.recv().unwrap().unwrap();
        let err = put_dup.1.recv().unwrap().unwrap();
        assert_eq!(err, PutItemResult::CannotOverwrite);
        let overwritten = put_overwrite.1.recv().unwrap().unwrap();
        assert_eq!(
            overwritten,
            PutItemResult::Key(IndexedDBKeyType::Number(1.0))
        );
        let get_result = get_item_some.1.recv().unwrap();
        let value = get_result.unwrap();
        assert_eq!(value, Some(vec![13, 14, 15]));
        let get_result = get_item_none.1.recv().unwrap();
        let value = get_result.unwrap();
        assert_eq!(value, None);
        let all_items = get_all_items.1.recv().unwrap().unwrap();
        assert_eq!(all_items.len(), 3);
        // Check that all three items are present
        assert!(all_items.contains(&vec![13, 14, 15]));
        assert!(all_items.contains(&vec![4, 5, 6]));
        assert!(all_items.contains(&vec![7, 8, 9]));
        let amount = count.1.recv().unwrap().unwrap();
        assert_eq!(amount, 1);
        remove.1.recv().unwrap().unwrap();
        clear.1.recv().unwrap().unwrap();
    }

    #[test]
    fn test_delete_item_range_respects_open_bounds() {
        fn remaining_keys_after_delete(
            lower: i32,
            upper: i32,
            lower_open: bool,
            upper_open: bool,
        ) -> Vec<i32> {
            let (_data_directory, path, created, _proxy_map, _handle) =
                create_db("test_db".to_string());
            let thread_pool = get_pool();
            let db = SqliteEngine::new(
                path,
                created,
                &IndexedDBDescription {
                    name: "test_db".to_string(),
                    origin: test_origin(),
                },
                thread_pool,
            )
            .unwrap();
            let store_name = "test_store";
            db.create_store(store_name, None, false)
                .expect("Failed to create store");
            let store = SqliteEngine::object_store_by_name(&db.connection, store_name)
                .expect("Failed to get object store");

            for key in 1..=10 {
                SqliteEngine::put_item(
                    &db.connection,
                    store.clone(),
                    IndexedDBKeyType::Number(key as f64),
                    vec![key as u8],
                    false,
                    None,
                    Vec::new(),
                )
                .expect("Failed to seed object store");
            }

            SqliteEngine::delete_item(
                &db.connection,
                store.clone(),
                IndexedDBKeyRange::new(
                    Some(IndexedDBKeyType::Number(lower as f64)),
                    Some(IndexedDBKeyType::Number(upper as f64)),
                    lower_open,
                    upper_open,
                ),
            )
            .expect("Failed to delete key range");

            SqliteEngine::get_all_keys(&db.connection, store, IndexedDBKeyRange::default(), None)
                .expect("Failed to read remaining keys")
                .into_iter()
                .map(|raw_key| match encoding::deserialize(&raw_key).unwrap() {
                    IndexedDBKeyType::Number(number) => number as i32,
                    other => panic!("Expected numeric key, got {other:?}"),
                })
                .collect()
        }

        assert_eq!(
            remaining_keys_after_delete(3, 8, false, false),
            vec![1, 2, 9, 10]
        );
        assert_eq!(
            remaining_keys_after_delete(3, 8, true, false),
            vec![1, 2, 3, 9, 10]
        );
        assert_eq!(
            remaining_keys_after_delete(3, 8, false, true),
            vec![1, 2, 8, 9, 10]
        );
        assert_eq!(
            remaining_keys_after_delete(3, 8, true, true),
            vec![1, 2, 3, 8, 9, 10]
        );
    }

    #[test]
    fn test_iterate_limit_takes_the_records_the_cursor_needs() {
        fn keys(
            db: &SqliteEngine,
            range: IndexedDBKeyRange,
            limit: Option<IterationLimit>,
        ) -> Vec<i32> {
            let store = SqliteEngine::object_store_by_name(&db.connection, "test_store")
                .expect("Failed to get object store");
            SqliteEngine::get_all_records(&db.connection, store, range, limit)
                .expect("Failed to read records")
                .into_iter()
                .map(
                    |(raw_key, value)| match encoding::deserialize(&raw_key).unwrap() {
                        IndexedDBKeyType::Number(number) => {
                            assert_eq!(value, vec![number as u8], "the value of key {number}");
                            number as i32
                        },
                        other => panic!("Expected numeric key, got {other:?}"),
                    },
                )
                .collect()
        }
        let first = |count| {
            Some(IterationLimit {
                count,
                from_end: false,
            })
        };
        let last = |count| {
            Some(IterationLimit {
                count,
                from_end: true,
            })
        };
        let above = |key: i32, open| {
            IndexedDBKeyRange::default()
                .with_lower_bound_at_least(&IndexedDBKeyType::Number(key as f64), open)
        };
        let below = |key: i32, open| {
            IndexedDBKeyRange::default()
                .with_upper_bound_at_most(&IndexedDBKeyType::Number(key as f64), open)
        };

        let (_data_directory, path, created, _proxy_map, _handle) =
            create_db("test_db".to_string());
        let db = SqliteEngine::new(
            path,
            created,
            &IndexedDBDescription {
                name: "test_db".to_string(),
                origin: test_origin(),
            },
            get_pool(),
        )
        .unwrap();
        db.create_store("test_store", None, false)
            .expect("Failed to create store");
        let store = SqliteEngine::object_store_by_name(&db.connection, "test_store")
            .expect("Failed to get object store");
        // Put them in an order that is not the order of the keys.
        for key in [5, 1, 9, 3, 7, 10, 2, 8, 4, 6] {
            SqliteEngine::put_item(
                &db.connection,
                store.clone(),
                IndexedDBKeyType::Number(key as f64),
                vec![key as u8],
                false,
                None,
                Vec::new(),
            )
            .expect("Failed to seed object store");
        }

        let all = IndexedDBKeyRange::default;
        // No limit: every record, as before.
        assert_eq!(keys(&db, all(), None).len(), 10);
        // The first records, in order, and no more than asked.
        assert_eq!(keys(&db, all(), first(1)), vec![1]);
        assert_eq!(keys(&db, all(), first(3)), vec![1, 2, 3]);
        assert_eq!(keys(&db, all(), first(20)).len(), 10);
        // The last records, still in ascending order.
        assert_eq!(keys(&db, all(), last(1)), vec![10]);
        assert_eq!(keys(&db, all(), last(3)), vec![8, 9, 10]);
        // The part of the range above a position (open) or from a key (closed).
        assert_eq!(keys(&db, above(4, true), first(2)), vec![5, 6]);
        assert_eq!(keys(&db, above(4, false), first(2)), vec![4, 5]);
        assert_eq!(keys(&db, above(10, true), first(2)), Vec::<i32>::new());
        // The part below a position (open) or up to a key (closed).
        assert_eq!(keys(&db, below(4, true), last(2)), vec![2, 3]);
        assert_eq!(keys(&db, below(4, false), last(2)), vec![3, 4]);
        assert_eq!(keys(&db, below(1, true), last(2)), Vec::<i32>::new());
        // Both bounds of a range are kept while one of them is narrowed.
        let range = IndexedDBKeyRange::new(
            Some(IndexedDBKeyType::Number(2.0)),
            Some(IndexedDBKeyType::Number(8.0)),
            false,
            true,
        );
        assert_eq!(keys(&db, range.clone(), first(10)), vec![2, 3, 4, 5, 6, 7]);
        assert_eq!(
            keys(
                &db,
                range
                    .clone()
                    .with_lower_bound_at_least(&IndexedDBKeyType::Number(5.0), true),
                first(10)
            ),
            vec![6, 7]
        );
        // A bound that is looser than the range's own changes nothing.
        assert_eq!(
            keys(
                &db,
                range
                    .clone()
                    .with_lower_bound_at_least(&IndexedDBKeyType::Number(1.0), true),
                first(10)
            ),
            vec![2, 3, 4, 5, 6, 7]
        );
        assert_eq!(
            keys(
                &db,
                range.with_upper_bound_at_most(&IndexedDBKeyType::Number(9.0), false),
                last(10)
            ),
            vec![2, 3, 4, 5, 6, 7]
        );
    }
}
