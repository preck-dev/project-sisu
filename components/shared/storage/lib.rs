/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use malloc_size_of::malloc_size_of_is_0;
use profile_traits::generic_channel as profile_generic_channel;
use profile_traits::time::ProfilerChan;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericCallback, GenericSend, GenericSender, SendResult};
use servo_url::ImmutableOrigin;

use crate::cache_storage::CacheStorageThreadMessage;
use crate::client_storage::{ClientStorageThreadHandle, ClientStorageThreadMessage};
use crate::indexeddb::{IndexedDBThreadMsg, IndexedDBTxnMode, SyncOperation};
use crate::webstorage_thread::{OriginDescriptor, WebStorageThreadMsg, WebStorageType};

pub mod cache_storage;
pub mod client_storage;
pub mod connection;
pub mod indexeddb;
pub mod webstorage_thread;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct StorageThreads {
    client_storage_thread: GenericSender<ClientStorageThreadMessage>,
    idb_thread: GenericSender<IndexedDBThreadMsg>,
    web_storage_thread: GenericSender<WebStorageThreadMsg>,
    cache_storage_thread: GenericSender<CacheStorageThreadMessage>,
    /// The second channels of two of the threads, for what the gates of content processes pass
    /// on (#719). Only the first process has them: they are never sent to another.
    #[serde(skip)]
    client_storage_for_processes: Option<GenericSender<ClientStorageThreadMessage>>,
    #[serde(skip)]
    cache_storage_for_processes: Option<GenericSender<CacheStorageThreadMessage>>,
}

impl StorageThreads {
    pub fn new(
        client_storage_thread: GenericSender<ClientStorageThreadMessage>,
        idb_thread: GenericSender<IndexedDBThreadMsg>,
        web_storage_thread: GenericSender<WebStorageThreadMsg>,
        cache_storage_thread: GenericSender<CacheStorageThreadMessage>,
    ) -> StorageThreads {
        StorageThreads {
            client_storage_thread,
            idb_thread,
            web_storage_thread,
            cache_storage_thread,
            client_storage_for_processes: None,
            cache_storage_for_processes: None,
        }
    }

    /// Give the gates of content processes their own way to the threads of client and cache
    /// storage, on channels that those threads read no faster than they work. The constellation
    /// sends into the other channels and so never waits behind a process (#719).
    pub fn with_channels_for_processes(
        mut self,
        client_storage: Option<GenericSender<ClientStorageThreadMessage>>,
        cache_storage: Option<GenericSender<CacheStorageThreadMessage>>,
    ) -> StorageThreads {
        self.client_storage_for_processes = client_storage;
        self.cache_storage_for_processes = cache_storage;
        self
    }

    /// Where a gate passes on what its process says to client storage. In one process there are
    /// no gates and no second channel.
    pub fn client_storage_for_processes(&self) -> GenericSender<ClientStorageThreadMessage> {
        self.client_storage_for_processes
            .as_ref()
            .unwrap_or(&self.client_storage_thread)
            .clone()
    }

    /// As [`client_storage_for_processes`](Self::client_storage_for_processes), for cache storage.
    pub fn cache_storage_for_processes(&self) -> GenericSender<CacheStorageThreadMessage> {
        self.cache_storage_for_processes
            .as_ref()
            .unwrap_or(&self.cache_storage_thread)
            .clone()
    }

    pub fn persisted(
        &self,
        origin: ImmutableOrigin,
        sender: GenericCallback<Result<bool, String>>,
    ) -> SendResult {
        self.client_storage_thread
            .send(ClientStorageThreadMessage::Persisted { origin, sender })
    }

    pub fn persist(
        &self,
        origin: ImmutableOrigin,
        permission_granted: bool,
        sender: GenericCallback<Result<bool, String>>,
    ) -> SendResult {
        self.client_storage_thread
            .send(ClientStorageThreadMessage::Persist {
                origin,
                permission_granted,
                sender,
            })
    }

    pub fn estimate(
        &self,
        origin: ImmutableOrigin,
        sender: GenericCallback<Result<(u64, u64), String>>,
    ) -> SendResult {
        self.client_storage_thread
            .send(ClientStorageThreadMessage::Estimate { origin, sender })
    }

