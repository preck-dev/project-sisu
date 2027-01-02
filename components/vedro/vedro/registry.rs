/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The client storage registry: storage sheds, shelves, buckets, bottles and the databases created
//! in them, persisted in a SQLite database.

use std::collections::HashMap;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, Transaction};
use uuid::Uuid;
use vedro_types::{BucketMode, StorageIdentifier, StorageType};

use crate::ClientStorageError;

/// A database that the registry knows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredDatabase {
    pub bottle_id: i64,
    pub name: String,
    /// The origin whose storage it is in.
    pub origin: String,
    /// Its directory.
    pub path: PathBuf,
}

pub trait RegistryEngine {
    type Error: Debug;
    fn create_database(
        &mut self,
        bottle_id: i64,
        name: String,
    ) -> Result<(PathBuf, bool), ClientStorageError<Self::Error>>;
    fn delete_database(
        &mut self,
        bottle_id: i64,
        name: String,
    ) -> Result<(), ClientStorageError<Self::Error>>;
    /// Returns the id of the storage bottle; the caller selects the shed and wraps the
    /// bottle in a storage proxy map.
    fn obtain_a_storage_bottle_map(
        &mut self,
        shed: Shed,
        origin: &str,
        storage_identifier: StorageIdentifier,
    ) -> Result<i64, ClientStorageError<Self::Error>>;
    fn persisted(&mut self, origin: &str) -> Result<bool, String>;
    fn persist(&mut self, origin: &str, permission_granted: bool) -> Result<bool, String>;
    /// Every IndexedDB database there is, for every origin.
    fn databases(&mut self) -> Result<Vec<StoredDatabase>, String>;
    /// Drop every shelf that has no database and is not persistent, with the origin that it
    /// names. Only while nobody holds the id of a bottle.
    fn drop_unused_shelves(&mut self) -> Result<(), String>;
    /// Delete the directories of deleted databases that could not be deleted then: Windows
    /// does not delete a file that is still open.
    fn remove_deleted_directories(&mut self) -> Result<(), String>;
    /// Every origin that has a persistent bucket.
    fn persistent_origins(&mut self) -> Result<Vec<String>, String>;
    /// Make the buckets of every origin that `matches` best-effort again.
    fn forget_persistence(&mut self, matches: &dyn Fn(&str) -> bool) -> Result<(), String>;
    /// Drop all that an engine without files holds. An engine with files keeps everything.
    fn forget(&mut self);
}

pub struct SqliteEngine {
    connection: Connection,
    base_dir: PathBuf,
    /// For an engine that writes no file: a connection to each database, which keeps it in
    /// memory while no one else has it open. `None` for an engine that creates directories.
    in_memory: Option<HashMap<PathBuf, Connection>>,
}

/// What the "directory" of a database of [`SqliteEngine::without_files`] begins with. It names
/// no place on disk.
const IN_MEMORY_DIRECTORY: &str = "/vedro-memory/";

/// What to open with SQLite for the database whose directory is `directory`, as
/// [`RegistryEngine::create_database`] gave it: a file in the directory, or, if the engine
/// writes no file, a database in memory that every connection of this process shares by name.
pub fn database_in(directory: &Path, file_name: &str) -> PathBuf {
    match directory.to_str() {
        Some(name) if name.starts_with(IN_MEMORY_DIRECTORY) => {
            PathBuf::from(format!("file:{name}/{file_name}?vfs=memdb"))
        },
        _ => directory.join(file_name),
    }
}

/// Whether `database`, as [`database_in`] gave it, is held in memory and is no file.
pub fn is_held_in_memory(database: &Path) -> bool {
    database
        .to_str()
        .is_some_and(|database| database.ends_with("?vfs=memdb"))
}

