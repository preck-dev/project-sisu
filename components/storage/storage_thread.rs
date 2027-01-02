/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#[cfg(feature = "storage-sql-conformance")]
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(feature = "storage-sql-conformance")]
use std::thread::{self, JoinHandle};

use embedder_traits::route_for_processes;
#[cfg(feature = "storage-sql-conformance")]
use log::{info, warn};
use profile_traits::mem::ProfilerChan as MemProfilerChan;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericSender, RoutedReceiver};
use servo_config::opts;
use storage_traits::StorageThreads;
use storage_traits::cache_storage::CacheStorageThreadHandle;
use storage_traits::client_storage::ClientStorageThreadHandle;
use storage_traits::indexeddb::IndexedDBThreadMsg;
use storage_traits::webstorage_thread::WebStorageThreadMsg;
#[cfg(feature = "storage-sql-conformance")]
use vedro_sql::{Provider, conformance};

use crate::cache_storage::start_cache_storage_thread;
use crate::client_storage::{start_client_storage_thread, start_client_storage_thread_in_memory};
use crate::quota::{Limits, Quota, disk_size};
use crate::{DataDirectory, IndexedDBThreadFactory, WebStorageThreadFactory};

enum StorageThreadType<'a> {
    /// Ordinary pages, whose storage is kept in this directory.
    Public(&'a DataDirectory),
    /// Private pages, whose storage is held in memory and writes no file.
    Private,
}

impl StorageThreadType<'_> {
    fn label(&self) -> &'static str {
        match self {
            StorageThreadType::Private => "private",
            StorageThreadType::Public(_) => "public",
        }
    }
}

/// `None` if a channel to one of the threads cannot be made. No thread is started then: all
/// channels are made first.
fn new_storage_thread_group(
    storage_thread_type: StorageThreadType,
    mem_profiler_chan: MemProfilerChan,
    suffix: &str,
) -> Option<StorageThreads> {
    let client_storage_channel = generic_channel::channel()?;
    let idb_channel = generic_channel::channel()?;
    let web_storage_channel = generic_channel::channel()?;
    let cache_storage_channel = generic_channel::channel()?;
    let (client_storage_gates, client_storage_processes) = channel_for_processes()?;
    let (cache_storage_gates, cache_storage_processes) = channel_for_processes()?;
    let label = storage_thread_type.label();
    // The limits of IndexedDB, counted for both threads below.
    let quota = Arc::new(match storage_thread_type {
        StorageThreadType::Public(directory) => {
            Quota::new(Limits::of_disk(disk_size(&directory.path())))
        },
        StorageThreadType::Private => Quota::in_memory(Limits::private()),
    });
    // IndexedDB keeps its databases where client storage says.
    let client_storage: ClientStorageThreadHandle = match storage_thread_type {
        StorageThreadType::Public(directory) => start_client_storage_thread(
            directory,
            client_storage_channel,
            quota.clone(),
            client_storage_processes,
        ),
        StorageThreadType::Private => start_client_storage_thread_in_memory(
            client_storage_channel,
            quota.clone(),
            client_storage_processes,
        ),
    };
    let idb: GenericSender<IndexedDBThreadMsg> = IndexedDBThreadFactory::new(
        mem_profiler_chan.clone(),
        format!("indexedDB-reporter-{label}{suffix}"),
        idb_channel,
        quota,
        client_storage.clone(),
        // A site that is emptied to make room loses its `localStorage` too.
        web_storage_channel.0.clone(),
    );

    let storage_dir = match storage_thread_type {
        StorageThreadType::Public(directory) => Some(directory.path()),
        StorageThreadType::Private => None,
    };
    let web_storage: GenericSender<WebStorageThreadMsg> = WebStorageThreadFactory::new(
        storage_dir,
        mem_profiler_chan,
        format!("storage-reporter-{label}{suffix}"),
        web_storage_channel,
    );
    let cache_storage: CacheStorageThreadHandle = start_cache_storage_thread(
        cache_storage_channel,
        cache_storage_processes,
        client_storage.clone(),
    );

    Some(
        StorageThreads::new(
            client_storage.into(),
            idb,
            web_storage,
            cache_storage.into(),
        )
        .with_channels_for_processes(client_storage_gates, cache_storage_gates),
    )
}

/// The second channel of a storage thread, for what the gates of content processes pass on: its
/// sender and what the thread reads. A gate waits while the thread is behind, so that what a
/// process sends does not pile up in this process (#719). Neither in a single process, which has
/// no gates. `None` if the channel, or the thread that reads it, cannot be made.
fn channel_for_processes<T>() -> Option<(Option<GenericSender<T>>, RoutedReceiver<T>)>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
{
    if !opts::get().multiprocess {
        return Some((None, crossbeam_channel::never()));
    }
    let (sender, receiver) = generic_channel::channel()?;
    Some((Some(sender), route_for_processes(receiver, true)?))
}

/// The storage threads of a later private session, with nothing stored. `session` tells their
/// memory reporters apart from those of earlier sessions.
pub fn new_private_storage_threads(
    mem_profiler_chan: MemProfilerChan,
    session: u64,
) -> Option<StorageThreads> {
    new_storage_thread_group(
        StorageThreadType::Private,
        mem_profiler_chan,
        &format!("-{session}"),
    )
}

pub fn new_storage_threads(
    mem_profiler_chan: MemProfilerChan,
    storage_directory: &DataDirectory,
) -> (StorageThreads, StorageThreads) {
    // At the start of the browser, which cannot go on without them.
    let private_storage_threads =
        new_storage_thread_group(StorageThreadType::Private, mem_profiler_chan.clone(), "")
            .expect("the private storage threads of the start");
    let public_storage_threads = new_storage_thread_group(
        StorageThreadType::Public(storage_directory),
        mem_profiler_chan,
        "",
    )
    .expect("the storage threads of the start");

    (private_storage_threads, public_storage_threads)
}

/// Runs the conformance checks of `sql_provider` on a separate thread and logs
/// the results. Join the returned handle to wait for the checks to finish.
#[cfg(feature = "storage-sql-conformance")]
pub fn check_sql_conformance(
    storage_directory: PathBuf,
    sql_provider: Arc<dyn Provider>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("SqlConformance".to_owned())
        .spawn(move || {
            // The checks use their own temporary directory, never existing
            // storage. It is inside the storage directory, because some
            // platforms only allow databases in the application's own
            // directories.
            let dir = match tempfile::Builder::new()
                .prefix(".sql-conformance-")
                .tempdir_in(storage_directory)
            {
                Ok(dir) => dir,
                Err(error) => {
                    warn!("SQL conformance: could not create a temporary directory: {error}");
                    return;
                },
            };
            let report = conformance::run(&sql_provider, dir.path());
            for check in &report.checks {
                match &check.result {
                    Ok(()) => info!("SQL conformance: {}: ok", check.name),
                    Err(error) => warn!("SQL conformance: {}: FAILED: {error}", check.name),
                }
            }
            let failed = report
                .checks
                .iter()
                .filter(|check| check.result.is_err())
                .count();
            if failed == 0 {
                info!("SQL conformance: all {} checks passed", report.checks.len());
            } else {
                warn!(
                    "SQL conformance: {failed} of {} checks failed",
                    report.checks.len()
                );
            }
        })
        .expect("Thread spawning failed")
}
