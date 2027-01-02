/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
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
    AsyncOperation, AsyncReadOnlyOperation, AsyncReadWriteOperation, AsyncSchemaOperation,
    BackendError, ConnectionMsg, IndexedDBKeyRange, IndexedDBThreadMsg, IndexedDBTxnMode, KeyPath,
    SyncOperation, TxnCompleteMsg,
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
    bottle_for(threads, identifier, origin())
}

fn bottle_of(threads: &StorageThreads, origin: ImmutableOrigin) -> StorageProxyMap {
    bottle_for(threads, StorageIdentifier::IndexedDB, origin)
}

fn bottle_for(
    threads: &StorageThreads,
    identifier: StorageIdentifier,
    origin: ImmutableOrigin,
) -> StorageProxyMap {
    if PIPELINE_NAMESPACE.get().is_none() {
        PipelineNamespace::install(PipelineNamespaceId(1));
    }
    ClientStorageThreadHandle::new(GenericSend::<ClientStorageThreadMessage>::sender(threads))
        .obtain_a_storage_bottle_map(
            StorageType::Local,
            Some(WebViewId::new(TEST_PAINTER_ID)),
            StorageKey::new(origin).unwrap(),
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
        storage_key(),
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

fn site(name: &str) -> ImmutableOrigin {
    ServoUrl::parse(&format!("https://{name}.example"))
        .unwrap()
        .origin()
}

const DEADLINE: Duration = Duration::from_secs(10);

/// A database "db" of a site with an object store "books", through the messages of a page.
struct Database<'a> {
    threads: &'a StorageThreads,
    origin: ImmutableOrigin,
}

impl<'a> Database<'a> {
    fn open(threads: &'a StorageThreads, origin: ImmutableOrigin) -> Database<'a> {
        let database = Database { threads, origin };
        let (callback, opened) = idb_callback();
        database.sync(SyncOperation::OpenDatabase(
            callback,
            StorageKey::new(database.origin.clone()).unwrap(),
            "db".to_string(),
            Some(1),
            Uuid::new_v4(),
            bottle_of(threads, database.origin.clone()),
        ));
        let ConnectionMsg::Upgrade { transaction, .. } =
            opened.recv_timeout(DEADLINE).expect("an upgrade")
        else {
            panic!("a new database is upgraded");
        };
        let (callback, _errors) = idb_callback();
        database.send(IndexedDBThreadMsg::AsyncSchemaOperation {
            origin: database.origin.clone(),
            database_name: "db".to_string(),
            store_name: "books".to_string(),
            operation: AsyncSchemaOperation::CreateObjectStore {
                callback,
                key_path: None,
                auto_increment: true,
            },
            transaction_serial_number: transaction,
        });
        database
            .commit(transaction)
            .recv_timeout(DEADLINE)
            .expect("the upgrade")
            .result
            .unwrap();
        database.sync(SyncOperation::UpgradeTransactionFinished {
            origin: database.origin.clone(),
            db_name: "db".to_string(),
            txn: transaction,
            committed: true,
        });
        database.finished(transaction);
        opened.recv_timeout(DEADLINE).expect("a connection");
        database
    }

    fn send(&self, message: IndexedDBThreadMsg) {
        GenericSend::send(self.threads, message).unwrap();
    }

    fn sync(&self, operation: SyncOperation) {
        self.send(IndexedDBThreadMsg::Sync(operation));
    }

    fn create_transaction(&self) -> u64 {
        let (sender, receiver) = generic_channel::channel().unwrap();
        self.sync(SyncOperation::CreateTransaction {
            sender,
            origin: self.origin.clone(),
            db_name: "db".to_string(),
            mode: IndexedDBTxnMode::Readwrite,
            scope: vec!["books".to_string()],
        });
        receiver
            .try_recv_timeout(DEADLINE)
            .ok()
            .expect("a transaction")
            .unwrap()
    }

    /// Puts a record; `answered` runs in the batch, which goes on once it has returned.
    fn put(&self, txn: u64, answered: impl FnMut() + Send + 'static) {
        let mut answered = answered;
        let callback = IdbCallback::new(move |_| answered()).unwrap();
        self.send(IndexedDBThreadMsg::Async(
            self.origin.clone(),
            "db".to_string(),
            "books".to_string(),
            txn,
            0,
            IndexedDBTxnMode::Readwrite,
            AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                callback,
                key: None,
                value: vec![1],
                should_overwrite: false,
                key_generator_current_number: None,
                index_keys: vec![],
            }),
        ));
    }

    fn commit(&self, txn: u64) -> Receiver<TxnCompleteMsg> {
        let (callback, committed) = idb_callback();
        self.sync(SyncOperation::Commit(
            callback,
            self.origin.clone(),
            "db".to_string(),
            txn,
        ));
        committed
    }

    fn finished(&self, txn: u64) {
        self.sync(SyncOperation::TransactionFinished {
            origin: self.origin.clone(),
            db_name: "db".to_string(),
            txn,
        });
    }

    /// Writes a record and commits it.
    fn write(&self) {
        let txn = self.create_transaction();
        self.put(txn, || {});
        self.commit(txn)
            .recv_timeout(DEADLINE)
            .expect("a commit")
            .result
            .unwrap();
        self.finished(txn);
    }

    /// The number that the key generator of "books" has reached.
    fn generated(&self) -> i64 {
        let (sender, receiver) = generic_channel::channel().unwrap();
        self.sync(SyncOperation::GetObjectStore(
            sender,
            self.origin.clone(),
            "db".to_string(),
            "books".to_string(),
        ));
        receiver
            .try_recv_timeout(DEADLINE)
            .ok()
            .expect("the object store")
            .unwrap()
            .key_generator_current_number
            .unwrap()
    }
}

