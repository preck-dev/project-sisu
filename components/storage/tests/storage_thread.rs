/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crossbeam_channel::{Receiver, unbounded};
use profile::mem as profile_mem;
use profile_traits::generic_callback::GenericCallback as IdbCallback;
use profile_traits::time::ProfilerChan;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericCallback, GenericReceiver, GenericSend};
use servo_base::id::{
    PIPELINE_NAMESPACE, PipelineNamespace, PipelineNamespaceId, TEST_PAINTER_ID, TEST_WEBVIEW_ID,
    WebViewId,
};
use servo_default_resources as _;
use servo_url::{ImmutableOrigin, ServoUrl};
use storage::DataDirectory;
use storage_traits::StorageThreads;
use storage_traits::cache_storage::{
    CacheName, CacheStorageThreadMessage, CacheStorageThreadResponse,
};
use storage_traits::client_storage::{
    ClientStorageThreadHandle, ClientStorageThreadMessage, StorageIdentifier, StorageKey,
    StorageProxyMap, StorageType,
};
use storage_traits::indexeddb::{
    AsyncSchemaOperation, BackendError, ConnectionMsg, IndexedDBThreadMsg, IndexedDBTxnMode,
    KeyPath, SyncOperation,
};
use storage_traits::webstorage_thread::{WebStorageThreadMsg, WebStorageType};
use uuid::Uuid;

fn shutdown_storage_group(threads: &StorageThreads) {
    let (client_sender, client_receiver) = generic_channel::channel().unwrap();
    GenericSend::send(threads, ClientStorageThreadMessage::Exit(client_sender))
        .expect("failed to send client storage exit");
    client_receiver
        .recv()
        .expect("failed to receive client storage exit ack");

    let (cache_sender, cache_receiver) = generic_channel::channel().unwrap();
    GenericSend::send(
        threads,
        CacheStorageThreadMessage::Exit(cache_sender.into()),
    )
    .expect("failed to send cache storage exit");
    cache_receiver
        .recv()
        .expect("failed to receive cache storage exit ack");

    let (idb_sender, idb_receiver) = generic_channel::channel().unwrap();
    GenericSend::send(
        threads,
        IndexedDBThreadMsg::Sync(SyncOperation::Exit(idb_sender)),
    )
    .expect("failed to send indexeddb exit");
    idb_receiver
        .recv()
        .expect("failed to receive indexeddb exit ack");

    let (web_storage_sender, web_storage_receiver) = generic_channel::channel().unwrap();
    GenericSend::send(threads, WebStorageThreadMsg::Exit(web_storage_sender))
        .expect("failed to send web storage exit");
    web_storage_receiver
        .recv()
        .expect("failed to receive web storage exit ack");
}

#[test]
fn test_new_storage_threads_create_independent_groups() {
    let mem_profiler_chan = profile_mem::Profiler::create();
    let data_directory = DataDirectory::temporary_with_fallback(None);
    let (private_storage_threads, public_storage_threads) =
        storage::new_storage_threads(mem_profiler_chan, &data_directory);

    shutdown_storage_group(&private_storage_threads);
    shutdown_storage_group(&public_storage_threads);

    // Workaround for https://github.com/servo/servo/issues/32912
    #[cfg(windows)]
    std::thread::sleep(std::time::Duration::from_millis(1000));
}

/// The threads of private pages, and a bottle of their client storage.
fn private_threads() -> (DataDirectory, StorageThreads, StorageThreads) {
    let data_directory = DataDirectory::temporary_with_fallback(None);
    let (private_threads, public_threads) =
        storage::new_storage_threads(profile_mem::Profiler::create(), &data_directory);
    (data_directory, private_threads, public_threads)
}

fn bottle(threads: &StorageThreads, identifier: StorageIdentifier) -> StorageProxyMap {
    if PIPELINE_NAMESPACE.get().is_none() {
        PipelineNamespace::install(PipelineNamespaceId(1));
    }
    ClientStorageThreadHandle::new(GenericSend::<ClientStorageThreadMessage>::sender(threads))
        .obtain_a_storage_bottle_map(
            StorageType::Local,
            Some(WebViewId::new(TEST_PAINTER_ID)),
            storage_key(),
            identifier,
        )
        .recv()
        .unwrap()
        .unwrap()
}