/// Stop SQLite from writing files of its own for a database that is held in memory: the journal
/// of a transaction, and the temporary tables of a large statement. Does nothing for a database
/// that is a file.
pub fn keep_in_memory(connection: &Connection, database: &Path) -> rusqlite::Result<()> {
    if is_held_in_memory(database) {
        connection.execute_batch("PRAGMA journal_mode = MEMORY; PRAGMA temp_store = MEMORY;")?;
    }
    Ok(())
}

/// The file name of the one database that lives in a database's directory.
pub const DATABASE_FILE: &str = "indexeddb.sqlite";

impl SqliteEngine {
    pub fn new(base_dir: PathBuf) -> rusqlite::Result<Self> {
        let db_path = base_dir.join("reg.sqlite");
        let connection = Connection::open(db_path)?;
        Self::init(&connection)?;
        Ok(SqliteEngine {
            connection,
            base_dir,
            in_memory: None,
        })
    }

    /// Creates a registry that writes no file: it and the databases created in it are held in
    /// memory, and are gone when it is dropped and every connection to them is closed.
    pub fn without_files() -> rusqlite::Result<Self> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch("PRAGMA temp_store = MEMORY;")?;
        Self::init(&connection)?;
        Ok(SqliteEngine {
            connection,
            base_dir: PathBuf::from(IN_MEMORY_DIRECTORY),
            in_memory: Some(HashMap::new()),
        })
    }

    /// Creates a registry whose SQLite database is kept in memory, for tests.
    ///
    /// Only the registry database is in memory. `create_database()` still creates directories
    /// under `base_dir/bottles`, so callers should pass a temporary directory.
    pub fn memory(base_dir: PathBuf) -> rusqlite::Result<Self> {
        let connection = Connection::open_in_memory()?;
        Self::init(&connection)?;
        Ok(SqliteEngine {
            connection,
            base_dir,
            in_memory: None,
        })
    }

    fn init(connection: &Connection) -> rusqlite::Result<()> {
        connection.execute(r#"PRAGMA foreign_keys = ON;"#, [])?;
        // The address of a site must not stay in the file after its rows are deleted.
        connection.execute_batch("PRAGMA secure_delete = ON;")?;
        connection.execute(
            r#"CREATE TABLE IF NOT EXISTS sheds (
            id INTEGER PRIMARY KEY,
            storage_type TEXT NOT NULL,
            browsing_context TEXT
        );"#,
            [],
        )?;

        // Note: indices required for ON CONFLICT to work.
        connection.execute(
            r#"CREATE UNIQUE INDEX IF NOT EXISTS idx_sheds_local
        ON sheds(storage_type) WHERE browsing_context IS NULL;"#,
            [],
        )?;
        connection.execute(
            r#"CREATE UNIQUE INDEX IF NOT EXISTS idx_sheds_session
        ON sheds(browsing_context) WHERE browsing_context IS NOT NULL;"#,
            [],
        )?;

        connection.execute(
            r#"CREATE TABLE IF NOT EXISTS shelves (
            id INTEGER PRIMARY KEY,
            shed_id INTEGER NOT NULL,
            origin TEXT NOT NULL,
            UNIQUE (shed_id, origin),
            FOREIGN KEY (shed_id) REFERENCES sheds(id) ON DELETE CASCADE
        );"#,
            [],
        )?;

        // Note: name is to support https://wicg.github.io/storage-buckets/
        connection.execute(
            r#"CREATE TABLE IF NOT EXISTS buckets (
            id INTEGER PRIMARY KEY,
            shelf_id INTEGER NOT NULL UNIQUE,
            persisted BOOLEAN DEFAULT 0,
            name TEXT,
            mode TEXT,
            expires DATETIME,
            FOREIGN KEY (shelf_id) REFERENCES shelves(id) ON DELETE CASCADE
        );"#,
            [],
        )?;

        // Note: quota not in db, hardcoded at https://storage.spec.whatwg.org/#storage-endpoint-quota
        connection.execute(
            r#"CREATE TABLE IF NOT EXISTS bottles (
                    id INTEGER PRIMARY KEY,
                    bucket_id INTEGER NOT NULL,
                    identifier TEXT NOT NULL,  -- "idb", "ls", "opfs", "cache"
                    UNIQUE (bucket_id, identifier),
                    FOREIGN KEY (bucket_id) REFERENCES buckets(id) ON DELETE CASCADE
                );"#,
            [],
        )?;

        connection.execute(
            r#"CREATE TABLE IF NOT EXISTS databases (
                    id INTEGER PRIMARY KEY,
                    bottle_id INTEGER NOT NULL,
                    name TEXT NOT NULL,
                    UNIQUE (bottle_id, name),
                    FOREIGN KEY (bottle_id) REFERENCES bottles(id) ON DELETE CASCADE
                );
                "#,
            [],
        )?;

        connection.execute(
            r#"CREATE TABLE IF NOT EXISTS directories (
                id INTEGER PRIMARY KEY,
                database_id INTEGER NOT NULL UNIQUE,
                path TEXT NOT NULL,
                FOREIGN KEY (database_id) REFERENCES databases(id) ON DELETE CASCADE
            );"#,
            [],
        )?;

        // The directories of deleted databases that are still on the disk.
        connection.execute(
            "CREATE TABLE IF NOT EXISTS deleted_directories (path TEXT PRIMARY KEY);",
            [],
        )?;

        connection.execute_batch(
            r#"
                CREATE UNIQUE INDEX IF NOT EXISTS sheds_local_identity_idx
                ON sheds(storage_type)
                WHERE storage_type = 'local' AND browsing_context IS NULL;

                CREATE UNIQUE INDEX IF NOT EXISTS sheds_session_identity_idx
                ON sheds(storage_type, browsing_context)
                WHERE storage_type = 'session' AND browsing_context IS NOT NULL;

                CREATE UNIQUE INDEX IF NOT EXISTS shelves_origin_shed_identity_idx
                ON shelves(origin, shed_id);
            "#,
        )?;
        // TODO: Delete expired and non-persistent buckets on startup
        Ok(())
    }
}