/// A closure that says that it has been reached, and waits to be let go.
fn held() -> (impl FnMut() + Send + 'static, Receiver<()>, Sender<()>) {
    let (reached_sender, reached) = unbounded();
    let (release, released) = unbounded::<()>();
    let hold = move || {
        let _ = reached_sender.send(());
        let _ = released.recv_timeout(3 * DEADLINE);
    };
    (hold, reached, release)
}

/// The storage thread serves every site: it must not wait while a transaction is rolled back
/// beside a batch of requests that still runs.
fn a_page_that_goes_holds_up_no_other_site(threads: &StorageThreads) {
    let first = Database::open(threads, site("first"));
    let other = Database::open(threads, site("other"));

    let txn = first.create_transaction();
    let (hold, reached, release) = held();
    first.put(txn, hold);
    reached.recv_timeout(DEADLINE).expect("the batch");
    // The page is gone.
    first.finished(txn);

    other.write();
    assert_eq!(other.generated(), 2);

    release.send(()).unwrap();
    // What the page wrote is taken back, and the next one can write.
    first.write();
    assert_eq!(first.generated(), 2);
}

#[test]
fn test_a_page_that_goes_holds_up_no_other_site() {
    let (_directory, threads, public_threads) = private_threads();
    a_page_that_goes_holds_up_no_other_site(&threads);
    a_page_that_goes_holds_up_no_other_site(&public_threads);
    shutdown_storage_group(&threads);
    shutdown_storage_group(&public_threads);
}

/// A page aborts and asks at once for the database to be deleted, while a batch of requests
/// still writes: it hears of the abort, and the files are deleted once nothing has them open.
fn a_delete_waits_for_the_roll_back(threads: &StorageThreads) {
    let first = Database::open(threads, site("first"));
    let other = Database::open(threads, site("other"));

    let txn = first.create_transaction();
    let (hold, reached, release) = held();
    first.put(txn, hold);
    reached.recv_timeout(DEADLINE).expect("the batch");
    let (callback, aborted) = idb_callback();
    first.sync(SyncOperation::Abort(
        callback,
        first.origin.clone(),
        "db".to_string(),
        txn,
    ));
    let (callback, deleted) = idb_callback();
    first.sync(SyncOperation::DeleteDatabase(
        callback,
        StorageKey::new(first.origin.clone()).unwrap(),
        "db".to_string(),
        Uuid::new_v4(),
        bottle_of(threads, first.origin.clone()),
    ));

    // The storage thread has read both messages when it answers for another site.
    other.write();
    assert!(deleted.try_recv().is_err(), "deleted beside the writer");

    release.send(()).unwrap();
    let answer: TxnCompleteMsg = aborted.recv_timeout(DEADLINE).expect("the abort");
    assert!(answer.result.is_err());
    deleted
        .recv_timeout(DEADLINE)
        .expect("the deletion")
        .unwrap();
}

#[test]
fn test_a_delete_waits_for_the_roll_back() {
    let (_directory, threads, public_threads) = private_threads();
    a_delete_waits_for_the_roll_back(&threads);
    a_delete_waits_for_the_roll_back(&public_threads);
    shutdown_storage_group(&threads);
    shutdown_storage_group(&public_threads);
}

/// With one process the answer to a commit runs in the thread that committed: holding it shows
/// that this is not the thread that serves the sites.
fn a_commit_holds_up_no_other_site(threads: &StorageThreads) {
    let first = Database::open(threads, site("first"));
    let other = Database::open(threads, site("other"));

    let txn = first.create_transaction();
    first.put(txn, || {});
    let (mut hold, reached, release) = held();
    let callback = IdbCallback::new(move |_| hold()).unwrap();
    first.sync(SyncOperation::Commit(
        callback,
        first.origin.clone(),
        "db".to_string(),
        txn,
    ));
    reached.recv_timeout(DEADLINE).expect("the commit");

    other.write();

    release.send(()).unwrap();
}

