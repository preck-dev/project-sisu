/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

pub mod cache_storage;
pub mod client_storage;
mod connection;
mod data_directory;
mod indexeddb;
mod quota;
pub(crate) mod shared;
mod storage_thread;
mod webstorage;

pub use cache_storage::CacheStorageThreadFactory;
pub use client_storage::ClientStorageThreadFactory;
pub use data_directory::DataDirectory;
pub(crate) use indexeddb::IndexedDBThreadFactory;
#[cfg(feature = "storage-sql-conformance")]
pub use storage_thread::check_sql_conformance;
pub use storage_thread::{new_private_storage_threads, new_storage_threads};
pub(crate) use webstorage::WebStorageThreadFactory;

/// How long a storage thread waits for an answer of client storage, which is a thread of the
/// first process too. Every such wait has an end (#2903).
pub(crate) const CLIENT_STORAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