/// <https://storage.spec.whatwg.org/#storage-shed>
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Shed {
    /// The user agent’s storage shed, holding local storage.
    Local,
    /// The storage shed of a traversable navigable, holding session storage. Identified by
    /// the string form of the browsing context used as the traversable navigable.
    Session(String),
}

impl Shed {
    fn storage_type(&self) -> StorageType {
        match self {
            Shed::Local => StorageType::Local,
            Shed::Session(_) => StorageType::Session,
        }
    }
}

fn ensure_storage_shed(shed: &Shed, tx: &Transaction) -> rusqlite::Result<i64> {
    let storage_type = shed.storage_type();
    match shed {
        Shed::Session(browsing_context) => {
            tx.execute(
                "INSERT INTO sheds (storage_type, browsing_context) VALUES (?1, ?2) ON CONFLICT DO NOTHING;",
                (storage_type.as_str(), browsing_context.as_str()),
            )?;

            tx.query_row(
                "SELECT id FROM sheds WHERE storage_type = ?1 AND browsing_context = ?2;",
                (storage_type.as_str(), browsing_context.as_str()),
                |row| row.get(0),
            )
        },
        Shed::Local => {
            tx.execute(
                "INSERT INTO sheds (storage_type, browsing_context) VALUES (?1, NULL) ON CONFLICT DO NOTHING;",
                [storage_type.as_str()],
            )?;

            tx.query_row(
                "SELECT id FROM sheds WHERE storage_type = ?1 AND browsing_context IS NULL;",
                [storage_type.as_str()],
                |row| row.get(0),
            )
        },
    }
}