    pub fn client_storage_handle(&self) -> ClientStorageThreadHandle {
        self.client_storage_thread.clone().into()
    }

    /// The serial number of a new IndexedDB transaction. `None` if the database is not there
    /// (the end of a private session forgets it), or if no answer comes.
    pub fn create_indexeddb_transaction(
        &self,
        origin: ImmutableOrigin,
        db_name: String,
        mode: IndexedDBTxnMode,
        scope: Vec<String>,
        time_profiler: ProfilerChan,
    ) -> Option<u64> {
        let Some((sender, receiver)) = profile_generic_channel::channel(time_profiler) else {
            log::warn!("A transaction is not made: no channel could be made");
            return None;
        };
        let _ = self
            .idb_thread
            .send(IndexedDBThreadMsg::Sync(SyncOperation::CreateTransaction {
                sender,
                origin,
                db_name,
                mode,
                scope,
            }));
        receiver.recv().ok()?.ok()
    }

    /// The origin of every IndexedDB database, once for each database.
    pub fn indexeddb_origins(&self) -> Vec<String> {
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("IndexedDB is not listed: no channel could be made");
            return Vec::new();
        };
        let _ = self
            .client_storage_thread
            .send(ClientStorageThreadMessage::DatabaseOrigins { sender });
        receiver.recv().unwrap_or_default()
    }

    /// Closes and deletes the IndexedDB databases of the `sites`, and waits until it is done.
    pub fn clear_indexeddb_for_sites(&self, sites: &[&str]) {
        let sites = sites.iter().map(|site| site.to_string()).collect();
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("IndexedDB of sites is not cleared: no channel could be made");
            return;
        };
        let _ = self.idb_thread.send(IndexedDBThreadMsg::ClearDataForSites {
            sites,
            client_storage: self.client_storage_handle(),
            sender,
        });
        let _ = receiver.recv();
    }

    // TODO: Consider changing to `webstorage_sites`
    pub fn webstorage_origins(&self, storage_type: WebStorageType) -> Vec<OriginDescriptor> {
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("Web storage is not listed: no channel could be made");
            return Vec::new();
        };
        let _ = self
            .web_storage_thread
            .send(WebStorageThreadMsg::ListOrigins(sender, storage_type));
        // Nothing from a thread that has left with its private session.
        receiver.recv().unwrap_or_default()
    }

    pub fn clear_webstorage_for_sites(&self, storage_type: WebStorageType, sites: &[&str]) {
        let sites = sites.iter().map(|site| site.to_string()).collect();
        let Some((sender, receiver)) = generic_channel::channel() else {
            log::warn!("Web storage of sites is not cleared: no channel could be made");
            return;
        };
        let _ = self
            .web_storage_thread
            .send(WebStorageThreadMsg::ClearDataForSites(
                sender,
                storage_type,
                sites,
            ));
        let _ = receiver.recv();
    }
}

impl GenericSend<ClientStorageThreadMessage> for StorageThreads {
    fn send(&self, msg: ClientStorageThreadMessage) -> SendResult {
        self.client_storage_thread.send(msg)
    }

    fn sender(&self) -> GenericSender<ClientStorageThreadMessage> {
        self.client_storage_thread.clone()
    }
}

impl GenericSend<IndexedDBThreadMsg> for StorageThreads {
    fn send(&self, msg: IndexedDBThreadMsg) -> SendResult {
        self.idb_thread.send(msg)
    }

    fn sender(&self) -> GenericSender<IndexedDBThreadMsg> {
        self.idb_thread.clone()
    }
}

impl GenericSend<WebStorageThreadMsg> for StorageThreads {
    fn send(&self, msg: WebStorageThreadMsg) -> SendResult {
        self.web_storage_thread.send(msg)
    }

    fn sender(&self) -> GenericSender<WebStorageThreadMsg> {
        self.web_storage_thread.clone()
    }
}

impl GenericSend<CacheStorageThreadMessage> for StorageThreads {
    fn send(&self, msg: CacheStorageThreadMessage) -> SendResult {
        self.cache_storage_thread.send(msg)
    }

    fn sender(&self) -> GenericSender<CacheStorageThreadMessage> {
        self.cache_storage_thread.clone()
    }
}

// Ignore the sub-fields
malloc_size_of_is_0!(StorageThreads);