#[test]
fn test_a_commit_holds_up_no_other_site() {
    let (_directory, threads, public_threads) = private_threads();
    a_commit_holds_up_no_other_site(&threads);
    a_commit_holds_up_no_other_site(&public_threads);
    shutdown_storage_group(&threads);
    shutdown_storage_group(&public_threads);
}

/// No page sends `UpgradeVersion`, and it writes nothing: not beside a writer, and not later.
fn upgrade_version_writes_nothing(threads: &StorageThreads) {
    let database = Database::open(threads, site("first"));
    let txn = database.create_transaction();
    let (answered, done) = unbounded();
    database.put(txn, move || {
        let _ = answered.send(());
    });
    done.recv_timeout(DEADLINE).expect("the writer has begun");

    let upgrade = || {
        let (sender, receiver) = generic_channel::channel().unwrap();
        database.sync(SyncOperation::UpgradeVersion(
            sender,
            database.origin.clone(),
            "db".to_string(),
            txn,
            7,
        ));
        receiver
    };
    let version = || {
        let (sender, receiver) = generic_channel::channel().unwrap();
        database.sync(SyncOperation::Version(
            sender,
            database.origin.clone(),
            "db".to_string(),
        ));
        receiver
    };
    let soon = Duration::from_secs(3);
    assert_eq!(
        upgrade()
            .try_recv_timeout(soon)
            .ok()
            .expect("at once")
            .unwrap(),
        1
    );
    assert_eq!(
        version()
            .try_recv_timeout(soon)
            .ok()
            .expect("at once")
            .unwrap(),
        1
    );

    database
        .commit(txn)
        .recv_timeout(DEADLINE)
        .expect("a commit")
        .result
        .unwrap();
    database.finished(txn);
    assert_eq!(
        upgrade()
            .try_recv_timeout(soon)
            .ok()
            .expect("at once")
            .unwrap(),
        1
    );
    assert_eq!(
        version()
            .try_recv_timeout(soon)
            .ok()
            .expect("at once")
            .unwrap(),
        1
    );
}

#[test]
fn test_upgrade_version_writes_nothing() {
    let (_directory, threads, public_threads) = private_threads();
    upgrade_version_writes_nothing(&threads);
    upgrade_version_writes_nothing(&public_threads);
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
    let (callback, committed) = idb_callback();
    GenericSend::send(
        &threads,
        IndexedDBThreadMsg::Sync(SyncOperation::Commit(
            callback,
            origin(),
            "open".to_string(),
            transaction,
        )),
    )
    .unwrap();
    let answer: TxnCompleteMsg = committed.recv_timeout(ANSWER).expect("the upgrade");
    answer.result.unwrap();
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
    let answer: TxnCompleteMsg = committed.recv_timeout(ANSWER).expect("the upgrade");
    answer.result.unwrap();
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

/// #2955: a connection that closes after a request failed before it had a version moves nothing on,
/// and the next request for the same name is answered.
#[test]
fn test_a_close_after_an_opening_without_a_version_does_not_stop_the_database() {
    let (_directory, threads, public_threads) = private_threads();
    let map = bottle(&threads, StorageIdentifier::IndexedDB);
    let no_bottle = StorageProxyMap {
        bottle_id: -1,
        handle: map.handle.clone(),
    };

    let open = |id: Uuid, map: &StorageProxyMap| {
        let (callback, answers) = idb_callback();
        GenericSend::send(
            &threads,
            IndexedDBThreadMsg::Sync(SyncOperation::OpenDatabase(
                callback,
                storage_key(),
                "db".to_string(),
                // No version asked for: the request has none until the database is made.
                None,
                id,
                map.clone(),
            )),
        )
        .unwrap();
        answers.recv_timeout(ANSWER).expect("an answer to open")
    };

    let failed = Uuid::new_v4();
    let answer = open(failed, &no_bottle);
    assert!(
        matches!(answer, ConnectionMsg::DatabaseError { .. }),
        "{answer:?}"
    );
    GenericSend::send(
        &threads,
        IndexedDBThreadMsg::Sync(SyncOperation::CloseDatabase(
            origin(),
            failed,
            "db".to_string(),
        )),
    )
    .unwrap();

    let answer = open(Uuid::new_v4(), &map);
    assert!(
        matches!(answer, ConnectionMsg::Upgrade { .. }),
        "{answer:?}"
    );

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