/// <https://storage.spec.whatwg.org/#create-a-storage-bucket>
fn create_a_storage_bucket(
    shelf_id: i64,
    storage_type: StorageType,
    tx: &Transaction,
) -> rusqlite::Result<i64> {
    // Step 1. Let bucket be null.
    // Step 2. If type is "local", then set bucket to a new local storage bucket.
    let bucket_id: i64 = if let StorageType::Local = storage_type {
        tx.query_row(
            "INSERT INTO buckets (mode, shelf_id) VALUES (?1, ?2)
             ON CONFLICT(shelf_id) DO UPDATE SET shelf_id = excluded.shelf_id
             RETURNING id;",
            [BucketMode::default().as_str(), &shelf_id.to_string()],
            |row| row.get(0),
        )?
    } else {
        // Step 3. Otherwise:
        // Step 3.1. Assert: type is "session".
        // Step 3.2. Set bucket to a new session storage bucket.
        tx.query_row(
            "INSERT INTO buckets (shelf_id) VALUES (?1)
             ON CONFLICT(shelf_id) DO UPDATE SET shelf_id = excluded.shelf_id
             RETURNING id;",
            [&shelf_id.to_string()],
            |row| row.get(0),
        )?
    };

    // Step 4. For each endpoint of registered storage endpoints whose types contain type,
    // set bucket’s bottle map[endpoint’s identifier] to
    // a new storage bottle whose quota is endpoint’s quota.

    // <https://storage.spec.whatwg.org/#registered-storage-endpoints>
    let registered_endpoints = match storage_type {
        StorageType::Local => vec![
            StorageIdentifier::Caches,
            StorageIdentifier::IndexedDB,
            StorageIdentifier::LocalStorage,
            StorageIdentifier::ServiceWorkerRegistrations,
        ],
        StorageType::Session => vec![StorageIdentifier::SessionStorage],
    };

    for identifier in registered_endpoints {
        tx.execute(
            "INSERT INTO bottles (bucket_id, identifier) VALUES (?1, ?2)
             ON CONFLICT(bucket_id, identifier) DO NOTHING;",
            (bucket_id, identifier.as_str()),
        )?;
    }

    // Step 5. Return bucket.
    Ok(bucket_id)
}

/// <https://storage.spec.whatwg.org/#create-a-storage-shelf>
fn create_a_storage_shelf(
    shed: i64,
    origin: &str,
    storage_type: StorageType,
    tx: &Transaction,
) -> rusqlite::Result<StorageShelf> {
    // To create a storage shelf, given a storage type type, run these steps:
    // Step 1. Let shelf be a new storage shelf.
    // Step 2.  Set shelf’s bucket map["default"] to the result of running create a storage bucket with type.
    let shelf_id: i64 = tx.query_row(
        "INSERT INTO shelves (shed_id, origin) VALUES (?1, ?2)
         ON CONFLICT(shed_id, origin) DO UPDATE SET origin = excluded.origin
         RETURNING id;",
        [&shed.to_string(), origin],
        |row| row.get(0),
    )?;

    // Step 3. Return shelf.
    Ok(StorageShelf {
        default_bucket_id: create_a_storage_bucket(shelf_id, storage_type, tx)?,
    })
}

/// <https://storage.spec.whatwg.org/#obtain-a-storage-shelf>
fn obtain_a_storage_shelf(
    shed: i64,
    origin: &str,
    storage_type: StorageType,
    tx: &Transaction,
) -> rusqlite::Result<StorageShelf> {
    create_a_storage_shelf(shed, origin, storage_type, tx)
}

/// <https://storage.spec.whatwg.org/#storage-shelf>
///
/// A storage shelf exists for each storage key within a storage shed. It holds a bucket map, which
/// is a map of strings to storage buckets.
struct StorageShelf {
    default_bucket_id: i64,
}

/// <https://storage.spec.whatwg.org/#obtain-a-local-storage-shelf>
///
/// To obtain a local storage shelf, given an environment settings object environment, return the
/// result of running obtain a storage shelf with the user agent’s storage shed, environment, and
/// "local".
fn obtain_a_local_storage_shelf(origin: &str, tx: &Transaction) -> Result<StorageShelf, String> {
    let shed = ensure_storage_shed(&Shed::Local, tx).map_err(|error| error.to_string())?;
    obtain_a_storage_shelf(shed, origin, StorageType::Local, tx).map_err(|error| error.to_string())
}

