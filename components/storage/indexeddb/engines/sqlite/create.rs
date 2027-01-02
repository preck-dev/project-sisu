/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use rusqlite::{Error, params};

/// The form of the tables. Raise it with every change to them, or to how a key is written.
const FORMAT: i32 = 1;

/// The JavaScript engine of this build. A stored value is in the engine's own form, which the
/// other engine cannot read.
pub(crate) const ENGINE: &str = if cfg!(feature = "boa") {
    "boa"
} else {
    "spidermonkey"
};

fn refused(why: &str) -> Error {
    log::warn!("An IndexedDB database cannot be used: {why}");
    Error::ToSqlConversionFailure(why.into())
}

/// An error unless the stored database is one that this build reads.
///
/// A database of a newer build is left as it is, so that going back to that build loses nothing.
/// One of an older form or of the other engine can never be read again: it is emptied, the open
/// request that found it fails, and the next one starts a new database.
pub(crate) fn check_format(conn: &rusqlite::Connection) -> Result<(), Error> {
    let format: i32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if format > FORMAT {
        return Err(refused("it was written by a newer version of the browser"));
    }
    if format == FORMAT {
        let engine: String = conn.query_row("SELECT engine FROM database", [], |row| row.get(0))?;
        if engine == ENGINE {
            return Ok(());
        }
    } else if format < 0 {
        return Err(refused("its format number is damaged"));
    }
    empty(conn)?;
    Err(refused(
        "it was written by an older version of the browser or with another JavaScript engine, \
         and has been removed",
    ))
}

fn empty(conn: &rusqlite::Connection) -> Result<(), Error> {
    conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
    let tables = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?
        .query_map(params![], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let removal = conn.unchecked_transaction()?;
    for table in tables {
        conn.execute_batch(&format!("DROP TABLE \"{}\"", table.replace('"', "\"\"")))?;
    }
    removal.commit()
}

// Adapted from:
// https://github.com/mozilla-firefox/firefox/blob/ee102e926521b3e460293b0aea6b54b1a03f6f74/dom/indexedDB/DBSchema.cpp#L78

pub(crate) fn create_tables(conn: &rusqlite::Connection) -> Result<(), rusqlite::Error> {
    const DATABASE: &str = r#"
create table database (
    name    varchar          not null
        primary key,
    origin  varchar          not null,
    version bigint default 0 not null,
    engine  varchar          not null
) WITHOUT ROWID;"#;
    conn.execute(DATABASE, [])?;

    const OBJECT_STORE: &str = r#"
create table object_store (
    id             integer               not null
        primary key autoincrement,
    name           varchar               not null
        unique,
    key_path       varbinary_blob,
    auto_increment integer default FALSE not null
);"#;
    conn.execute(OBJECT_STORE, [])?;

    const OBJECT_DATA: &str = r#"
create table object_data (
    object_store_id integer not null
        references object_store,
    key             blob    not null,
    data            blob    not null,
    constraint "pk-object_data"
        primary key (object_store_id, key)
) WITHOUT ROWID;"#;
    conn.execute(OBJECT_DATA, [])?;

    const OBJECT_STORE_INDEX: &str = r#"
create table object_store_index (
    id                integer        not null
    primary key autoincrement,
    object_store_id   integer        not null
    references object_store,
    name              varchar        not null,
    key_path          varbinary_blob not null,
    unique_index      boolean        not null,
    multi_entry_index boolean        not null,
    unique(object_store_id, name)
);"#;
    conn.execute(OBJECT_STORE_INDEX, [])?;

    const INDEX_DATA: &str = r#"
CREATE TABLE index_data (
    index_id INTEGER NOT NULL,
    value BLOB NOT NULL,
    object_data_key BLOB NOT NULL,
    object_store_id INTEGER NOT NULL,
    value_locale BLOB,
    PRIMARY KEY (index_id, value, object_data_key)
    FOREIGN KEY (index_id) REFERENCES object_store_index(id),
    FOREIGN KEY (object_store_id, object_data_key)
    REFERENCES object_data(object_store_id, key)
) WITHOUT ROWID;"#;
    conn.execute(INDEX_DATA, [])?;

    // For what is looked up when a record is written or removed.
    conn.execute(
        "CREATE INDEX index_data_by_record ON index_data (object_store_id, object_data_key)",
        [],
    )?;
    conn.pragma_update(None, "user_version", FORMAT)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::{ENGINE, FORMAT, check_format, create_tables};

    fn database(engine: &str) -> Connection {
        let connection = Connection::open_in_memory().expect("a database");
        create_tables(&connection).expect("the tables");
        connection
            .execute(
                "INSERT INTO database (name, origin, version, engine) VALUES ('a', 'b', 1, ?)",
                [engine],
            )
            .expect("a row");
        connection
    }

    fn tables(connection: &Connection) -> i64 {
        connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'database'",
                [],
                |row| row.get(0),
            )
            .expect("a count")
    }

    #[test]
    fn test_only_a_database_of_this_form_and_engine_is_read() {
        let same = database(ENGINE);
        assert!(check_format(&same).is_ok());
        assert_eq!(tables(&same), 1);

        // A newer one is refused and kept.
        let newer = database(ENGINE);
        newer
            .pragma_update(None, "user_version", FORMAT + 1)
            .expect("a pragma");
        assert!(check_format(&newer).is_err());
        assert_eq!(tables(&newer), 1);

        // An older one, and one of the other engine, are refused and emptied.
        let older = database(ENGINE);
        older
            .pragma_update(None, "user_version", 0)
            .expect("a pragma");
        let other = database("another");
        for connection in [older, other] {
            assert!(check_format(&connection).is_err());
            assert_eq!(tables(&connection), 0);
        }
    }
}