fn origin() -> ImmutableOrigin {
    ServoUrl::parse("https://example.com").unwrap().origin()
}

fn storage_key() -> StorageKey {
    StorageKey::new(origin()).unwrap()
}

fn cache_name(name: &str) -> CacheName {
    name.encode_utf16().collect()
}

/// A callback of the kind that IndexedDB takes, and where its answer arrives.
fn idb_callback<T>() -> (IdbCallback<T>, Receiver<T>)
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
{
    let (sender, receiver) = unbounded();
    let callback = IdbCallback::new(move |answer| {
        let _ = sender.send(answer.unwrap());
    })
    .unwrap();
    (callback, receiver)
}

/// PV4: the end of a private session empties web storage.
#[test]
fn test_end_of_private_session_empties_web_storage() {
    let (_directory, threads, public_threads) = private_threads();
    let (sender, receiver) = generic_channel::channel().unwrap();
    GenericSend::send(
        &threads,
        WebStorageThreadMsg::SetItem(
            sender,
            WebStorageType::Local,
            TEST_WEBVIEW_ID,
            origin(),
            "kept".into(),
            "private".into(),
        ),
    )
    .unwrap();
    receiver.recv().unwrap().unwrap();
    let length = || {
        let (sender, receiver) = generic_channel::channel().unwrap();
        GenericSend::send(
            &threads,
            WebStorageThreadMsg::Length(sender, WebStorageType::Local, TEST_WEBVIEW_ID, origin()),
        )
        .unwrap();
        receiver.recv().unwrap()
    };
    assert_eq!(length(), 1);

    GenericSend::send(&threads, WebStorageThreadMsg::EndPrivateSession).unwrap();
    assert_eq!(length(), 0);

    shutdown_storage_group(&threads);
    shutdown_storage_group(&public_threads);
}

/// Listing and clearing web storage return when its thread has left, or leaves before it reads
/// the question.
#[test]
fn test_calls_to_a_web_storage_thread_that_leaves_return_nothing() {
    let (_directory, threads, public_threads) = private_threads();
    let ask = |threads: &StorageThreads| {
        let origins = threads.webstorage_origins(WebStorageType::Local);
        assert!(origins.is_empty());
        threads.clear_webstorage_for_sites(WebStorageType::Local, &["example.com"]);
    };
    let (sender, receiver) = generic_channel::channel().unwrap();
    GenericSend::send(&threads, WebStorageThreadMsg::Exit(sender)).unwrap();
    // The thread may not have read the order to leave yet.
    ask(&threads);
    receiver.recv().unwrap();
    ask(&threads);

    shutdown_storage_group(&public_threads);
}

/// PV4: the end of a private session empties client storage.
#[test]
fn test_end_of_private_session_empties_client_storage() {
    let (_directory, threads, public_threads) = private_threads();
    let create = || {
        let map = bottle(&threads, StorageIdentifier::IndexedDB);
        let receiver = map.handle.create_database(map.bottle_id, "db".to_string());
        receiver.recv().unwrap().unwrap().1
    };
    assert!(create());
    assert!(!create());

    GenericSend::send(&threads, ClientStorageThreadMessage::EndPrivateSession).unwrap();
    assert!(create());

    shutdown_storage_group(&threads);
    shutdown_storage_group(&public_threads);
}

