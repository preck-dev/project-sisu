/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The entries of the indexes: one row of `index_data` for each key under which a record is found.

use rusqlite::{Connection, Error, OptionalExtension, params, params_from_iter};
use storage_traits::indexeddb::{
    AsyncReadOnlyOperation, BackendError, BackendResult, IndexKeys, IndexedDBKeyRange,
    IndexedDBKeyType, IndexedDBRecord,
};

use super::{encoding, read_key};

/// Statements that take effect together. Dropped without [`Savepoint::release`], they are undone.
pub(super) struct Savepoint<'a> {
    connection: &'a Connection,
    released: bool,
}

impl<'a> Savepoint<'a> {
    pub(super) fn new(connection: &'a Connection) -> Result<Self, Error> {
        connection.execute_batch("SAVEPOINT operation")?;
        Ok(Self {
            connection,
            released: false,
        })
    }

    pub(super) fn release(mut self) -> Result<(), Error> {
        self.connection.execute_batch("RELEASE operation")?;
        self.released = true;
        Ok(())
    }
}

impl Drop for Savepoint<'_> {
    fn drop(&mut self) {
        if !self.released &&
            let Err(error) = self
                .connection
                .execute_batch("ROLLBACK TO operation; RELEASE operation")
        {
            log::error!("Could not undo an IndexedDB operation: {error}");
        }
    }
}

struct Index {
    id: i64,
    unique: bool,
}

fn find(connection: &Connection, store_id: i32, name: &str) -> Result<Option<Index>, Error> {
    connection
        .query_row(
            "SELECT id, unique_index FROM object_store_index \
             WHERE object_store_id = ? AND name = ?",
            params![store_id, name],
            |row| {
                Ok(Index {
                    id: row.get(0)?,
                    unique: row.get(1)?,
                })
            },
        )
        .optional()
}

/// Whether a record other than the one at `primary_key` is found under `value`.
fn taken(
    connection: &Connection,
    index_id: i64,
    value: &[u8],
    primary_key: &[u8],
) -> Result<bool, Error> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM index_data \
         WHERE index_id = ? AND value = ? AND object_data_key != ?)",
        params![index_id, value, primary_key],
        |row| row.get(0),
    )
}

/// A row of `index_data` to write for a record: the index, and the value it is found under.
type Entry = (i64, Vec<u8>);

/// The rows to write for a record, or `None` if a unique index has one of the values for another
/// record.
pub(super) fn entries(
    connection: &Connection,
    store_id: i32,
    primary_key: &[u8],
    index_keys: &[IndexKeys],
) -> Result<Option<Vec<Entry>>, Error> {
    let mut entries = vec![];
    for IndexKeys { index_name, keys } in index_keys {
        let Some(index) = find(connection, store_id, index_name)? else {
            continue;
        };
        for key in keys {
            let value = encoding::serialize(key);
            if index.unique && taken(connection, index.id, &value, primary_key)? {
                return Ok(None);
            }
            entries.push((index.id, value));
        }
    }
    Ok(Some(entries))
}

pub(super) fn add(
    connection: &Connection,
    store_id: i32,
    primary_key: &[u8],
    entries: &[Entry],
) -> Result<(), Error> {
    let mut statement = connection.prepare(
        "INSERT OR IGNORE INTO index_data (index_id, value, object_data_key, object_store_id) \
         VALUES (?, ?, ?, ?)",
    )?;
    for (index_id, value) in entries {
        statement.execute(params![index_id, value, primary_key, store_id])?;
    }
    Ok(())
}

pub(super) fn remove_record(
    connection: &Connection,
    store_id: i32,
    primary_key: &[u8],
) -> Result<(), Error> {
    connection.execute(
        "DELETE FROM index_data WHERE object_store_id = ? AND object_data_key = ?",
        params![store_id, primary_key],
    )?;
    Ok(())
}

/// Fills a new index. Nothing is written if a unique index would get a value twice.
pub(super) fn fill(
    connection: &Connection,
    store_id: i32,
    index_name: &str,
    records: &[(IndexedDBKeyType, Vec<IndexedDBKeyType>)],
) -> BackendResult<()> {
    // A full disk is `QuotaExceeded`, as for any other write.
    let failed = super::write_error;
    let savepoint = Savepoint::new(connection).map_err(failed)?;
    for (primary_key, keys) in records {
        let primary_key = encoding::serialize(primary_key);
        let index_keys = [IndexKeys {
            index_name: index_name.to_owned(),
            keys: keys.clone(),
        }];
        let rows = entries(connection, store_id, &primary_key, &index_keys)
            .map_err(failed)?
            .ok_or(BackendError::Constraint)?;
        add(connection, store_id, &primary_key, &rows).map_err(failed)?;
    }
    savepoint.release().map_err(failed)
}