/// <https://storage.spec.whatwg.org/#bucket-mode>
///
/// A local storage bucket has a mode, which is "best-effort" or "persistent". It is initially
/// "best-effort".
fn bucket_mode(bucket_id: i64, tx: &Transaction) -> rusqlite::Result<BucketMode> {
    let mode: String = tx.query_row(
        "SELECT mode FROM buckets WHERE id = ?1;",
        [bucket_id],
        |row| row.get(0),
    )?;
    Ok(BucketMode::from_str(&mode).unwrap_or_default())
}

/// <https://storage.spec.whatwg.org/#dom-storagemanager-persist>
///
/// Set bucket’s mode to "persistent".
fn set_bucket_mode(bucket_id: i64, mode: BucketMode, tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE buckets SET mode = ?1, persisted = ?2 WHERE id = ?3;",
        (
            mode.as_str(),
            matches!(mode, BucketMode::Persistent),
            bucket_id,
        ),
    )?;
    Ok(())
}

impl RegistryEngine for SqliteEngine {
    type Error = rusqlite::Error;

    fn forget(&mut self) {
        if self.in_memory.is_none() {
            return;
        }
        // Failing to open a database in memory means there is none to be had; keeping what the
        // session stored is not an option.
        *self = Self::without_files().expect("Failed to empty the registry in memory");
    }