/// PV4: the end of a private session empties the Cache API.
#[test]
fn test_end_of_private_session_empties_cache_storage() {
    let (_directory, threads, public_threads) = private_threads();
    let (callback, receiver) = GenericCallback::new_blocking().unwrap();
    GenericSend::send(
        &threads,
        CacheStorageThreadMessage::OpenCache {
            cache_name: cache_name("kept"),
            callback,
            proxy: bottle(&threads, StorageIdentifier::Caches),
            storage_key: storage_key(),
            writer: Default::default(),
        },
    )
    .unwrap();
    receiver.recv().unwrap();
    let names = || {
        let (callback, receiver) = GenericCallback::new_blocking().unwrap();
        GenericSend::send(
            &threads,
            CacheStorageThreadMessage::CacheNames {
                storage_key: storage_key(),
                callback,
            },
        )
        .unwrap();
        match receiver.recv().unwrap() {
            CacheStorageThreadResponse::CacheNames(names) => names,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(names(), [cache_name("kept")]);

    GenericSend::send(&threads, CacheStorageThreadMessage::EndPrivateSession).unwrap();
    assert!(names().is_empty());

    shutdown_storage_group(&threads);
    shutdown_storage_group(&public_threads);
}

/// PV4: the end of a private session empties IndexedDB.
#[test]
fn test_end_of_private_session_empties_indexeddb() {
    let (_directory, threads, public_threads) = private_threads();
    let (callback, opened) = idb_callback();
    GenericSend::send(
        &threads,
        IndexedDBThreadMsg::Sync(SyncOperation::OpenDatabase(
            callback,
            storage_key(),
            "db".to_string(),
            Some(1),
            Uuid::new_v4(),
            bottle(&threads, StorageIdentifier::IndexedDB),
        )),
    )
    .unwrap();
    opened.recv().unwrap();
    let databases = || {
        let (callback, receiver) = idb_callback();
        GenericSend::send(
            &threads,
            IndexedDBThreadMsg::Sync(SyncOperation::GetDatabases(callback, storage_key())),
        )
        .unwrap();
        receiver.recv().unwrap().unwrap().len()
    };
    assert_eq!(databases(), 1);

    GenericSend::send(&threads, IndexedDBThreadMsg::EndPrivateSession).unwrap();
    assert_eq!(databases(), 0);

    shutdown_storage_group(&threads);
    shutdown_storage_group(&public_threads);
}

/// A new transaction is refused, and does not panic the thread that asks, when the end of a
/// private session has forgotten the database, and when the thread has left (#1141).
#[test]
fn test_a_transaction_asked_of_an_ended_private_session_is_refused() {
    let (_directory, threads, public_threads) = private_threads();
    let (callback, opened) = idb_callback();
    GenericSend::send(
        &threads,
        IndexedDBThreadMsg::Sync(SyncOperation::OpenDatabase(
            callback,
            storage_key(),
            "db".to_string(),
            Some(1),
            Uuid::new_v4(),
            bottle(&threads, StorageIdentifier::IndexedDB),
        )),
    )
    .unwrap();
    opened.recv().unwrap();
    let (time_sender, _time_receiver) = generic_channel::channel().unwrap();
    let transaction = || {
        threads.create_indexeddb_transaction(
            origin(),
            "db".to_string(),
            IndexedDBTxnMode::Readonly,
            Vec::new(),
            ProfilerChan(Some(time_sender.clone())),
        )
    };
    assert!(transaction().is_some());

    GenericSend::send(&threads, IndexedDBThreadMsg::EndPrivateSession).unwrap();
    assert_eq!(transaction(), None);

    let (sender, receiver) = generic_channel::channel().unwrap();
    GenericSend::send(
        &threads,
        IndexedDBThreadMsg::Sync(SyncOperation::Exit(sender)),
    )
    .unwrap();
    // The thread may not have read the order to leave yet.
    assert_eq!(transaction(), None);
    receiver.recv().unwrap();
    assert_eq!(transaction(), None);

    let (sender, receiver) = generic_channel::channel().unwrap();
    GenericSend::send(&threads, ClientStorageThreadMessage::Exit(sender)).unwrap();
    receiver.recv().unwrap();
    let (sender, receiver) = generic_channel::channel().unwrap();
    GenericSend::send(&threads, CacheStorageThreadMessage::Exit(sender.into())).unwrap();
    receiver.recv().unwrap();
    let (sender, receiver) = generic_channel::channel().unwrap();
    GenericSend::send(&threads, WebStorageThreadMsg::Exit(sender)).unwrap();
    receiver.recv().unwrap();
    shutdown_storage_group(&public_threads);
}

/// An index operation on a database that is gone is answered with an error, as the operations on
/// object stores are (#1731).
#[test]
fn test_an_index_operation_on_a_database_that_is_gone_is_answered() {
    let (_directory, threads, public_threads) = private_threads();
    let (callback, errors) = idb_callback();
    let name = || "index".to_string();
    for operation in [
        AsyncSchemaOperation::CreateIndex {
            callback: callback.clone(),
            index_name: name(),
            key_path: KeyPath::String("key".to_string()),
            unique: false,
            multi_entry: false,
        },
        AsyncSchemaOperation::RenameIndex {
            callback: callback.clone(),
            index_name: name(),
            new_name: name(),
        },
        AsyncSchemaOperation::DeleteIndex {
            callback: callback.clone(),
            index_name: name(),
        },
    ] {
        GenericSend::send(
            &threads,
            IndexedDBThreadMsg::AsyncSchemaOperation {
                origin: origin(),
                database_name: "gone".to_string(),
                store_name: "store".to_string(),
                operation,
                transaction_serial_number: 1,
            },
        )
        .unwrap();
        let error = errors
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("an answer");
        assert!(matches!(error, BackendError::DbNotFound), "{error:?}");
    }

    shutdown_storage_group(&threads);
    shutdown_storage_group(&public_threads);
}

/// A storage proxy map as a content process that never answers writes it: the bottle is its own,
/// and the handle leads to a channel that nothing reads.
fn silent(map: &StorageProxyMap) -> (StorageProxyMap, GenericReceiver<ClientStorageThreadMessage>) {
    let (sender, unread) = generic_channel::channel().unwrap();
    let map = StorageProxyMap {
        bottle_id: map.bottle_id,
        handle: ClientStorageThreadHandle::new(sender),
    };
    (map, unread)
}

/// Longer than any of these answers takes, and shorter than the storage thread's own limit.
const ANSWER: Duration = Duration::from_secs(5);

/// #2903: IndexedDB asks client storage itself, not through the handle that a message carries.
/// A handle that never answers holds up neither its own request nor anyone else's.
#[test]
fn test_indexeddb_does_not_wait_for_the_handle_in_a_message() {
    let (_directory, threads, public_threads) = private_threads();
    let map = bottle(&threads, StorageIdentifier::IndexedDB);
    let (silent_map, _unread) = silent(&map);

    let open = |name: &str, map: &StorageProxyMap| {
        let (callback, answers) = idb_callback();
        let id = Uuid::new_v4();
        GenericSend::send(
            &threads,
            IndexedDBThreadMsg::Sync(SyncOperation::OpenDatabase(
                callback,
                storage_key(),
                name.to_string(),
                Some(1),
                id,
                map.clone(),
            )),
        )
        .unwrap();
        match answers.recv_timeout(ANSWER).expect("an answer to open") {
            ConnectionMsg::Upgrade { transaction, .. } => (id, transaction),
            other => panic!("{other:?}"),
        }
    };
    let delete = |name: &str| {
        let (callback, answers) = idb_callback();
        GenericSend::send(
            &threads,
            IndexedDBThreadMsg::Sync(SyncOperation::DeleteDatabase(
                callback,
                storage_key(),
                name.to_string(),
                Uuid::new_v4(),
                silent_map.clone(),
            )),
        )
        .unwrap();
        answers
            .recv_timeout(ANSWER)
            .expect("an answer to delete")
            .unwrap()
    };
    let stored = |name: &str| {
        let receiver = map.handle.create_database(map.bottle_id, name.to_string());
        !receiver.recv().unwrap().unwrap().1
    };

    // A new database is made.
    let (aborted, _) = open("aborted", &silent_map);
    // Another page is not held up.
    open("other", &map);
    // The upgrade of the first is aborted: the database that it made is deleted.
    GenericSend::send(
        &threads,
        IndexedDBThreadMsg::Sync(SyncOperation::AbortPendingUpgrades {
            pending_upgrades: HashMap::from([("aborted".to_string(), HashSet::from([aborted]))]),
            origin: origin(),
        }),
    )
    .unwrap();
    // A database that is open.
    let (_, transaction) = open("open", &map);
    GenericSend::send(
        &threads,
        IndexedDBThreadMsg::Sync(SyncOperation::UpgradeTransactionFinished {
            origin: origin(),
            db_name: "open".to_string(),
            txn: transaction,
            committed: true,
        }),
    )
    .unwrap();
    assert_eq!(delete("open"), 1);
    // A database that nothing has opened.
    assert!(!stored("unopened"));
    assert_eq!(delete("unopened"), 0);
    assert!(!stored("aborted"));
    assert!(!stored("open"));
    assert!(!stored("unopened"));

    shutdown_storage_group(&threads);
    shutdown_storage_group(&public_threads);
}

/// #2903: as the test above, for the cache storage thread, before `OpenCache` is opened to
/// content processes.
#[test]
fn test_cache_storage_does_not_wait_for_the_handle_in_a_message() {
    let (_directory, threads, public_threads) = private_threads();
    let (silent_map, _unread) = silent(&bottle(&threads, StorageIdentifier::Caches));

    let (callback, receiver) = GenericCallback::new_blocking().unwrap();
    GenericSend::send(
        &threads,
        CacheStorageThreadMessage::OpenCache {
            storage_key: storage_key(),
            cache_name: cache_name("cache"),
            callback,
            proxy: silent_map.clone(),
            writer: Default::default(),
        },
    )
    .unwrap();
    assert!(matches!(
        receiver.try_recv_timeout(ANSWER),
        Ok(CacheStorageThreadResponse::OpenCacheResult(Ok(_)))
    ));

    let (callback, receiver) = GenericCallback::new_blocking().unwrap();
    GenericSend::send(
        &threads,
        CacheStorageThreadMessage::DeleteCache {
            storage_key: storage_key(),
            cache_name: cache_name("cache"),
            callback,
            proxy: silent_map,
        },
    )
    .unwrap();
    assert!(matches!(
        receiver.try_recv_timeout(ANSWER),
        Ok(CacheStorageThreadResponse::DeleteCacheResult(Ok(true)))
    ));

    shutdown_storage_group(&threads);
    shutdown_storage_group(&public_threads);
}

/// #2903: a request that client storage refuses is answered with the error and leaves the queue of
/// its database, so the next request for the same name is answered too.
#[test]
fn test_indexeddb_goes_on_after_client_storage_refuses_a_request() {
    let (_directory, threads, public_threads) = private_threads();
    let map = bottle(&threads, StorageIdentifier::IndexedDB);
    let no_bottle = StorageProxyMap {
        bottle_id: -1,
        handle: map.handle.clone(),
    };

    let open = |map: &StorageProxyMap| {
        let (callback, answers) = idb_callback();
        GenericSend::send(
            &threads,
            IndexedDBThreadMsg::Sync(SyncOperation::OpenDatabase(
                callback,
                storage_key(),
                "db".to_string(),
                Some(1),
                Uuid::new_v4(),
                map.clone(),
            )),
        )
        .unwrap();
        answers.recv_timeout(ANSWER).expect("an answer to open")
    };
    let delete = |map: &StorageProxyMap| {
        let (callback, answers) = idb_callback();
        GenericSend::send(
            &threads,
            IndexedDBThreadMsg::Sync(SyncOperation::DeleteDatabase(
                callback,
                storage_key(),
                "db".to_string(),
                Uuid::new_v4(),
                map.clone(),
            )),
        )
        .unwrap();
        answers.recv_timeout(ANSWER).expect("an answer to delete")
    };

    let answer = open(&no_bottle);
    assert!(
        matches!(answer, ConnectionMsg::DatabaseError { .. }),
        "{answer:?}"
    );
    let transaction = match open(&map) {
        ConnectionMsg::Upgrade { transaction, .. } => transaction,
        other => panic!("{other:?}"),
    };
    GenericSend::send(
        &threads,
        IndexedDBThreadMsg::Sync(SyncOperation::UpgradeTransactionFinished {
            origin: origin(),
            db_name: "db".to_string(),
            txn: transaction,
            committed: true,
        }),
    )
    .unwrap();

    // The database is open.
    assert!(delete(&no_bottle).is_err());
    assert_eq!(delete(&map).unwrap(), 1);

    shutdown_storage_group(&threads);
    shutdown_storage_group(&public_threads);
}

/// #2964: with one process, what the storage threads ask of client storage after it has left, as
/// it does when the browser closes, gets no answer. The request is answered with an error and the
/// thread goes on.
#[test]
fn test_storage_threads_go_on_when_client_storage_has_left() {
    let (_directory, threads, public_threads) = private_threads();
    let databases = bottle(&threads, StorageIdentifier::IndexedDB);
    let caches = bottle(&threads, StorageIdentifier::Caches);
    let open_cache = |name: &str| {
        let (callback, receiver) = GenericCallback::new_blocking().unwrap();
        GenericSend::send(
            &threads,
            CacheStorageThreadMessage::OpenCache {
                storage_key: storage_key(),
                cache_name: cache_name(name),
                callback,
                proxy: caches.clone(),
                writer: Default::default(),
            },
        )
        .unwrap();
        receiver.try_recv_timeout(ANSWER)
    };
    assert!(matches!(
        open_cache("kept"),
        Ok(CacheStorageThreadResponse::OpenCacheResult(Ok(_)))
    ));

    let (sender, receiver) = generic_channel::channel().unwrap();
    GenericSend::send(&threads, ClientStorageThreadMessage::Exit(sender)).unwrap();
    receiver.recv().unwrap();

    // Twice each: the thread is still there after the first.
    for _ in 0..2 {
        let (callback, answers) = idb_callback();
        GenericSend::send(
            &threads,
            IndexedDBThreadMsg::Sync(SyncOperation::OpenDatabase(
                callback,
                storage_key(),
                "db".to_string(),
                Some(1),
                Uuid::new_v4(),
                databases.clone(),
            )),
        )
        .unwrap();
        let answer = answers.recv_timeout(ANSWER).expect("an answer to open");
        assert!(
            matches!(answer, ConnectionMsg::DatabaseError { .. }),
            "{answer:?}"
        );

        let (callback, answers) = idb_callback();
        GenericSend::send(
            &threads,
            IndexedDBThreadMsg::Sync(SyncOperation::DeleteDatabase(
                callback,
                storage_key(),
                "db".to_string(),
                Uuid::new_v4(),
                databases.clone(),
            )),
        )
        .unwrap();
        let answer = answers.recv_timeout(ANSWER).expect("an answer to delete");
        assert!(answer.is_err(), "{answer:?}");

        assert!(matches!(
            open_cache("new"),
            Ok(CacheStorageThreadResponse::OpenCacheResult(Err(_)))
        ));
    }

    let (callback, receiver) = GenericCallback::new_blocking().unwrap();
    GenericSend::send(
        &threads,
        CacheStorageThreadMessage::DeleteCache {
            storage_key: storage_key(),
            cache_name: cache_name("kept"),
            callback,
            proxy: caches.clone(),
        },
    )
    .unwrap();
    assert!(matches!(
        receiver.try_recv_timeout(ANSWER),
        Ok(CacheStorageThreadResponse::DeleteCacheResult(Err(_)))
    ));

    // Both still read their channels.
    let (sender, receiver) = generic_channel::channel().unwrap();
    GenericSend::send(&threads, CacheStorageThreadMessage::Exit(sender.into())).unwrap();
    assert!(
        receiver.try_recv_timeout(ANSWER).is_ok(),
        "cache storage left"
    );
    let (sender, receiver) = generic_channel::channel().unwrap();
    GenericSend::send(
        &threads,
        IndexedDBThreadMsg::Sync(SyncOperation::Exit(sender)),
    )
    .unwrap();
    assert!(receiver.try_recv_timeout(ANSWER).is_ok(), "IndexedDB left");
    let (sender, receiver) = generic_channel::channel().unwrap();
    GenericSend::send(&threads, WebStorageThreadMsg::Exit(sender)).unwrap();
    receiver.recv().unwrap();

    shutdown_storage_group(&public_threads);
}