/// The condition that puts `index_data.value` in the range, and its parameters.
fn condition(range: &IndexedDBKeyRange) -> (String, Vec<Vec<u8>>) {
    let mut sql = String::new();
    let mut values = vec![];
    if let Some(lower) = range.lower.as_ref() {
        sql.push_str(if range.lower_open {
            " AND index_data.value > ?"
        } else {
            " AND index_data.value >= ?"
        });
        values.push(encoding::serialize(lower));
    }
    if let Some(upper) = range.upper.as_ref() {
        sql.push_str(if range.upper_open {
            " AND index_data.value < ?"
        } else {
            " AND index_data.value <= ?"
        });
        values.push(encoding::serialize(upper));
    }
    (sql, values)
}

struct Row {
    key: Vec<u8>,
    primary_key: Vec<u8>,
    value: Vec<u8>,
}

/// The first `limit` entries of the range, or all, in the order of index key and then primary
/// key. The values of the records are read only when they are asked for.
fn rows(
    connection: &Connection,
    store_id: i32,
    index_id: i64,
    range: &IndexedDBKeyRange,
    limit: Option<u32>,
    with_values: bool,
) -> Result<Vec<Row>, Error> {
    let (condition, values) = condition(range);
    let value = if with_values {
        "object_data.data"
    } else {
        "x''"
    };
    // `LIMIT -1` is no limit.
    let limit = limit.map_or(-1, i64::from);
    let sql = format!(
        "SELECT index_data.value, index_data.object_data_key, {value} FROM index_data \
         JOIN object_data ON object_data.object_store_id = index_data.object_store_id \
         AND object_data.key = index_data.object_data_key \
         WHERE index_data.index_id = {index_id} AND index_data.object_store_id = {store_id}\
         {condition} ORDER BY index_data.value, index_data.object_data_key LIMIT {limit}"
    );
    connection
        .prepare(&sql)?
        .query_map(params_from_iter(values), |row| {
            Ok(Row {
                key: row.get(0)?,
                primary_key: row.get(1)?,
                value: row.get(2)?,
            })
        })?
        .collect()
}

fn count(connection: &Connection, index_id: i64, range: &IndexedDBKeyRange) -> Result<u64, Error> {
    let (condition, values) = condition(range);
    let sql = format!("SELECT COUNT(*) FROM index_data WHERE index_id = {index_id}{condition}");
    connection
        .query_row(&sql, params_from_iter(values), |row| row.get::<_, i64>(0))
        .map(|count| count as u64)
}

/// Runs a read through an index and answers it.
pub(super) fn read(
    connection: &Connection,
    store_id: i32,
    index_name: &str,
    operation: AsyncReadOnlyOperation,
) {
    let failed = |error: Error| BackendError::DbErr(format!("{error:?}"));
    let index = match find(connection, store_id, index_name) {
        Ok(Some(index)) => index,
        Ok(None) => {
            return operation.notify_error(BackendError::DbErr("No such index".to_owned()));
        },
        Err(error) => return operation.notify_error(failed(error)),
    };
    let select = |range: &IndexedDBKeyRange, limit: Option<u32>, with_values: bool| {
        rows(connection, store_id, index.id, range, limit, with_values)
    };
    // A count of 0 asks for all records, as no count does.
    let limit = |count: Option<u32>| count.filter(|count| *count != 0);
    match operation {
        AsyncReadOnlyOperation::GetKey {
            callback,
            key_range,
        } => {
            let _ = callback.send(
                select(&key_range, Some(1), false)
                    .and_then(|rows| {
                        rows.first()
                            .map(|row| read_key(&row.primary_key))
                            .transpose()
                    })
                    .map_err(failed),
            );
        },
        AsyncReadOnlyOperation::GetItem {
            callback,
            key_range,
        } => {
            let _ = callback.send(
                select(&key_range, Some(1), true)
                    .map(|rows| rows.into_iter().next().map(|row| row.value))
                    .map_err(failed),
            );
        },
        AsyncReadOnlyOperation::GetAllKeys {
            callback,
            key_range,
            count,
        } => {
            let _ = callback.send(
                select(&key_range, limit(count), false)
                    .and_then(|rows| rows.iter().map(|row| read_key(&row.primary_key)).collect())
                    .map_err(failed),
            );
        },
        AsyncReadOnlyOperation::GetAllItems {
            callback,
            key_range,
            count,
        } => {
            let _ = callback.send(
                select(&key_range, limit(count), true)
                    .map(|rows| rows.into_iter().map(|row| row.value).collect())
                    .map_err(failed),
            );
        },
        AsyncReadOnlyOperation::Count {
            callback,
            key_range,
        } => {
            let _ = callback.send(count(connection, index.id, &key_range).map_err(failed));
        },
        AsyncReadOnlyOperation::Iterate {
            callback,
            key_range,
            limit: _,
        } => {
            // An index can have many records for one key: a cursor is given the whole range.
            let _ = callback.send(
                select(&key_range, None, true)
                    .and_then(|rows| {
                        rows.into_iter()
                            .map(|row| {
                                Ok(IndexedDBRecord {
                                    key: read_key(&row.key)?,
                                    primary_key: read_key(&row.primary_key)?,
                                    value: row.value,
                                })
                            })
                            .collect::<Result<Vec<_>, Error>>()
                    })
                    .map_err(failed),
            );
        },
    }
}