    /// Create a database for the indexedDB endpoint.
    fn create_database(
        &mut self,
        bottle_id: i64,
        name: String,
    ) -> Result<(PathBuf, bool), ClientStorageError<Self::Error>> {
        let tx = self.connection.transaction()?;

        // TODO: combine this into a single query (utilizing WITH and a join).
        let database_id: i64 = tx
            .query_row(
                "INSERT INTO databases (bottle_id, name) VALUES (?1, ?2)
             ON CONFLICT(bottle_id, name) DO UPDATE SET name = excluded.name
            RETURNING id;",
                (bottle_id, name),
                |row| row.get(0),
            )
            .map_err(ClientStorageError::Internal)?;

        let existing_path: Option<String> = tx
            .query_row(
                "SELECT path FROM directories WHERE database_id = ?1;",
                [database_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(ClientStorageError::Internal)?;

        if let Some(p) = existing_path {
            // If it exists, we don't need the transaction anymore
            return Ok((PathBuf::from(p), false));
        }

        let dir = Uuid::new_v4().to_string();
        let path = if self.in_memory.is_some() {
            PathBuf::from(format!("{IN_MEMORY_DIRECTORY}{dir}"))
        } else {
            let cluster = dir.chars().last().unwrap();
            self.base_dir
                .join("bottles")
                .join(cluster.to_string())
                .join(dir)
        };

        let path_str = path.to_str().ok_or_else(|| {
            ClientStorageError::Internal(rusqlite::Error::InvalidParameterName(String::from(
                "path",
            )))
        })?;

        tx.execute(
            "INSERT INTO directories (database_id, path) VALUES (?1, ?2);",
            (database_id, path_str),
        )
        .map_err(ClientStorageError::Internal)?;

        tx.commit().map_err(ClientStorageError::Internal)?;

        match &mut self.in_memory {
            Some(databases) => {
                let database = Connection::open(database_in(&path, DATABASE_FILE))?;
                databases.insert(path.clone(), database);
            },
            None => std::fs::create_dir_all(&path)
                .map_err(|_| ClientStorageError::DirectoryCreationFailed)?,
        }

        Ok((path, true))
    }

    /// Delete a database for the indexedDB endpoint.
    fn delete_database(
        &mut self,
        bottle_id: i64,
        name: String,
    ) -> Result<(), ClientStorageError<Self::Error>> {
        let tx = self.connection.transaction()?;

        let database_id: i64 = tx.query_row(
            "SELECT id FROM databases WHERE bottle_id = ?1 AND name = ?2;",
            (bottle_id, name.clone()),
            |row| row.get(0),
        )?;

        let path: String = tx.query_row(
            "SELECT path FROM directories WHERE database_id = ?1;",
            [database_id],
            |row| row.get(0),
        )?;

        tx.execute(
            "DELETE FROM databases WHERE bottle_id = ?1 AND name = ?2;",
            (bottle_id, name),
        )?;

        if tx.changes() == 0 {
            return Err(ClientStorageError::DatabaseDoesNotExist);
        }
        // Note: directory deleted through SQL cascade.

        // Noted until the directory is gone from the disk.
        if self.in_memory.is_none() {
            tx.execute(
                "INSERT OR IGNORE INTO deleted_directories (path) VALUES (?1);",
                [&path],
            )?;
        }

        tx.commit()?;

        // Delete the directory on disk.
        // Note: on Windows this needs to be done outside of the transaction,
        // because the transaction holds a file lock.
        match &mut self.in_memory {
            Some(databases) => {
                databases.remove(Path::new(&path));
            },
            None => {
                match std::fs::remove_dir_all(&path) {
                    // Gone already, which is what was asked for.
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(ClientStorageError::DirectoryDeletionFailed);
                    },
                    _ => {},
                }
                self.connection
                    .execute("DELETE FROM deleted_directories WHERE path = ?1;", [&path])?;
            },
        }

        Ok(())
    }

    /// <https://storage.spec.whatwg.org/#obtain-a-storage-bottle-map>
    fn obtain_a_storage_bottle_map(
        &mut self,
        shed: Shed,
        origin: &str,
        storage_identifier: StorageIdentifier,
    ) -> Result<i64, ClientStorageError<Self::Error>> {
        let tx = self.connection.transaction()?;

        // Steps 1-3 (selecting the shed) are done by the caller.
        let storage_type = shed.storage_type();
        let shed_id = ensure_storage_shed(&shed, &tx)?;

        // Step 4. Let shelf be the result of running obtain a storage shelf, with shed,
        // environment, and type.
        // Step 5. If shelf is failure, then return failure.
        let shelf = obtain_a_storage_shelf(shed_id, origin, storage_type, &tx)?;

        // Step 6. Let bucket be shelf’s bucket map["default"].
        let bucket_id = shelf.default_bucket_id;

        let bottle_id: i64 = tx.query_row(
            "SELECT id FROM bottles WHERE bucket_id = ?1 AND identifier = ?2;",
            (bucket_id, storage_identifier.as_str()),
            |row| row.get(0),
        )?;

        tx.commit()?;

        // Step 7. Let bottle be bucket’s bottle map[identifier].
        // Note: Steps 8-10 (creating and returning the storage proxy map) are done by the
        // caller, which owns the IPC handle that the proxy map needs.
        Ok(bottle_id)
    }

    fn persisted(&mut self, origin: &str) -> Result<bool, String> {
        let tx = self
            .connection
            .transaction()
            .map_err(|error| error.to_string())?;

        // <https://storage.spec.whatwg.org/#dom-storagemanager-persisted>
        // Let shelf be the result of running obtain a local storage shelf with this’s relevant
        // settings object.
        let shelf = obtain_a_local_storage_shelf(origin, &tx)?;

        // Let persisted be true if shelf’s bucket map["default"]'s mode is "persistent";
        // otherwise false.
        // It will be false when there’s an internal error.
        let persisted = bucket_mode(shelf.default_bucket_id, &tx)
            .is_ok_and(|mode| mode == BucketMode::Persistent) &&
            tx.commit().is_ok();

        Ok(persisted)
    }

    fn persist(&mut self, origin: &str, permission_granted: bool) -> Result<bool, String> {
        let tx = self
            .connection
            .transaction()
            .map_err(|error| error.to_string())?;

        // <https://storage.spec.whatwg.org/#dom-storagemanager-persist>
        // Let shelf be the result of running obtain a local storage shelf with this’s relevant
        // settings object.
        let shelf = obtain_a_local_storage_shelf(origin, &tx)?;

        // Let bucket be shelf’s bucket map["default"].
        let bucket_id = shelf.default_bucket_id;

        // Let persisted be true if bucket’s mode is "persistent"; otherwise false.
        // It will be false when there’s an internal error.
        let mut persisted =
            bucket_mode(bucket_id, &tx).is_ok_and(|mode| mode == BucketMode::Persistent);

        // If persisted is false and permission is "granted", then:
        // Set bucket’s mode to "persistent".
        // If there was no internal error, then set persisted to true.
        if !persisted && permission_granted {
            persisted = set_bucket_mode(bucket_id, BucketMode::Persistent, &tx).is_ok();
        }

        if tx.commit().is_err() {
            persisted = false;
        }

        Ok(persisted)
    }

    fn databases(&mut self) -> Result<Vec<StoredDatabase>, String> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT databases.bottle_id, databases.name, shelves.origin, directories.path
                 FROM directories
                 JOIN databases ON directories.database_id = databases.id
                 JOIN bottles ON databases.bottle_id = bottles.id
                 JOIN buckets ON bottles.bucket_id = buckets.id
                 JOIN shelves ON buckets.shelf_id = shelves.id
                 WHERE bottles.identifier = ?1;",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([StorageIdentifier::IndexedDB.as_str()], |row| {
                Ok(StoredDatabase {
                    bottle_id: row.get(0)?,
                    name: row.get(1)?,
                    origin: row.get(2)?,
                    path: PathBuf::from(row.get::<_, String>(3)?),
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<_, _>>()
            .map_err(|error| error.to_string())
    }

    fn drop_unused_shelves(&mut self) -> Result<(), String> {
        self.connection
            .execute(
                "DELETE FROM shelves WHERE id NOT IN (
                     SELECT shelf_id FROM buckets WHERE mode = ?1
                     UNION
                     SELECT buckets.shelf_id FROM buckets
                     JOIN bottles ON bottles.bucket_id = buckets.id
                     JOIN databases ON databases.bottle_id = bottles.id
                 );",
                [BucketMode::Persistent.as_str()],
            )
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn remove_deleted_directories(&mut self) -> Result<(), String> {
        let paths = self
            .connection
            .prepare("SELECT path FROM deleted_directories;")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()
            })
            .map_err(|error| error.to_string())?;
        let mut stayed = Ok(());
        for path in paths {
            match std::fs::remove_dir_all(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    stayed = Err(format!("A deleted database stays on the disk: {error}"));
                },
                _ => {
                    self.connection
                        .execute("DELETE FROM deleted_directories WHERE path = ?1;", [&path])
                        .map_err(|error| error.to_string())?;
                },
            }
        }
        stayed
    }

    fn persistent_origins(&mut self) -> Result<Vec<String>, String> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT DISTINCT shelves.origin FROM buckets
                 JOIN shelves ON buckets.shelf_id = shelves.id
                 WHERE buckets.mode = ?1;",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([BucketMode::Persistent.as_str()], |row| row.get(0))
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<_, _>>()
            .map_err(|error| error.to_string())
    }

    fn forget_persistence(&mut self, matches: &dyn Fn(&str) -> bool) -> Result<(), String> {
        let tx = self
            .connection
            .transaction()
            .map_err(|error| error.to_string())?;
        let buckets = tx
            .prepare(
                "SELECT buckets.id, shelves.origin FROM buckets
                 JOIN shelves ON buckets.shelf_id = shelves.id;",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()
            })
            .map_err(|error| error.to_string())?;
        for (bucket, origin) in buckets {
            if matches(&origin) {
                set_bucket_mode(bucket, BucketMode::default(), &tx)
                    .map_err(|error| error.to_string())?;
            }
        }
        tx.commit().map_err(|error| error.to_string())
    }
}
