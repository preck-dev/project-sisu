/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crossbeam_channel::{Receiver, unbounded};
use profile::mem as profile_mem;
use profile_traits::generic_callback::GenericCallback as IdbCallback;
use profile_traits::time::ProfilerChan;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericCallback, GenericSend};
use servo_base::id::{
    PIPELINE_NAMESPACE, PipelineNamespace, PipelineNamespaceId, TEST_PAINTER_ID, TEST_WEBVIEW_ID,
    WebViewId,
};
use servo_default_resources as _;
use servo_url::{ImmutableOrigin, ServoUrl};
use storage::DataDirectory;
use storage_traits::StorageThreads;
use storage_traits::cache_storage::{CacheStorageThreadMessage, CacheStorageThreadResponse};
use storage_traits::client_storage::{
    ClientStorageThreadHandle, ClientStorageThreadMessage, StorageIdentifier, StorageProxyMap,
    StorageType,
};
use storage_traits::indexeddb::{
    AsyncOperation, AsyncReadOnlyOperation, AsyncSchemaOperation, BackendError, ConnectionMsg,
    IndexedDBKeyRange, IndexedDBThreadMsg, IndexedDBTxnMode, KeyPath, SyncOperation,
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
            identifier,
            origin(),
        )
        .recv()
        .unwrap()
        .unwrap()
}

fn origin() -> ImmutableOrigin {
    ServoUrl::parse("https://example.com").unwrap().origin()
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
            cache_name: "kept".to_string(),
            callback,
            proxy: bottle(&threads, StorageIdentifier::Caches),
            origin: origin(),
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
                origin: origin(),
                callback,
            },
        )
        .unwrap();
        match receiver.recv().unwrap() {
            CacheStorageThreadResponse::CacheNames(names) => names,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(names(), ["kept"]);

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
            origin(),
            "db".to_string(),
            Some(1),
            Uuid::new_v4(),
            bottle(&threads, StorageIdentifier::IndexedDB),
        )),
    )
    .unwrap();
    let ConnectionMsg::Upgrade { transaction, .. } = opened.recv().unwrap() else {
        panic!("a new database is upgraded");
    };
    let (callback, committed) = idb_callback();
    GenericSend::send(
        &threads,
        IndexedDBThreadMsg::Sync(SyncOperation::Commit(
            callback,
            origin(),
            "db".to_string(),
            transaction,
        )),
    )
    .unwrap();
    committed.recv().unwrap().result.unwrap();
    let databases = || {
        let (callback, receiver) = idb_callback();
        GenericSend::send(
            &threads,
            IndexedDBThreadMsg::Sync(SyncOperation::GetDatabases(callback, origin())),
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

/// A commit that waits for an abandoned transaction is answered when that one has ended, also
/// when its own transaction asked for nothing (#2759).
#[test]
fn test_a_commit_behind_an_abandoned_transaction_is_answered() {
    let (_directory, threads, public_threads) = private_threads();
    let send = |message: IndexedDBThreadMsg| GenericSend::send(&threads, message).unwrap();
    let sync = |operation: SyncOperation| send(IndexedDBThreadMsg::Sync(operation));
    let name = || "db".to_string();

    let (callback, opened) = idb_callback();
    sync(SyncOperation::OpenDatabase(
        callback,
        origin(),
        name(),
        Some(1),
        Uuid::new_v4(),
        bottle(&threads, StorageIdentifier::IndexedDB),
    ));
    let ConnectionMsg::Upgrade { transaction, .. } = opened.recv().unwrap() else {
        panic!("a new database is upgraded");
    };
    let commit = |txn: u64| {
        let (callback, committed) = idb_callback();
        sync(SyncOperation::Commit(callback, origin(), name(), txn));
        committed
    };
    let finished = |txn: u64| {
        sync(SyncOperation::TransactionFinished {
            origin: origin(),
            db_name: name(),
            txn,
        })
    };
    commit(transaction).recv().unwrap().result.unwrap();
    sync(SyncOperation::UpgradeTransactionFinished {
        origin: origin(),
        db_name: name(),
        txn: transaction,
        committed: true,
    });
    finished(transaction);

    let create = || {
        let (sender, receiver) = generic_channel::channel().unwrap();
        sync(SyncOperation::CreateTransaction {
            sender,
            origin: origin(),
            db_name: name(),
            mode: IndexedDBTxnMode::Readwrite,
            scope: vec!["books".to_string()],
        });
        receiver.recv().unwrap().unwrap()
    };
    let ask = |txn: u64| {
        send(IndexedDBThreadMsg::Async(
            origin(),
            name(),
            "books".to_string(),
            txn,
            0,
            IndexedDBTxnMode::Readwrite,
            AsyncOperation::ReadOnly(AsyncReadOnlyOperation::Count {
                callback: idb_callback().0,
                key_range: IndexedDBKeyRange::default(),
            }),
        ))
    };
    // The writer, then one that asks for a record and one that asks for nothing.
    let writer = create();
    ask(writer);
    let abandoned = create();
    ask(abandoned);
    let first = commit(abandoned);
    finished(abandoned);
    let empty = create();
    let second = commit(empty);
    // Then so many of a page that is left that a call for each, one inside the other, would
    // overflow the stack of the storage thread.
    let more: Vec<_> = (0..3000)
        .map(|_| {
            let txn = create();
            let committed = commit(txn);
            finished(txn);
            committed
        })
        .collect();
    finished(writer);

    let wait = std::time::Duration::from_secs(10);
    first.recv_timeout(wait).unwrap().result.unwrap();
    second.recv_timeout(wait).unwrap().result.unwrap();
    finished(empty);
    for committed in more {
        committed.recv_timeout(wait).unwrap().result.unwrap();
    }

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
            origin(),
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
