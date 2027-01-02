/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

mod engines;

use std::borrow::ToOwned;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use log::{debug, error, trace, warn};
use malloc_size_of::MallocSizeOf;
use malloc_size_of_derive::MallocSizeOf;
use profile_traits::generic_callback::GenericCallback;
use profile_traits::mem::{
    ProcessReports, ProfilerChan as MemProfilerChan, Report, ReportKind, perform_memory_report,
};
use profile_traits::path;
use rusqlite::Error as RusqliteError;
use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::generic_channel::{GenericReceiver, GenericSender, ReceiveError, TryReceiveError};
use servo_base::threadpool::ThreadPool;
use servo_url::origin::ImmutableOrigin;
use storage_traits::client_storage::{
    ClientStorageThreadHandle, ClientStorageThreadMessage, StorageProxyMap,
};
use storage_traits::indexeddb::{
    AsyncOperation, AsyncReadWriteOperation, BackendError, BackendResult, ConnectionMsg,
    DatabaseInfo, DbResult, IndexedDBIndex, IndexedDBObjectStore, IndexedDBThreadMsg,
    IndexedDBTxnMode, KeyPath, SyncOperation, TxnCompleteMsg,
};
use storage_traits::webstorage_thread::{WebStorageThreadMsg, WebStorageType};
use uuid::Uuid;

use crate::CLIENT_STORAGE_WAIT;
use crate::indexeddb::engines::{KvsEngine, KvsOperation, KvsTransaction, SqliteEngine, Writer};
use crate::quota::{Quota, site_of};
use crate::shared::is_sqlite_disk_full_error;

pub trait IndexedDBThreadFactory {
    fn new(
        mem_profiler_chan: MemProfilerChan,
        reporter_name: String,
        channel: (
            GenericSender<IndexedDBThreadMsg>,
            GenericReceiver<IndexedDBThreadMsg>,
        ),
        quota: Arc<Quota>,
        client_storage: ClientStorageThreadHandle,
        web_storage: GenericSender<WebStorageThreadMsg>,
    ) -> Self;
}

impl IndexedDBThreadFactory for GenericSender<IndexedDBThreadMsg> {
    fn new(
        mem_profiler_chan: MemProfilerChan,
        reporter_name: String,
        (chan, port): (
            GenericSender<IndexedDBThreadMsg>,
            GenericReceiver<IndexedDBThreadMsg>,
        ),
        quota: Arc<Quota>,
        client_storage: ClientStorageThreadHandle,
        web_storage: GenericSender<WebStorageThreadMsg>,
    ) -> GenericSender<IndexedDBThreadMsg> {
        let chan2 = chan.clone();

        let manager_sender = chan.clone();

        // A write that needs room waits on its own thread until this one has made it.
        let writers_sender = chan.clone();
        let writers_quota = Arc::downgrade(&quota);
        quota.set_room_maker(move || {
            writers_quota
                .upgrade()
                .is_some_and(|quota| ask_for_room(&writers_sender, &quota))
        });

        thread::Builder::new()
            .name("IndexedDBManager".to_owned())
            .spawn(move || {
                mem_profiler_chan.run_with_memory_reporting(
                    || {
                        IndexedDBManager::new(
                            port,
                            manager_sender,
                            quota,
                            client_storage,
                            web_storage,
                        )
                        .start()
                    },
                    reporter_name,
                    chan2,
                    IndexedDBThreadMsg::CollectMemoryReport,
                );
            })
            .expect("Thread spawning failed");

        chan
    }
}

/// Has the IndexedDB thread delete the sites that are chosen, and waits for it. `false` if it
/// cannot: it has left, or it waits for writes to end itself.
fn ask_for_room(indexeddb: &GenericSender<IndexedDBThreadMsg>, quota: &Quota) -> bool {
    let Some((sender, receiver)) = servo_base::generic_channel::channel() else {
        warn!("No room is made: no channel could be made");
        return false;
    };
    if indexeddb
        .send(IndexedDBThreadMsg::MakeRoom(sender))
        .is_err()
    {
        return false;
    }
    loop {
        match receiver.try_recv_timeout(Duration::from_millis(10)) {
            Ok(()) => return true,
            Err(TryReceiveError::Empty) if !quota.writes_awaited() => {},
            Err(_) => return false,
        }
    }
}

/// A key used to track databases.
#[derive(Clone, Debug, Eq, Hash, MallocSizeOf, PartialEq)]
pub struct IndexedDBDescription {
    pub origin: ImmutableOrigin,
    pub name: String,
}

#[derive(MallocSizeOf)]
struct TxnInfo {
    created_seq: u64,
    mode: IndexedDBTxnMode,
    scope: HashSet<String>,
    live: bool,
    /// The version that an upgrade transaction gives the database when it commits.
    new_version: Option<u64>,
    /// The numbers that the key generators reach with the puts of this transaction, by object
    /// store. A handle of the store that another transaction makes is told them before this one
    /// commits.
    generated: HashMap<String, i64>,
    /// The page is gone while its commit waits: the transaction ends once it has committed.
    abandoned: bool,
}

/// What is writing in a database. Commits and roll-backs run in the pool: the storage thread
/// serves every site and waits for none of their transactions.
enum WriteSlot {
    /// A transaction writes through the `Writer`.
    Writing(u64, Writer),
    /// The commit or the roll-back of a transaction is under way.
    Ending {
        txn: u64,
        /// Set by the pool when it is done, before anybody is told of it.
        ended: Arc<AtomicBool>,
        commits: bool,
        /// What the database held before the commit, for one held in memory, which cannot be
        /// read meanwhile.
        before: Option<Box<Snapshot>>,
    },
}

/// The version and the object stores of a database.
struct Snapshot {
    version: u64,
    object_stores: Vec<IndexedDBObjectStore>,
}

#[derive(MallocSizeOf)]
struct IndexedDBEnvironment<E: KvsEngine> {
    engine: E,
    manager_sender: GenericSender<IndexedDBThreadMsg>,
    transactions: FxHashMap<u64, KvsTransaction>,
    next_created_seq: u64,
    txn_info: FxHashMap<u64, TxnInfo>,
    queued_readwrite: VecDeque<u64>,
    queued_readonly: VecDeque<u64>,
    // Fast membership checks + de-dup for queued_*.
    queued_readwrite_set: FxHashSet<u64>,
    queued_readonly_set: FxHashSet<u64>,
    running_readwrite: Option<u64>,
    /// The readwrite or upgrade transaction that has begun to run, until its commit or
    /// roll-back is done. There is one at a time.
    #[ignore_malloc_size_of = "a connection of SQLite"]
    writer: Option<WriteSlot>,
    running_readonly: HashSet<u64>,
    handled_next_unhandled_request_id: FxHashMap<u64, u64>,
    handled_pending: FxHashMap<u64, HashSet<u64>>,
    pending_commit_callbacks: FxHashMap<u64, Vec<GenericCallback<TxnCompleteMsg>>>,
    pending_abort_callbacks: FxHashMap<u64, Vec<GenericCallback<TxnCompleteMsg>>>,
}

impl<E: KvsEngine> IndexedDBEnvironment<E> {
    fn new(
        engine: E,
        manager_sender: GenericSender<IndexedDBThreadMsg>,
    ) -> IndexedDBEnvironment<E> {
        IndexedDBEnvironment {
            engine,
            manager_sender,
            transactions: FxHashMap::default(),
            next_created_seq: 0,
            txn_info: FxHashMap::default(),
            queued_readwrite: VecDeque::new(),
            queued_readonly: VecDeque::new(),
            queued_readwrite_set: FxHashSet::default(),
            queued_readonly_set: FxHashSet::default(),
            running_readwrite: None,
            writer: None,
            running_readonly: HashSet::new(),
            handled_next_unhandled_request_id: FxHashMap::default(),
            handled_pending: FxHashMap::default(),
            pending_commit_callbacks: FxHashMap::default(),
            pending_abort_callbacks: FxHashMap::default(),
        }
    }

    fn register_transaction(&mut self, txn: u64, mode: IndexedDBTxnMode, scope: Vec<String>) {
        if self.txn_info.contains_key(&txn) {
            return;
        }
        let created_seq = self.next_created_seq;
        self.next_created_seq += 1;
        self.txn_info.insert(
            txn,
            TxnInfo {
                created_seq,
                mode: mode.clone(),
                scope: scope.into_iter().collect(),
                live: true,
                new_version: None,
                generated: HashMap::new(),
                abandoned: false,
            },
        );
        self.transactions
            .entry(txn)
            .or_insert_with(|| KvsTransaction {
                requests: VecDeque::new(),
                mode,
            });
    }

    fn scopes_overlap(a: &TxnInfo, b: &TxnInfo) -> bool {
        // From <https://w3c.github.io/IndexedDB/#upgrade-transaction-construct>
        // > An upgrade transaction is exclusive. The steps to open a database connection
        // > ensure that only one connection to the database is open when an upgrade
        // > transaction is live.
        //
        // This mean that versionupgrade transactions are always overlapping with others.
        // They are defined to contain all of the object stores in the database.
        if a.mode == IndexedDBTxnMode::Versionchange || b.mode == IndexedDBTxnMode::Versionchange {
            return true;
        }

        !a.scope.is_disjoint(&b.scope)
    }

    fn earlier_overlapping_live_exists<F>(&self, transaction: u64, predicate: F) -> bool
    where
        F: Fn(&TxnInfo) -> bool,
    {
        let Some(current) = self.txn_info.get(&transaction) else {
            return false;
        };

        let comes_before = |other_transaction: &TxnInfo| {
            other_transaction.live && other_transaction.created_seq < current.created_seq
        };

        self.txn_info.iter().any(|(other_transaction, other)| {
            *other_transaction != transaction &&
                comes_before(other) &&
                Self::scopes_overlap(current, other) &&
                predicate(other)
        })
    }

    fn can_start_by_spec(&self, txn: u64) -> bool {
        let Some(info) = self.txn_info.get(&txn) else {
            return false;
        };
        match info.mode {
            IndexedDBTxnMode::Readonly => !self.earlier_overlapping_live_exists(txn, |other| {
                other.mode != IndexedDBTxnMode::Readonly
            }),
            IndexedDBTxnMode::Readwrite | IndexedDBTxnMode::Versionchange => {
                !self.earlier_overlapping_live_exists(txn, |_other| true)
            },
        }
    }

    fn enqueue_txn(&mut self, txn: u64, mode: &IndexedDBTxnMode) {
        match mode {
            IndexedDBTxnMode::Readonly => {
                if self.queued_readonly_set.insert(txn) {
                    self.queued_readonly.push_back(txn);
                }
            },
            _ => {
                if self.queued_readwrite_set.insert(txn) {
                    self.queued_readwrite.push_back(txn);
                }
            },
        }
    }

    fn queue_operation(
        &mut self,
        store_name: &str,
        serial_number: u64,
        mode: IndexedDBTxnMode,
        operation: AsyncOperation,
    ) {
        if let AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
            key_generator_current_number: Some(number),
            ..
        }) = &operation &&
            let Some(info) = self.txn_info.get_mut(&serial_number)
        {
            let reached = info
                .generated
                .entry(store_name.to_owned())
                .or_insert(*number);
            *reached = (*reached).max(*number);
        }

        let mut enqueue_mode = None;
        match self.transactions.entry(serial_number) {
            Entry::Occupied(mut entry) => {
                let transaction = entry.get_mut();
                let transaction_mode = transaction.mode.clone();
                let was_empty = transaction.requests.is_empty();
                transaction.requests.push_back(KvsOperation {
                    operation,
                    store_name: String::from(store_name),
                });
                if was_empty {
                    // If the queue was empty and we just added work, we must enqueue the txn
                    // even if it is currently running a prior batch. The next batch will run
                    // after EngineTxnBatchComplete triggers scheduling again.
                    enqueue_mode = Some(transaction_mode);
                }
            },
            Entry::Vacant(entry) => {
                entry
                    .insert(KvsTransaction {
                        requests: VecDeque::new(),
                        mode: mode.clone(),
                    })
                    .requests
                    .push_back(KvsOperation {
                        operation,
                        store_name: String::from(store_name),
                    });
                enqueue_mode = Some(mode);
            },
        };
        if let Some(mode) = enqueue_mode {
            self.enqueue_txn(serial_number, &mode);
        }
    }

    /// <https://w3c.github.io/IndexedDB/#transaction-scheduling>
    fn schedule_transactions(&mut self, origin: ImmutableOrigin, db_name: &str) {
        let readonly_len = self.queued_readonly.len();
        for _ in 0..readonly_len {
            let Some(txn) = self.queued_readonly.pop_front() else {
                break;
            };

            self.queued_readonly_set.remove(&txn);

            let Some(transaction) = self.transactions.get(&txn) else {
                continue;
            };
            if self.running_readonly.contains(&txn) {
                if !transaction.requests.is_empty() && self.queued_readonly_set.insert(txn) {
                    self.queued_readonly.push_back(txn);
                }
                continue;
            }
            if transaction.requests.is_empty() {
                continue;
            }
            if !self.can_start_by_spec(txn) {
                if self.queued_readonly_set.insert(txn) {
                    self.queued_readonly.push_back(txn);
                }
                continue;
            }

            // Mark running and start async.
            // DO NOT clear here; clear on EngineTxnBatchComplete.
            self.running_readonly.insert(txn);
            self.start_transaction(origin.clone(), db_name.to_string(), txn, None);
        }

        // Start at most one readwrite txn.
        if self.running_readwrite.is_some() {
            return;
        }
        let readwrite_len = self.queued_readwrite.len();
        for _ in 0..readwrite_len {
            let Some(txn) = self.queued_readwrite.pop_front() else {
                break;
            };

            self.queued_readwrite_set.remove(&txn);

            let Some(transaction) = self.transactions.get(&txn) else {
                continue;
            };

            if self.running_readwrite == Some(txn) {
                if !transaction.requests.is_empty() && self.queued_readwrite_set.insert(txn) {
                    self.queued_readwrite.push_back(txn);
                }
                continue;
            }

            if transaction.requests.is_empty() {
                continue;
            }
            let another_writes = match &self.writer {
                Some(WriteSlot::Writing(owner, _)) => *owner != txn,
                Some(WriteSlot::Ending { .. }) => true,
                None => false,
            };
            if another_writes || !self.can_start_by_spec(txn) {
                if self.queued_readwrite_set.insert(txn) {
                    self.queued_readwrite.push_back(txn);
                }
                continue;
            }

            // Mark running and start async.
            // DO NOT clear here; clear on EngineTxnBatchComplete.
            self.running_readwrite = Some(txn);
            self.start_transaction(origin, db_name.to_string(), txn, None);
            return;
        }
    }

    // Executes all requests for a transaction (without committing)
    fn start_transaction(
        &mut self,
        origin: ImmutableOrigin,
        db_name: String,
        txn: u64,
        sender: Option<GenericSender<BackendResult<()>>>,
    ) {
        // https://w3c.github.io/IndexedDB/#transaction-lifetime
        // Take the current queued batch of requests for this txn.
        // If more requests arrive while the engine is running, they’ll be queued into
        // transaction.requests and scheduled in a later batch once we receive EngineTxnBatchComplete.
        let (mode, requests) = match self.transactions.get_mut(&txn) {
            Some(transaction) => {
                let mode = transaction.mode.clone();
                let requests = std::mem::take(&mut transaction.requests);
                (mode, requests)
            },
            None => {
                // If a manual starter is waiting, treat as "nothing to do".
                if let Some(sender) = sender {
                    let _ = sender.send(Ok(()));
                }
                return;
            },
        };

        if requests.is_empty() {
            if let Some(sender) = sender {
                let _ = sender.send(Ok(()));
            }
            // Important: if there was no work, do NOT send EngineTxnBatchComplete,
            // otherwise we can create a pointless reschedule loop.
            return;
        }

        let writer = (mode != IndexedDBTxnMode::Readonly).then(|| {
            match self
                .writer
                .get_or_insert_with(|| WriteSlot::Writing(txn, Writer::default()))
            {
                WriteSlot::Writing(_, writer) => writer.clone(),
                WriteSlot::Ending { .. } => unreachable!("nothing is scheduled beside an end"),
            }
        });
        let manager_sender = self.manager_sender.clone();
        self.engine.process_transaction(
            KvsTransaction { mode, requests },
            writer,
            Box::new(move || {
                // Notify the manager thread when the engine finishes so it can:
                // - clear running_readonly / running_readwrite
                // - re-run scheduling (maybe start next queued txn or next batch)
                if let Err(err) = manager_sender.send(IndexedDBThreadMsg::EngineTxnBatchComplete {
                    origin,
                    db_name,
                    txn,
                }) {
                    error!(
                        "Failed to send IndexedDBThreadMsg::EngineTxnBatchComplete: {:?}",
                        err
                    );
                    // TODO: Prevent backend/manager shutdown while a transaction batch is
                    // running so completion notification cannot be dropped in normal flow.
                }

                // We have a sender if the transaction is started manually, and they
                // probably want to know when it is finished.
                if let Some(sender) = sender {
                    let _ = sender.send(Ok(()));
                }
            }),
        );
    }

    fn mark_request_handled(&mut self, txn: u64, request_id: u64) {
        // The page may still be handling an error of a transaction that has finished:
        // nothing would remove what was noted for it.
        if !self.txn_info.contains_key(&txn) {
            return;
        }
        let current = self
            .handled_next_unhandled_request_id
            .get(&txn)
            .copied()
            .unwrap_or(0);
        if request_id == current {
            let mut next = current + 1;
            if let Some(pending) = self.handled_pending.get_mut(&txn) {
                while pending.remove(&next) {
                    next += 1;
                }
                if pending.is_empty() {
                    self.handled_pending.remove(&txn);
                }
            }
            self.handled_next_unhandled_request_id.insert(txn, next);
        } else if request_id > current {
            self.handled_pending
                .entry(txn)
                .or_default()
                .insert(request_id);
        }
    }

    fn can_notify_txn_maybe_commit(&self, txn: u64) -> bool {
        if self.running_readwrite == Some(txn) || self.running_readonly.contains(&txn) {
            return false;
        }
        // Avoid if the txn is still queued or has queued operations.
        if self.queued_readonly_set.contains(&txn) || self.queued_readwrite_set.contains(&txn) {
            return false;
        }
        match self.transactions.get(&txn) {
            Some(t) => t.requests.is_empty(),
            None => true,
        }
    }

    fn can_commit_now(&self, txn: u64) -> bool {
        // Not while its own end is under way, nor a new version beside the end of another.
        let waits_for_an_end = matches!(
            &self.writer,
            Some(WriteSlot::Ending { txn: ending, .. })
                if *ending == txn ||
                    self.txn_info.get(&txn).is_some_and(|info| info.new_version.is_some())
        );
        !waits_for_an_end && self.can_start_by_spec(txn) && self.can_notify_txn_maybe_commit(txn)
    }

    fn queue_pending_commit_callback(
        &mut self,
        txn: u64,
        callback: GenericCallback<TxnCompleteMsg>,
    ) {
        self.pending_commit_callbacks
            .entry(txn)
            .or_default()
            .push(callback);
    }

    fn take_pending_commit_callbacks(&mut self, txn: u64) -> Vec<GenericCallback<TxnCompleteMsg>> {
        self.pending_commit_callbacks
            .remove(&txn)
            .unwrap_or_default()
    }

    fn maybe_commit_candidates(&self) -> Vec<u64> {
        let mut candidates: Vec<(u64, u64)> = self
            .txn_info
            .iter()
            .filter_map(|(txn, info)| {
                if !info.live || !self.can_commit_now(*txn) {
                    return None;
                }
                Some((*txn, info.created_seq))
            })
            .collect();
        candidates.sort_by_key(|(_, created_seq)| *created_seq);
        candidates.into_iter().map(|(txn, _)| txn).collect()
    }

    /// Answers all that waits for this database and closes it, before its files are deleted.
    fn close_for_clearing(mut self, key: &IndexedDBDescription) {
        self.engine.wait_until_idle();
        let transactions: Vec<u64> = self.transactions.keys().copied().collect();
        for transaction in transactions {
            self.drop_transaction_requests(transaction);
        }
        let commits = std::mem::take(&mut self.pending_commit_callbacks);
        let aborts = std::mem::take(&mut self.pending_abort_callbacks);
        for (txn, callbacks) in commits.into_iter().chain(aborts) {
            for callback in callbacks {
                let _ = callback.send(TxnCompleteMsg {
                    origin: key.origin.clone(),
                    db_name: key.name.clone(),
                    txn,
                    result: Err(BackendError::Abort),
                });
            }
        }
    }

    /// Forget the requests of a transaction that has ended, and answer each one that has not
    /// run: a request that no engine will see still has a page waiting for it.
    fn drop_transaction_requests(&mut self, txn: u64) {
        let Some(transaction) = self.transactions.remove(&txn) else {
            return;
        };
        for request in transaction.requests {
            request.operation.notify_error(BackendError::Abort);
        }
    }

    fn finish_transaction(&mut self, origin: &ImmutableOrigin, db_name: &str, txn: u64) {
        if let Some(info) = self.txn_info.get_mut(&txn) {
            info.live = false;
        }
        self.roll_back(origin, db_name, txn);
        self.txn_info.remove(&txn);
        self.drop_transaction_requests(txn);
        self.queued_readonly.retain(|queued| *queued != txn);
        self.queued_readwrite.retain(|queued| *queued != txn);
        self.queued_readonly_set.remove(&txn);
        self.queued_readwrite_set.remove(&txn);
        if self.running_readwrite == Some(txn) {
            self.running_readwrite = None;
        }
        self.running_readonly.remove(&txn);
        self.handled_next_unhandled_request_id.remove(&txn);
        self.handled_pending.remove(&txn);
        self.pending_commit_callbacks.remove(&txn);
    }

    /// The writer of `txn`, if it writes: the caller ends it.
    fn take_writer(&mut self, txn: u64) -> Option<Writer> {
        match self
            .writer
            .take_if(|slot| matches!(slot, WriteSlot::Writing(owner, _) if *owner == txn))
        {
            Some(WriteSlot::Writing(_, writer)) => Some(writer),
            _ => None,
        }
    }

    /// Whether the commit of `txn` runs in the pool now.
    fn is_committing(&self, txn: u64) -> bool {
        matches!(
            &self.writer,
            Some(WriteSlot::Ending { txn: ending, ended, commits: true, .. })
                if *ending == txn && !ended.load(Ordering::Acquire)
        )
    }

    /// What the pool tells the storage thread when it has ended a writer: a batch complete, so
    /// that the database is scheduled again.
    fn report_end(
        &self,
        origin: ImmutableOrigin,
        db_name: String,
        txn: u64,
    ) -> (Arc<AtomicBool>, impl FnOnce() + Send + 'static) {
        let ended = Arc::new(AtomicBool::new(false));
        let manager_sender = self.manager_sender.clone();
        let flag = ended.clone();
        let report = move || {
            flag.store(true, Ordering::Release);
            if let Err(error) = manager_sender.send(IndexedDBThreadMsg::EngineTxnBatchComplete {
                origin,
                db_name,
                txn,
            }) {
                error!("Failed to report the end of an IndexedDB transaction: {error:?}");
            }
        };
        (ended, report)
    }

    /// Whether the pool still has the commit or the roll-back of `txn` to do.
    fn is_ending(&self, txn: u64) -> bool {
        matches!(
            &self.writer,
            Some(WriteSlot::Ending { txn: ending, ended, .. })
                if *ending == txn && !ended.load(Ordering::Acquire)
        )
    }

    /// Whether the files of the database are about to be free: an end is under way, or an abort
    /// waits for the batch of the writer, after which one follows. The thread hears of the end,
    /// so what waits for it is not forgotten.
    fn will_report_an_end(&self) -> bool {
        match &self.writer {
            Some(WriteSlot::Writing(owner, _)) => self.pending_abort_callbacks.contains_key(owner),
            Some(WriteSlot::Ending { .. }) => true,
            None => false,
        }
    }

    /// The transaction whose commit or roll-back the pool has done, once.
    fn writer_ended(&mut self) -> Option<u64> {
        match self.writer.take_if(
            |slot| matches!(slot, WriteSlot::Ending { ended, .. } if ended.load(Ordering::Acquire)),
        ) {
            Some(WriteSlot::Ending { txn, .. }) => Some(txn),
            _ => None,
        }
    }

    /// Takes back all that `txn` has written and not committed, the numbers of key generators
    /// among it.
    fn roll_back(&mut self, origin: &ImmutableOrigin, db_name: &str, txn: u64) {
        if let Some(writer) = self.take_writer(txn) {
            let (ended, report) = self.report_end(origin.clone(), db_name.to_owned(), txn);
            self.writer = Some(WriteSlot::Ending {
                txn,
                ended,
                commits: false,
                before: None,
            });
            self.engine.roll_back(writer, Box::new(report));
        }
        if let Some(info) = self.txn_info.get_mut(&txn) {
            info.new_version = None;
            info.generated.clear();
        }
    }

    /// <https://w3c.github.io/IndexedDB/#commit-a-transaction>
    ///
    /// `callbacks` are told the outcome: at once if there is nothing to write, and else by the
    /// pool, which is where the writing happens.
    fn commit_transaction(
        &mut self,
        origin: &ImmutableOrigin,
        db_name: &str,
        txn: u64,
        callbacks: Vec<GenericCallback<TxnCompleteMsg>>,
    ) {
        let version = self
            .txn_info
            .get_mut(&txn)
            .and_then(|info| info.new_version.take());
        let writer = self.take_writer(txn);
        let answer = {
            let origin = origin.clone();
            let db_name = db_name.to_owned();
            move |result: Result<(), BackendError>| {
                for callback in callbacks {
                    if callback
                        .send(TxnCompleteMsg {
                            origin: origin.clone(),
                            db_name: db_name.clone(),
                            txn,
                            result: result.clone(),
                        })
                        .is_err()
                    {
                        error!("Failed to send commit completion for db '{db_name}' txn {txn}.");
                    }
                }
            }
        };
        if writer.is_none() && version.is_none() {
            return answer(Ok(()));
        }
        let before = self
            .engine
            .is_held_in_memory()
            .then(|| self.snapshot())
            .flatten()
            .map(Box::new);
        let (ended, report) = self.report_end(origin.clone(), db_name.to_owned(), txn);
        self.writer = Some(WriteSlot::Ending {
            txn,
            ended,
            commits: true,
            before,
        });
        self.engine.commit(
            writer.unwrap_or_default(),
            version,
            Box::new(move |result| {
                report();
                answer(result);
            }),
        );
    }

    /// Read on the storage thread, which serves every site, before each commit of a database
    /// held in memory: so with the same few statements however many object stores there are.
    /// The numbers of key generators are the committed ones.
    fn snapshot(&self) -> Option<Snapshot> {
        let snapshot = || -> DbResult<Snapshot> {
            Ok(Snapshot {
                version: self.version().map_err(|error| error.to_string())?,
                object_stores: self
                    .engine
                    .all_object_stores()
                    .map_err(|error| format!("{error:?}"))?,
            })
        };
        snapshot()
            .inspect_err(|error| warn!("A database could not be read before a commit: {error}"))
            .ok()
    }

    /// What to answer reads with while the database cannot be read.
    fn before_the_commit(&self) -> Option<&Snapshot> {
        match &self.writer {
            Some(WriteSlot::Ending { ended, before, .. }) if !ended.load(Ordering::Acquire) => {
                before.as_deref()
            },
            _ => None,
        }
    }

    /// The page is done with `txn`: it has committed or aborted, or the page is going away.
    fn end_transaction(&mut self, origin: &ImmutableOrigin, db_name: &str, txn: u64) {
        // A page that goes away says so while its commit may still wait for requests to run, or
        // run itself.
        if (self.pending_commit_callbacks.contains_key(&txn) || self.is_committing(txn)) &&
            let Some(info) = self.txn_info.get_mut(&txn)
        {
            info.abandoned = true;
            return;
        }
        self.finish_transaction(origin, db_name, txn);
    }

    fn abort_transaction(&mut self, origin: &ImmutableOrigin, db_name: &str, txn: u64) {
        // https://w3c.github.io/IndexedDB/#abort-a-transaction
        self.roll_back(origin, db_name, txn);

        // Keep scheduling metadata until script reports TransactionFinished.
        // https://w3c.github.io/IndexedDB/#transaction-lifetime
        self.drop_transaction_requests(txn);
        self.queued_readonly.retain(|queued| *queued != txn);
        self.queued_readwrite.retain(|queued| *queued != txn);
        self.queued_readonly_set.remove(&txn);
        self.queued_readwrite_set.remove(&txn);
        if self.running_readwrite == Some(txn) {
            self.running_readwrite = None;
        }
        self.running_readonly.remove(&txn);
        self.handled_next_unhandled_request_id.remove(&txn);
        self.handled_pending.remove(&txn);
        self.pending_commit_callbacks.remove(&txn);
    }

    fn key_generator_current_number(&self, store_name: &str) -> DbResult<Option<i64>> {
        let committed = self
            .engine
            .key_generator_current_number(store_name)
            .map_err(|err| format!("{err:?}"))?;
        Ok(self.with_generated(store_name, committed))
    }

    /// The number of the key generator of a store, with what transactions have not committed.
    fn with_generated(&self, store_name: &str, committed: Option<i64>) -> Option<i64> {
        committed.map(|committed| {
            self.txn_info
                .values()
                .filter_map(|info| info.generated.get(store_name))
                .fold(committed, |number, reached| number.max(*reached))
        })
    }

    /// <https://w3c.github.io/IndexedDB/#key-generator-construct>
    fn object_store(&self, store_name: &str) -> DbResult<IndexedDBObjectStore> {
        if let Some(before) = self.before_the_commit() {
            let store = before
                .object_stores
                .iter()
                .find(|store| store.name == store_name)
                .ok_or_else(|| format!("No object store {store_name}"))?;
            let mut store = store.clone();
            store.key_generator_current_number =
                self.with_generated(store_name, store.key_generator_current_number);
            return Ok(store);
        }
        // A key generator has a current number.
        let key_generator_current_number = self.key_generator_current_number(store_name)?;
        Ok(IndexedDBObjectStore {
            key_path: self.key_path(store_name)?,
            has_key_generator: key_generator_current_number.is_some(),
            key_generator_current_number,
            indexes: self.indexes(store_name)?,
            name: store_name.to_string(),
        })
    }

    fn object_stores(&self) -> DbResult<Vec<(i64, IndexedDBObjectStore)>> {
        self.object_store_ids()?
            .into_iter()
            .map(|(id, store_name)| Ok((id, self.object_store(&store_name)?)))
            .collect()
    }

    fn key_path(&self, store_name: &str) -> DbResult<Option<KeyPath>> {
        self.engine
            .key_path(store_name)
            .map_err(|err| format!("{err:?}"))
    }

    fn object_store_names(&self) -> DbResult<Vec<String>> {
        if let Some(before) = self.before_the_commit() {
            return Ok(before
                .object_stores
                .iter()
                .map(|store| store.name.clone())
                .collect());
        }
        self.engine
            .object_store_names()
            .map_err(|err| format!("{err:?}"))
    }

    fn object_store_ids(&self) -> DbResult<Vec<(i64, String)>> {
        self.engine
            .object_store_ids()
            .map_err(|err| format!("{err:?}"))
    }

    fn indexes(&self, store_name: &str) -> DbResult<Vec<IndexedDBIndex>> {
        self.engine
            .indexes(store_name)
            .map_err(|err| format!("{err:?}"))
    }

    fn version(&self) -> Result<u64, E::Error> {
        match self.before_the_commit() {
            Some(before) => Ok(before.version),
            None => self.engine.version(),
        }
    }

    /// <https://w3c.github.io/IndexedDB/#abort-a-transaction>
    ///
    /// > When a transaction is aborted the implementation must undo (roll back) any changes that
    /// > were made to the database during that transaction.
    ///
    /// This only aborts the transaction if one was previously queued by adding an abort
    /// callback to [`Self::pending_abort_callbacks`]. The page is told once the roll-back is
    /// done: it may delete the database then, and an open file cannot be deleted everywhere.
    fn abort(&mut self, origin: &ImmutableOrigin, database_name: &str, transaction: u64) -> bool {
        let message = || TxnCompleteMsg {
            origin: origin.clone(),
            db_name: database_name.into(),
            txn: transaction,
            result: Err(BackendError::Abort),
        };

        let Some(abort_callbacks) = self.pending_abort_callbacks.remove(&transaction) else {
            return false;
        };
        if abort_callbacks.is_empty() {
            return false;
        }

        // The waiting requests are answered here, before the transaction is reported as
        // aborted: the standard has their errors first.
        let commit_callbacks = self.take_pending_commit_callbacks(transaction);
        self.abort_transaction(origin, database_name, transaction);
        let callbacks = commit_callbacks.into_iter().chain(abort_callbacks);

        if self.is_ending(transaction) {
            // `handle_writer_ended` comes here again.
            self.pending_abort_callbacks
                .insert(transaction, callbacks.collect());
        } else {
            for callback in callbacks {
                if callback.send(message()).is_err() {
                    error!(
                        "Failed to send deferred abort completion for \
                        database '{database_name}' transaction {transaction}.",
                    );
                }
            }
        }

        self.schedule_transactions(origin.clone(), database_name);
        true
    }
}

fn backend_error_from_sqlite_error(err: RusqliteError) -> BackendError {
    if is_sqlite_disk_full_error(&err) {
        BackendError::QuotaExceeded
    } else {
        BackendError::DbErr(format!("{err:?}"))
    }
}

/// Delete a database that is not open, and give the version that it had: 0 if there was none.
/// A database that cannot be read is deleted too, as one of version 0.
fn delete_stored_database(
    client_storage: &ClientStorageThreadHandle,
    bottle_id: i64,
    key: &IndexedDBDescription,
    pool: Arc<ThreadPool>,
) -> Result<u64, String> {
    // Client storage says where a database is, and whether it made it just now.
    let (path, created) = client_storage
        .create_database(bottle_id, key.name.clone())
        .try_recv_timeout(CLIENT_STORAGE_WAIT)
        .map_err(|_| "Failed to communicate with client storage".to_string())?
        .map_err(|error| format!("Client storage error: {error:?}"))?;
    let version = if created {
        0
    } else {
        // The engine is gone at the end of the statement, before its directory is deleted.
        SqliteEngine::new(path, false, key, pool)
            .and_then(|engine| engine.version())
            .unwrap_or_else(|error| {
                warn!("Deleting a database that cannot be read: {error}");
                0
            })
    };
    client_storage
        .delete_database(bottle_id, key.name.clone())
        .try_recv_timeout(CLIENT_STORAGE_WAIT)
        .map_err(|_| "Failed to communicate with client storage".to_string())?
        .map_err(|error| format!("Client storage error: {error:?}"))?;
    Ok(version)
}

/// Has client storage delete every database of the `sites`, and waits for it. With `evicting`,
/// that is to make room.
/// Gives the sites of which nothing is left, or `None` if client storage could not be asked.
fn delete_databases_of_sites(
    client_storage: &ClientStorageThreadHandle,
    sites: Vec<String>,
    evicting: bool,
) -> Option<Vec<String>> {
    let Some((sender, receiver)) = servo_base::generic_channel::channel() else {
        warn!("Databases are not deleted: no channel could be made");
        return None;
    };
    let message = ClientStorageThreadMessage::DeleteDatabasesOfSites {
        sites,
        evicting,
        sender,
    };
    client_storage.send(message).ok()?;
    receiver.try_recv_timeout(CLIENT_STORAGE_WAIT).ok()
}

/// <https://w3c.github.io/IndexedDB/#request-open-request>
/// Used here to implement the
/// <https://w3c.github.io/IndexedDB/#connection-queue>
#[derive(MallocSizeOf)]
enum OpenRequest {
    Open {
        /// The callback used to send a result to script.
        sender: GenericCallback<ConnectionMsg>,

        /// The name of the database.
        db_name: String,

        /// Optionnaly, a requested db version.
        /// Note: when the open algorithm starts, this will be mutated and set to something as per the algo.
        version: Option<u64>,

        /// <https://w3c.github.io/IndexedDB/#request-processed-flag>
        processed: bool,

        /// Optionally, a version pending upgrade.
        pending_upgrade: Option<VersionUpgrade>,

        /// This request is pending on these connections to close.
        pending_close: HashSet<Uuid>,

        /// This request is pending on these connections to fire a versionchange event.
        /// Note: This starts as equal to `pending_close`, but when all events have fired,
        /// not all connections need to have closed, in which case the `blocked` event
        /// is fired on this request.
        pending_versionchange: HashSet<Uuid>,

        id: Uuid,

        /// <https://storage.spec.whatwg.org/#storage-proxy-map>
        proxy_map: StorageProxyMap,
    },
    Delete {
        /// The callback used to send a result to script.
        sender: GenericCallback<BackendResult<u64>>,

        _origin: ImmutableOrigin,

        /// The name of the database.
        /// Note: will be used when the full spec is implemented.
        db_name: String,

        /// <https://w3c.github.io/IndexedDB/#request-processed-flag>
        processed: bool,

        id: Uuid,

        /// <https://storage.spec.whatwg.org/#storage-proxy-map>
        proxy_map: StorageProxyMap,
    },
}

impl OpenRequest {
    fn get_id(&self) -> Uuid {
        let id = match self {
            OpenRequest::Open {
                sender: _,
                db_name: _,
                version: _,
                processed: _,
                pending_upgrade: _,
                pending_close: _,
                pending_versionchange: _,
                id,
                proxy_map: _,
            } => id,
            OpenRequest::Delete {
                sender: _,
                _origin: _,
                db_name: _,
                processed: _,
                proxy_map: _,
                id,
            } => id,
        };
        *id
    }

    fn is_open(&self) -> bool {
        match self {
            OpenRequest::Open {
                sender: _,
                db_name: _,
                version: _,
                processed: _,
                pending_upgrade: _,
                pending_close: _,
                pending_versionchange: _,
                id: _,
                proxy_map: _,
            } => true,
            OpenRequest::Delete {
                sender: _,
                _origin: _,
                db_name: _,
                processed: _,
                proxy_map: _,
                id: _,
            } => false,
        }
    }

    /// An open request remains pending until it has been processed,
    /// and while waiting on upgrade completion or other connections.
    fn is_pending(&self) -> bool {
        match self {
            OpenRequest::Open {
                sender: _,
                db_name: _,
                version: _,
                processed,
                pending_upgrade,
                pending_close,
                pending_versionchange,
                id: _,
                proxy_map: _,
            } => {
                !processed ||
                    pending_upgrade.is_some() ||
                    !pending_close.is_empty() ||
                    !pending_versionchange.is_empty()
            },
            OpenRequest::Delete {
                sender: _,
                _origin: _,
                db_name: _,
                processed,
                id: _,
                proxy_map: _,
            } => !processed,
        }
    }

    /// Abort the open request, optionally returning the upgrade to revert,
    /// and the storage bottle of the database.
    fn abort(&mut self) -> Option<(VersionUpgrade, StorageProxyMap)> {
        match self {
            OpenRequest::Open {
                sender,
                db_name,
                version: _,
                processed: _,
                pending_close: _,
                pending_versionchange: _,
                pending_upgrade,
                id,
                proxy_map,
            } => {
                if sender
                    .send(ConnectionMsg::AbortError {
                        name: db_name.clone(),
                        id: *id,
                    })
                    .is_err()
                {
                    error!("Failed to send ConnectionMsg::Connection to script.");
                };
                pending_upgrade
                    .take()
                    .map(|upgrade| (upgrade, proxy_map.clone()))
            },
            OpenRequest::Delete {
                sender,
                _origin: _,
                db_name: _,
                processed: _,
                id: _,
                proxy_map: _,
            } => {
                if sender.send(Err(BackendError::DbNotFound)).is_err() {
                    error!("Failed to send result of database delete to script.");
                };
                None
            },
        }
    }
}

#[derive(MallocSizeOf)]
struct VersionUpgrade {
    old: u64,
    new: u64,
    transaction: u64,
}

/// <https://w3c.github.io/IndexedDB/#connection>
#[derive(MallocSizeOf)]
struct Connection {
    /// <https://w3c.github.io/IndexedDB/#connection-close-pending-flag>
    close_pending: bool,

    /// The callback used to send a result to script.
    sender: GenericCallback<ConnectionMsg>,
}

struct IndexedDBManager {
    port: GenericReceiver<IndexedDBThreadMsg>,
    manager_sender: GenericSender<IndexedDBThreadMsg>,
    databases: HashMap<IndexedDBDescription, IndexedDBEnvironment<SqliteEngine>>,
    thread_pool: Arc<ThreadPool>,

    /// What each site may keep.
    quota: Arc<Quota>,

    /// The client storage thread of the same group, as the first process reaches it: a handle
    /// that came with a page's request speaks for the page.
    client_storage: ClientStorageThreadHandle,

    /// The web storage thread of the same group.
    web_storage: GenericSender<WebStorageThreadMsg>,

    /// A global counter to produce unique transaction ids.
    /// TODO: remove once db connections lifecyle is managed.
    /// A global counter is only necessary because of how deleting a db currently
    /// does not wait for connection to close and transactions to finish.
    serial_number_counter: u64,

    /// <https://w3c.github.io/IndexedDB/#connection-queue>
    connection_queues: HashMap<IndexedDBDescription, VecDeque<OpenRequest>>,

    /// <https://w3c.github.io/IndexedDB/#connection>
    connections: HashMap<IndexedDBDescription, HashMap<Uuid, Connection>>,
}

impl IndexedDBManager {
    fn new(
        port: GenericReceiver<IndexedDBThreadMsg>,
        manager_sender: GenericSender<IndexedDBThreadMsg>,
        quota: Arc<Quota>,
        client_storage: ClientStorageThreadHandle,
        web_storage: GenericSender<WebStorageThreadMsg>,
    ) -> IndexedDBManager {
        debug!("New indexedDBManager");

        IndexedDBManager {
            port,
            manager_sender,
            databases: HashMap::new(),
            thread_pool: ThreadPool::global(),
            quota,
            client_storage,
            web_storage,
            serial_number_counter: 0,
            connection_queues: Default::default(),
            connections: Default::default(),
        }
    }
}

impl IndexedDBManager {
    fn start(&mut self) {
        loop {
            // FIXME:(arihant2math) No message *most likely* means that
            // the ipc sender has been dropped, so we break the look
            let message = match self.port.recv() {
                Ok(msg) => msg,
                Err(ReceiveError::Disconnected) => {
                    break;
                },
                Err(e) => {
                    warn!("Error in IndexedDB thread: {e:?}");
                    continue;
                },
            };
            trace!("got message: {:?}", message);
            match message {
                IndexedDBThreadMsg::EndPrivateSession => {
                    self.connection_queues.clear();
                    self.connections.clear();
                    self.databases.clear();
                },
                IndexedDBThreadMsg::MakeRoom(sender) => {
                    self.evict_doomed();
                    let _ = sender.send(());
                },
                IndexedDBThreadMsg::ClearDataForSites {
                    sites,
                    client_storage,
                    sender,
                } => {
                    self.clear_data_for_sites(sites, client_storage);
                    let _ = sender.send(());
                },
                IndexedDBThreadMsg::Sync(SyncOperation::Exit(sender)) => {
                    let _ = sender.send(());
                    break;
                },
                IndexedDBThreadMsg::Sync(operation) => {
                    self.handle_sync_operation(operation);
                },
                IndexedDBThreadMsg::Async(
                    origin,
                    db_name,
                    store_name,
                    txn,
                    _request_id,
                    mode,
                    operation,
                ) => {
                    if let Some(db) = self.get_database_mut(origin.clone(), db_name.clone()) {
                        // Queues an operation for a transaction without starting it
                        db.queue_operation(&store_name, txn, mode, operation);
                        db.schedule_transactions(origin, &db_name);
                    } else {
                        operation.notify_error(BackendError::DbNotFound);
                    }
                },
                IndexedDBThreadMsg::EngineTxnBatchComplete {
                    origin,
                    db_name,
                    txn,
                } => {
                    // The pool reports the end of a writer in the same way.
                    if self.handle_writer_ended(&origin, &db_name, txn) {
                        self.note_sites_in_use();
                        continue;
                    }
                    let should_notify = self
                        .get_database_mut(origin.clone(), db_name.clone())
                        .is_some_and(|db| {
                            // Decide which running flag to clear based on txn mode.
                            let mode = db.transactions.get(&txn).map(|t| t.mode.clone());

                            match mode {
                                Some(IndexedDBTxnMode::Readonly) => {
                                    db.running_readonly.remove(&txn);
                                },
                                Some(_) if db.running_readwrite == Some(txn) => {
                                    db.running_readwrite = None;
                                },
                                Some(_) => {},
                                None => {
                                    // txn might have been aborted/removed; nothing to clear
                                },
                            }

                            if db.abort(&origin, &db_name, txn) {
                                return false;
                            }

                            // If more requests were queued while this batch was running,
                            // schedule again now.
                            db.schedule_transactions(origin.clone(), &db_name);
                            db.can_notify_txn_maybe_commit(txn)
                        });

                    if should_notify {
                        self.handle_sync_operation(SyncOperation::TxnMaybeCommit {
                            origin,
                            db_name,
                            txn,
                        });
                    }
                },
                IndexedDBThreadMsg::CollectMemoryReport(sender) => {
                    let reports = self.collect_memory_reports();
                    sender.send(ProcessReports::new(reports));
                },
                IndexedDBThreadMsg::AsyncSchemaOperation {
                    origin,
                    database_name,
                    store_name,
                    operation,
                    transaction_serial_number,
                } => {
                    if let Some(database) =
                        self.get_database_mut(origin.clone(), database_name.clone())
                    {
                        // Queues an operation for a transaction without starting it
                        database.queue_operation(
                            &store_name,
                            transaction_serial_number,
                            IndexedDBTxnMode::Versionchange,
                            AsyncOperation::Schema(operation),
                        );
                        database.schedule_transactions(origin, &database_name);
                    } else {
                        operation.notify_error(BackendError::DbNotFound);
                    }
                },
            }
            self.note_sites_in_use();
        }
    }

    /// Goes on with a database whose commit or roll-back the pool has done, if it has. True if
    /// that was of `reported`: then there is no batch of it to note.
    fn handle_writer_ended(
        &mut self,
        origin: &ImmutableOrigin,
        db_name: &str,
        reported: u64,
    ) -> bool {
        let Some(db) = self.get_database_mut(origin.clone(), db_name.to_owned()) else {
            return false;
        };
        let Some(txn) = db.writer_ended() else {
            return false;
        };
        // An abort that came while the commit ran.
        db.abort(origin, db_name, txn);
        if db.txn_info.get(&txn).is_some_and(|info| info.abandoned) {
            db.finish_transaction(origin, db_name, txn);
        }
        db.schedule_transactions(origin.clone(), db_name);
        for candidate in db.maybe_commit_candidates() {
            if candidate != txn {
                self.handle_txn_maybe_commit(origin.clone(), db_name.to_owned(), candidate);
            }
        }
        // A request to delete the database may have waited for this end.
        let key = IndexedDBDescription {
            origin: origin.clone(),
            name: db_name.to_owned(),
        };
        if self
            .connection_queues
            .get(&key)
            .and_then(|queue| queue.front())
            .is_some_and(|request| !request.is_open())
        {
            self.advance_connection_queue(key);
        }
        txn == reported
    }

    fn dispatch_txn_maybe_commit(&self, origin: ImmutableOrigin, db_name: String, txn: u64) {
        let key = IndexedDBDescription {
            origin,
            name: db_name.clone(),
        };
        let Some(connections) = self.connections.get(&key) else {
            return;
        };
        for connection in connections.values() {
            if connection.close_pending {
                continue;
            }
            let _ = connection.sender.send(ConnectionMsg::TxnMaybeCommit {
                db_name: db_name.clone(),
                txn,
            });
        }
    }

    fn handle_txn_maybe_commit(&mut self, origin: ImmutableOrigin, db_name: String, txn: u64) {
        let key = IndexedDBDescription {
            origin: origin.clone(),
            name: db_name.clone(),
        };
        // A list and no call to itself: a page that is left can have thousands of abandoned
        // transactions, each of which waits for the one before it.
        let mut waiting = VecDeque::from([txn]);
        while let Some(txn) = waiting.pop_front() {
            let Some(db) = self.databases.get_mut(&key) else {
                return;
            };
            if !db.can_commit_now(txn) {
                continue;
            }
            let callbacks = db.take_pending_commit_callbacks(txn);

            if callbacks.is_empty() {
                self.dispatch_txn_maybe_commit(origin.clone(), db_name.clone(), txn);
                continue;
            }

            db.commit_transaction(&origin, &db_name, txn, callbacks);
            // A transaction that wrote goes on in `handle_writer_ended`. One that had nothing
            // to write has committed here: end it if its page is gone and will not.
            let ended =
                !db.is_committing(txn) && db.txn_info.get(&txn).is_some_and(|info| info.abandoned);
            if ended {
                db.finish_transaction(&origin, &db_name, txn);
            }
            db.schedule_transactions(origin.clone(), &db_name);
            // An abandoned transaction has ended here, so no TransactionFinished will come for
            // those whose commit waited for it. The new list holds all that is left of the old
            // one, and takes its place.
            if ended {
                waiting = db.maybe_commit_candidates().into();
            }
        }
    }

    /// Handle when an upgrade transaction finishes in script.
    fn handle_upgrade_transaction_finished(
        &mut self,
        name: String,
        origin: ImmutableOrigin,
        txn: u64,
        committed: bool,
    ) {
        let key = IndexedDBDescription {
            name: name.clone(),
            origin: origin.clone(),
        };

        if committed {
            // Nothing is here if the data was cleared meanwhile.
            let Some(queue) = self.connection_queues.get_mut(&key) else {
                return;
            };
            let Some(front) = queue.front() else {
                return;
            };
            let OpenRequest::Open {
                pending_upgrade: Some(pending_upgrade),
                ..
            } = front
            else {
                return;
            };
            if pending_upgrade.transaction != txn {
                return;
            }

            let Some(open_request) = queue.pop_front() else {
                return;
            };
            let OpenRequest::Open {
                sender,
                db_name,
                version: _,
                processed: _,
                pending_upgrade: Some(pending_upgrade),
                pending_close: _,
                pending_versionchange: _,
                id,
                proxy_map: _,
            } = open_request
            else {
                return;
            };
            let VersionUpgrade { new, .. } = pending_upgrade;
            let object_store_names = self
                .databases
                .get(&key)
                .and_then(|db| db.object_store_names().ok())
                .unwrap_or_default();
            if sender
                .send(ConnectionMsg::Connection {
                    id,
                    name: db_name,
                    version: new,
                    upgraded: true,
                    object_store_names,
                })
                .is_err()
            {
                error!("Failed to send ConnectionMsg::Connection to script.");
            };

            self.advance_connection_queue(key);
            return;
        }

        let request_id = {
            let Some(queue) = self.connection_queues.get_mut(&key) else {
                return;
            };
            let Some(front) = queue.front() else {
                return;
            };
            let OpenRequest::Open {
                pending_upgrade: Some(pending_upgrade),
                id,
                ..
            } = front
            else {
                return;
            };
            if pending_upgrade.transaction != txn {
                return;
            }
            *id
        };

        self.abort_pending_upgrade(name, request_id, origin);
    }

    /// Run the next open request in the queue.
    fn advance_connection_queue(&mut self, key: IndexedDBDescription) {
        loop {
            let is_open = {
                let Some(queue) = self.connection_queues.get_mut(&key) else {
                    return;
                };
                if queue.is_empty() {
                    return;
                }
                queue.front().expect("Queue is not empty.").is_open()
            };

            if is_open {
                self.open_database(key.clone());
            } else {
                self.delete_database(key.clone());
            }

            let was_pruned = self.maybe_remove_front_from_queue(&key);

            if !was_pruned {
                // Note: requests to delete a database are, at this point in the implementation,
                // done in one step; so we can continue on to the next request.
                // Request to open a connection consists of multiple async steps, so we must break if
                // it is still pending.
                break;
            }
        }
    }

    /// Remove the record at the front if it is not pending.
    fn maybe_remove_front_from_queue(&mut self, key: &IndexedDBDescription) -> bool {
        let (is_empty, was_pruned) = {
            let Some(queue) = self.connection_queues.get_mut(key) else {
                debug_assert!(false, "A connection queue should exist.");
                return false;
            };
            let mut pruned = false;
            let front_is_pending = queue.front().map(|record| record.is_pending());
            if let Some(is_pending) = front_is_pending &&
                !is_pending
            {
                queue.pop_front().expect("Queue has a non-pending item.");
                pruned = true
            }
            (queue.is_empty(), pruned)
        };
        if is_empty {
            self.connection_queues.remove(key);
        }
        was_pruned
    }

    fn remove_connection(&mut self, key: &IndexedDBDescription, id: &Uuid) {
        let is_empty = {
            let Some(connections) = self.connections.get_mut(key) else {
                return debug!("Connection already removed.");
            };
            connections.remove(id);
            connections.is_empty()
        };

        if is_empty {
            self.connections.remove(key);
        }
    }

    /// Revert the backing database state after aborting an upgrade transaction.
    ///
    /// <https://w3c.github.io/IndexedDB/#abort-an-upgrade-transaction>
    /// IndexedDB §5.8 step 3 restores the previous version, or `0` if the database
    /// was newly created. Step 4 restores the previous object store set, or the
    /// empty set if the database was newly created. Servo eagerly creates the
    /// backing database with version `0` and no stores during open, so aborting
    /// that first upgrade must roll back to the pre-creation state by deleting the
    /// placeholder backing store entirely.
    ///
    /// Related: <https://github.com/servo/servo/pull/42998>
    fn revert_aborted_upgrade(
        &mut self,
        key: &IndexedDBDescription,
        upgrade: &VersionUpgrade,
        proxy_map: &StorageProxyMap,
    ) {
        if upgrade.old == 0 {
            if let Some(db) = self.databases.remove(key) {
                // Note: ensure db is dropped before deleting directory,
                // to get around windows file locks.
                drop(db);
                let response = self
                    .client_storage
                    .delete_database(proxy_map.bottle_id, key.name.clone())
                    .try_recv_timeout(CLIENT_STORAGE_WAIT);
                match response {
                    Err(_) => error!("Failed to communicate with client storage."),
                    Ok(Err(_)) => error!("Failed to delete database {:?}", key.name),
                    Ok(Ok(_)) => {},
                }
            }
            return;
        }

        // Steps 3 and 4: the version and the object stores are again what they were, because
        // the upgrade never committed.
        let Some(db) = self.databases.get_mut(key) else {
            return debug_assert!(false, "Db should have been created");
        };
        db.finish_transaction(&key.origin, &key.name, upgrade.transaction);
    }

    /// Aborting the current upgrade for an origin.
    /// <https://w3c.github.io/IndexedDB/#abort-an-upgrade-transaction>
    fn abort_pending_upgrade(&mut self, name: String, id: Uuid, origin: ImmutableOrigin) {
        let key = IndexedDBDescription { name, origin };
        let upgrade = {
            let Some(queue) = self.connection_queues.get_mut(&key) else {
                return debug_assert!(
                    false,
                    "There should be a connection queue for the aborted upgrade."
                );
            };
            let Some(mut open_request) = queue.pop_front() else {
                return debug_assert!(false, "There should be an open request to upgrade.");
            };
            if open_request.get_id() != id {
                return debug_assert!(
                    false,
                    "Open request to abort should be at the head of the queue."
                );
            }
            open_request.abort()
        };
        if let Some((upgrade, proxy_map)) = upgrade {
            self.revert_aborted_upgrade(&key, &upgrade, &proxy_map);
        }

        self.remove_connection(&key, &id);

        self.advance_connection_queue(key);
    }

    /// Aborting all upgrades for an origin
    // https://w3c.github.io/IndexedDB/#abort-an-upgrade-transaction
    /// Note: this only reverts the version at this point.
    fn abort_pending_upgrades(
        &mut self,
        pending_upgrades: HashMap<String, HashSet<Uuid>>,
        origin: ImmutableOrigin,
    ) {
        for (name, ids) in pending_upgrades.into_iter() {
            let mut upgrade_to_revert = None;
            let key = IndexedDBDescription {
                name: name.clone(),
                origin: origin.clone(),
            };
            for id in ids.iter() {
                self.remove_connection(&key, id);
            }
            let (front_removed, queue_has_remaining) = {
                let Some(queue) = self.connection_queues.get_mut(&key) else {
                    continue;
                };
                let front_removed = queue
                    .front()
                    .is_some_and(|open_request| ids.contains(&open_request.get_id()));
                queue.retain_mut(|open_request| {
                    if ids.contains(&open_request.get_id()) {
                        let upgrade = open_request.abort();
                        if upgrade_to_revert.is_none() &&
                            let Some(upgrade) = upgrade
                        {
                            upgrade_to_revert = Some(upgrade);
                        }
                        false
                    } else {
                        true
                    }
                });
                let is_empty = queue.is_empty();
                if is_empty {
                    self.connection_queues.remove(&key);
                }
                (front_removed, !is_empty)
            };
            if let Some((upgrade, proxy_map)) = upgrade_to_revert {
                self.revert_aborted_upgrade(&key, &upgrade, &proxy_map);
            }
            if front_removed && queue_has_remaining {
                self.advance_connection_queue(key);
            }
        }
    }

    /// <https://w3c.github.io/IndexedDB/#open-a-database-connection>
    fn open_a_database_connection(
        &mut self,
        sender: GenericCallback<ConnectionMsg>,
        origin: ImmutableOrigin,
        db_name: String,
        version: Option<u64>,
        id: Uuid,
        proxy_map: StorageProxyMap,
    ) {
        let key = IndexedDBDescription {
            name: db_name.clone(),
            origin,
        };
        let open_request = OpenRequest::Open {
            sender,
            db_name,
            version,
            processed: false,
            pending_close: Default::default(),
            pending_versionchange: Default::default(),
            pending_upgrade: None,
            id,
            proxy_map,
        };
        let should_continue = {
            // Step 1: Let queue be the connection queue for storageKey and name.
            let queue = self.connection_queues.entry(key.clone()).or_default();

            // Step 2: Add request to queue.
            queue.push_back(open_request);
            queue.len() == 1
        };

        // Step 3: Wait until all previous requests in queue have been processed.
        if should_continue {
            self.open_database(key.clone());
            self.maybe_remove_front_from_queue(&key);
        }
    }

    fn get_database(
        &self,
        origin: ImmutableOrigin,
        db_name: String,
    ) -> Option<&IndexedDBEnvironment<SqliteEngine>> {
        let idb_description = IndexedDBDescription {
            origin,
            name: db_name,
        };

        self.databases.get(&idb_description)
    }

    fn get_database_mut(
        &mut self,
        origin: ImmutableOrigin,
        db_name: String,
    ) -> Option<&mut IndexedDBEnvironment<SqliteEngine>> {
        let idb_description = IndexedDBDescription {
            origin,
            name: db_name,
        };

        self.databases.get_mut(&idb_description)
    }

    /// <https://w3c.github.io/IndexedDB/#upgrade-a-database>
    /// To upgrade a database with connection (a connection),
    /// a new version, and a request, run these steps:
    fn upgrade_database(&mut self, key: IndexedDBDescription, new_version: u64) {
        let Some(queue) = self.connection_queues.get_mut(&key) else {
            return debug_assert!(false, "A connection queue should exist.");
        };
        let Some(open_request) = queue.front_mut() else {
            return debug_assert!(false, "An open request should be in the queue.");
        };
        let OpenRequest::Open {
            sender,
            db_name,
            version: _,
            processed,
            id,
            pending_close: _,
            pending_versionchange: _,
            pending_upgrade,
            proxy_map: _,
        } = open_request
        else {
            return;
        };

        // Step 1: Let db be connection’s database.
        let db = self
            .databases
            .get_mut(&key)
            .expect("Db should have been opened.");

        // What the steps below read is read first: a damaged database fails the open request
        // and starts no transaction.
        let stored = db.object_store_names().and_then(|scope| {
            let old_version = db.version().map_err(|err| format!("{err:?}"))?;
            let object_stores = db.object_stores()?;
            Ok((scope, old_version, object_stores))
        });

        // Step 2: Let transaction be a new upgrade transaction with connection used as connection.
        let transaction = self.serial_number_counter;
        self.serial_number_counter += 1;

        // Step 3: Set transaction’s scope to connection’s object store set.
        // Step 7: Let old version be db’s version.
        // The stores are read only to fail here for a damaged database.
        let (scope, old_version, _) = match stored {
            Ok(stored) => stored,
            Err(error) => {
                *processed = true;
                let id = *id;
                if let Err(error) = sender.send(ConnectionMsg::DatabaseError {
                    id,
                    name: db_name.clone(),
                    error: BackendError::DbErr(error),
                }) {
                    debug!("Script exit during indexeddb database open {error:?}");
                }
                self.remove_connection(&key, &id);
                return;
            },
        };

        // Step 4: Set db’s upgrade transaction to transaction.
        // Backend tracks the active upgrade transaction in `pending_upgrade` below.
        db.register_transaction(transaction, IndexedDBTxnMode::Versionchange, scope.clone());

        // Step 8: Set db’s version to version. This change is considered part of the
        // transaction, so it is written when the transaction commits.
        if let Some(info) = db.txn_info.get_mut(&transaction) {
            info.new_version = Some(new_version);
        }

        // Step 5: Set transaction’s state to inactive.
        // Step 6: Start transaction.
        // Backend transactions are started by the scheduler when requests are queued;
        // newly created upgrade transactions are therefore initially inactive.

        // Step 9: Set request’s processed flag to true.
        *processed = true;
        let _ = pending_upgrade.insert(VersionUpgrade {
            old: old_version,
            new: new_version,
            transaction,
        });

        // Step 10: Queue a database task to run these steps.
        if sender
            .send(ConnectionMsg::Upgrade {
                id: *id,
                name: db_name.clone(),
                version: new_version,
                old_version,
                transaction,
                object_store_names: scope,
            })
            .is_err()
        {
            error!("Couldn't queue task for indexeddb upgrade event.");
        }

        // Step 11: Wait for transaction to finish.
        // Queue progression remains blocked while `pending_upgrade` is set.
    }

    /// <https://w3c.github.io/IndexedDB/#open-a-database-connection>
    fn handle_version_change_done(
        &mut self,
        name: String,
        from_id: Uuid,
        old_version: u64,
        origin: ImmutableOrigin,
    ) {
        let key = IndexedDBDescription {
            name: name.clone(),
            origin,
        };
        let (can_upgrade, version) = {
            // Nothing is here if the data was cleared meanwhile.
            let Some(queue) = self.connection_queues.get_mut(&key) else {
                return;
            };
            let Some(open_request) = queue.front_mut() else {
                return;
            };
            let OpenRequest::Open {
                sender,
                db_name: _,
                version,
                id,
                pending_upgrade: _,
                processed: _,
                pending_versionchange,
                pending_close,
                proxy_map: _,
            } = open_request
            else {
                return debug_assert!(
                    false,
                    "An request to open a connection should be in the queue."
                );
            };
            // The event may have been that of a connection to data that was cleared.
            if !pending_versionchange.remove(&from_id) {
                return;
            }

            // Step 10.3: Wait for all of the events to be fired.
            if !pending_versionchange.is_empty() {
                return;
            }

            let Some(version) = *version else {
                return debug_assert!(
                    false,
                    "An upgrade version should have been determined by now."
                );
            };

            // Step 10.4: If any of the connections in openConnections are still not closed,
            // queue a database task to fire a version change event named blocked
            // at request with db’s version and version.
            if !pending_close.is_empty() &&
                sender
                    .send(ConnectionMsg::Blocked {
                        name,
                        id: *id,
                        version,
                        old_version,
                    })
                    .is_err()
            {
                return debug!("Script exit during indexeddb database open");
            }

            (pending_close.is_empty(), version)
        };

        // Step 10.5: Wait until all connections in openConnections are closed.
        // Note: if we still need to wait, the algorithm will continue in the handling of the close message.
        if can_upgrade {
            // Step 10.6: Run upgrade a database using connection, version and request.
            self.upgrade_database(key.clone(), version);

            let was_pruned = self.maybe_remove_front_from_queue(&key);
            if was_pruned {
                self.advance_connection_queue(key);
            }
        }
    }

    /// <https://w3c.github.io/IndexedDB/#open-a-database-connection>
    /// The part where the open request is ready for processing.
    fn open_database(&mut self, key: IndexedDBDescription) {
        // In this order: from here on no write chooses this site to be deleted, and if one has,
        // it is deleted before it is opened.
        self.note_sites_in_use();
        self.evict_doomed();
        let quota = self.quota.clone();
        let Some(queue) = self.connection_queues.get_mut(&key) else {
            return debug_assert!(false, "A connection queue should exist.");
        };
        let Some(open_request) = queue.front_mut() else {
            return debug_assert!(false, "An open request should be in the queue.");
        };
        let OpenRequest::Open {
            sender,
            db_name,
            version,
            id,
            processed,
            pending_upgrade: _pending_upgrade,
            pending_close,
            pending_versionchange,
            proxy_map,
        } = open_request
        else {
            return debug_assert!(
                false,
                "An request to open a connection should be in the queue."
            );
        };

        let requested_version = *version;

        // Step 4: Let db be the database named name in origin, or null otherwise.
        let db_version = match self.databases.get(&key) {
            None => {
                // Step 5: If version is undefined, let version be 1 if db is null, or db’s version otherwise.
                // Note: done below with the zero as first tuple item.

                // https://www.w3.org/TR/IndexedDB/#open-a-database-connection
                // Step 6: If db is null, let db be a new database
                // with name name, version 0 (zero), and with no object stores.
                // If this fails for any reason, return an appropriate error
                // (e.g. a "QuotaExceededError" or "UnknownError" DOMException).
                let Ok(response) = self
                    .client_storage
                    .create_database(proxy_map.bottle_id, db_name.clone())
                    .try_recv_timeout(CLIENT_STORAGE_WAIT)
                else {
                    if let Err(e) = sender.send(ConnectionMsg::DatabaseError {
                        id: *id,
                        name: db_name.clone(),
                        error: BackendError::DbErr(
                            "Failed to communicate with client storage.".to_string(),
                        ),
                    }) {
                        debug!("Script exit during indexeddb database open {:?}", e);
                    }
                    *processed = true;
                    return;
                };
                let (path, created) = match response {
                    Ok((path, created)) => (path, created),
                    Err(err) => {
                        if let Err(e) = sender.send(ConnectionMsg::DatabaseError {
                            id: *id,
                            name: db_name.clone(),
                            error: BackendError::DbErr(format!("{err:?}")),
                        }) {
                            debug!("Script exit during indexeddb database open {:?}", e);
                        }
                        *processed = true;
                        return;
                    },
                };
                let directory = path.clone();
                let mut engine =
                    match SqliteEngine::new(path, created, &key, self.thread_pool.clone()) {
                        Ok(engine) => engine,
                        Err(err) => {
                            let error = backend_error_from_sqlite_error(err);
                            if let Err(e) = sender.send(ConnectionMsg::DatabaseError {
                                id: *id,
                                name: db_name.clone(),
                                error,
                            }) {
                                debug!("Script exit during indexeddb database open {:?}", e);
                            }
                            *processed = true;
                            return;
                        },
                    };
                let size = engine.size().unwrap_or(0);
                if !created {
                    self.quota.record(&directory, size);
                } else if !quota.admit(&directory, size, || {
                    // This thread makes the room itself.
                    evict_doomed(
                        &mut self.databases,
                        &quota,
                        &self.client_storage,
                        &self.web_storage,
                    );
                    true
                }) {
                    // Closed before its directory is deleted.
                    drop(engine);
                    let _ = self
                        .client_storage
                        .delete_database(proxy_map.bottle_id, db_name.clone())
                        .try_recv_timeout(CLIENT_STORAGE_WAIT);
                    if let Err(e) = sender.send(ConnectionMsg::DatabaseError {
                        id: *id,
                        name: db_name.clone(),
                        error: BackendError::QuotaExceeded,
                    }) {
                        debug!("Script exit during indexeddb database open {:?}", e);
                    }
                    *processed = true;
                    return;
                }
                engine.set_quota(self.quota.clone(), directory);
                let created_db_path = engine.created_db_path();
                let db = IndexedDBEnvironment::new(engine, self.manager_sender.clone());
                let db_version = match db.version() {
                    Ok(version) => version,
                    Err(err) => {
                        let error = backend_error_from_sqlite_error(err);
                        if let Err(e) = sender.send(ConnectionMsg::DatabaseError {
                            id: *id,
                            name: db_name.clone(),
                            error,
                        }) {
                            debug!("Script exit during indexeddb database open {:?}", e);
                        }
                        *processed = true;
                        return;
                    },
                };

                *version = if created_db_path {
                    Some(requested_version.unwrap_or(1))
                } else {
                    // A database that was emptied as unreadable has version 0 again.
                    Some(requested_version.unwrap_or(db_version.max(1)))
                };

                self.databases.insert(key.clone(), db);
                db_version
            },
            Some(db) => {
                let db_version = match db.version() {
                    Ok(version) => version,
                    Err(err) => {
                        let error = backend_error_from_sqlite_error(err);
                        if let Err(e) = sender.send(ConnectionMsg::DatabaseError {
                            id: *id,
                            name: db_name.clone(),
                            error,
                        }) {
                            debug!("Script exit during indexeddb database open {:?}", e);
                        }
                        *processed = true;
                        return;
                    },
                };
                // Step 5: If version is undefined, let version be 1 if db is null, or db’s version otherwise.
                *version = Some(requested_version.unwrap_or(db_version));
                db_version
            },
        };
        if let Some(database) = self.databases.get(&key) {
            database.engine.opened();
        }

        let Some(version) = *version else {
            return debug_assert!(
                false,
                "An upgrade version should have been determined by now."
            );
        };

        // Step 7: If db’s version is greater than version,
        // return a newly created "VersionError" DOMException
        // and abort these steps.
        if version < db_version {
            if sender
                .send(ConnectionMsg::VersionError {
                    name: db_name.clone(),
                    id: *id,
                })
                .is_err()
            {
                debug!("Script exit during indexeddb database open");
            }
            *processed = true;
            return;
        }

        // Step 8: Let connection be a new connection to db.
        // Step 9: Set connection’s version to version.
        let connection = Connection {
            close_pending: false,
            sender: sender.clone(),
        };
        let entry = self.connections.entry(key.clone()).or_default();
        entry.insert(*id, connection);

        // Step 10: If db’s version is less than version, then:
        if db_version < version {
            // Step 10.1: Let openConnections be the set of all connections,
            // except connection, associated with db.
            let open_connections = entry
                .iter_mut()
                .filter(|(other_id, conn)| !conn.close_pending && *other_id != id);
            for (id_to_close, conn) in open_connections {
                // Step 10.2: For each entry of openConnections
                // queue a database task to fire a version change event
                // named versionchange at entry with db’s version and version.
                if conn
                    .sender
                    .send(ConnectionMsg::VersionChange {
                        name: db_name.clone(),
                        id: *id_to_close,
                        version,
                        old_version: db_version,
                    })
                    .is_err()
                {
                    error!("Failed to send ConnectionMsg::Connection to script.");
                };
                pending_close.insert(*id_to_close);
                pending_versionchange.insert(*id_to_close);
            }
            if !pending_close.is_empty() {
                // Step 10.3: Wait for all of the events to be fired.
                return;
            }

            // Step 10.6: Run upgrade a database using connection, version and request.
            self.upgrade_database(key, version);
            return;
        }

        // Step 11:
        let object_store_names = self
            .databases
            .get(&key)
            .map_or_else(|| Ok(Vec::new()), |db| db.object_store_names());
        *processed = true;
        let object_store_names = match object_store_names {
            Ok(names) => names,
            Err(error) => {
                let id = *id;
                if let Err(error) = sender.send(ConnectionMsg::DatabaseError {
                    id,
                    name: db_name.clone(),
                    error: BackendError::DbErr(error),
                }) {
                    debug!("Script exit during indexeddb database open {error:?}");
                }
                self.remove_connection(&key, &id);
                return;
            },
        };
        if sender
            .send(ConnectionMsg::Connection {
                name: db_name.clone(),
                id: *id,
                version: db_version,
                upgraded: false,
                object_store_names,
            })
            .is_err()
        {
            error!("Failed to send ConnectionMsg::Connection to script.");
        };
    }

    /// <https://www.w3.org/TR/IndexedDB/#delete-a-database>
    /// The part adding the request to the connection queue.
    fn start_delete_database(
        &mut self,
        key: IndexedDBDescription,
        id: Uuid,
        proxy_map: StorageProxyMap,
        sender: GenericCallback<BackendResult<u64>>,
    ) {
        let open_request = OpenRequest::Delete {
            sender,
            _origin: key.origin.clone(),
            db_name: key.name.clone(),
            processed: false,
            proxy_map,
            id,
        };

        let should_continue = {
            // Step 1: Let queue be the connection queue for storageKey and name.
            let queue = self.connection_queues.entry(key.clone()).or_default();

            // Step 2: Add request to queue.
            queue.push_back(open_request);
            queue.len() == 1
        };

        // Step 3: Wait until all previous requests in queue have been processed.
        if should_continue {
            self.delete_database(key.clone());
            self.maybe_remove_front_from_queue(&key);
        }
    }

    /// <https://www.w3.org/TR/IndexedDB/#delete-a-database>
    fn delete_database(&mut self, key: IndexedDBDescription) {
        // Not while the pool still has the files open: the request stays at the head of its
        // queue, and `handle_writer_ended` comes back to it.
        if self
            .databases
            .get(&key)
            .is_some_and(IndexedDBEnvironment::will_report_an_end)
        {
            return;
        }
        let Some(queue) = self.connection_queues.get_mut(&key) else {
            return debug_assert!(false, "A connection queue should exist.");
        };
        let Some(open_request) = queue.front_mut() else {
            return debug_assert!(false, "An open request should be in the queue.");
        };
        let OpenRequest::Delete {
            sender,
            _origin: _,
            db_name,
            processed,
            id: _,
            proxy_map,
        } = open_request
        else {
            return debug_assert!(
                false,
                "An request to open a connection should be in the queue."
            );
        };

        // Step 4: Let db be the database named name in storageKey, if one exists. Otherwise, return 0 (zero).
        let version = if let Some(db) = self.databases.remove(&key) {
            // Step 5: Let openConnections be the set of all connections associated with db.
            // Step6: For each entry of openConnections that does not have its close pending flag set to true,
            // queue a database task to fire a version change event named versionchange
            // at entry with db’s version and null.
            // Step 7: Wait for all of the events to be fired.
            // Step 8: If any of the connections in openConnections are still not closed,
            // queue a database task to fire a version change event
            // named blocked at request with db’s version and null.
            // Step 9: Wait until all connections in openConnections are closed.
            // TODO: implement connections.

            // Step 10: Let version be db’s version.
            let res = db.version();
            let Ok(version) = res else {
                *processed = true;
                if sender
                    .send(BackendResult::Err(BackendError::DbErr(
                        res.unwrap_err().to_string(),
                    )))
                    .is_err()
                {
                    debug!("Script went away during pending database delete.");
                }
                return;
            };

            // Note: ensure db is dropped before deleting directory,
            // to get around windows file locks.
            drop(db);

            // Step 11: Delete db.
            // If this fails for any reason,
            // return an appropriate error (e.g. a QuotaExceededError, or an "UnknownError" DOMException).
            let Ok(response) = self
                .client_storage
                .delete_database(proxy_map.bottle_id, db_name.clone())
                .try_recv_timeout(CLIENT_STORAGE_WAIT)
            else {
                *processed = true;
                if sender
                    .send(BackendResult::Err(BackendError::DbErr(
                        "Failed to communicate with client storage.".to_string(),
                    )))
                    .is_err()
                {
                    debug!("Script went away during pending database delete.");
                }
                return;
            };
            if let Err(err) = response {
                *processed = true;
                if sender
                    .send(BackendResult::Err(BackendError::DbErr(format!(
                        "Client storage error: {err:?}"
                    ))))
                    .is_err()
                {
                    debug!("Script went away during pending database delete.");
                }
                return;
            }
            version
        } else {
            // Nothing has opened it since the browser started: it may be stored all the same.
            match delete_stored_database(
                &self.client_storage,
                proxy_map.bottle_id,
                &key,
                self.thread_pool.clone(),
            ) {
                Ok(version) => version,
                Err(error) => {
                    *processed = true;
                    if sender.send(Err(BackendError::DbErr(error))).is_err() {
                        debug!("Script went away during pending database delete.");
                    }
                    return;
                },
            }
        };

        // step 12: Return version.
        if sender.send(BackendResult::Ok(version)).is_err() {
            debug!("Script went away during pending database delete.");
        }

        *processed = true;
    }

    /// <https://w3c.github.io/IndexedDB/#closing-connection>
    fn close_database(&mut self, origin: ImmutableOrigin, id: Uuid, name: String) {
        // Step 1: Set connection’s close pending flag to true.
        // TODO: seems like a script only flag.

        // Step 2: If the forced flag is true,
        // then for each transaction created using connection
        // run abort a transaction with transaction and newly created "AbortError" DOMException.
        // Step 3: Wait for all transactions created using connection to complete.
        // Once they are complete, connection is closed.
        // TODO: transaction lifecycle.

        // Step 4: If the forced flag is true, then fire an event named close at connection.
        // TODO: implement, probably only on the script side of things.

        // Note: below we are continuing
        // <https://w3c.github.io/IndexedDB/#open-a-database-connection>
        // in the case that an open request is waiting for connections to close.
        let key = IndexedDBDescription { origin, name };
        let (can_upgrade, version) = {
            self.remove_connection(&key, &id);

            let Some(queue) = self.connection_queues.get_mut(&key) else {
                return;
            };
            let Some(open_request) = queue.front_mut() else {
                return;
            };
            if let OpenRequest::Open {
                sender: _,
                db_name: _,
                version,
                id: _,
                processed: _,
                pending_upgrade,
                pending_versionchange,
                pending_close,
                proxy_map: _,
            } = open_request
            {
                pending_close.remove(&id);
                (
                    // Note: need to exclude requests that have already started upgrading.
                    pending_close.is_empty() &&
                        pending_versionchange.is_empty() &&
                        !pending_upgrade.is_some(),
                    *version,
                )
            } else {
                (false, None)
            }
        };

        // <https://w3c.github.io/IndexedDB/#open-a-database-connection>
        // Step 10.3: Wait for all of the events to be fired.
        // Step 10.5: Wait until all connections in openConnections are closed.
        // Note: both conditions must be checked here,
        // because that is the condition enabling the upgrade to proceed.
        if can_upgrade {
            // Step 10.6: Run upgrade a database using connection, version and request.
            let Some(version) = version else {
                return debug_assert!(
                    false,
                    "An upgrade version should have been determined by now."
                );
            };
            self.upgrade_database(key.clone(), version);

            let was_pruned = self.maybe_remove_front_from_queue(&key);
            if was_pruned {
                self.advance_connection_queue(key);
            }
        }
    }

    fn handle_sync_operation(&mut self, operation: SyncOperation) {
        match operation {
            SyncOperation::GetDatabases(sender, storage_key) => {
                // The in-parallel steps of https://www.w3.org/TR/IndexedDB/#dom-idbfactory-databases

                // Step 4.1 Let databases be the set of databases in storageKey.
                // If this cannot be determined for any reason,
                // then queue a database task to reject p with an appropriate error
                // (e.g. an "UnknownError" DOMException) and terminate these steps.
                // TODO: separate database and connection concepts.
                // For now using `self.databases`, which track connections.

                // Step 4.2: Let result be a new list.
                let info_list: Vec<DatabaseInfo> = self
                    .databases
                    .iter()
                    .filter(|(description, _)| &description.origin == storage_key.origin())
                    .filter_map(|(description, info)| {
                        // Step 4.3: For each db of databases:
                        if let Ok(version) = info.version() {
                            // Step 4.3.4: If db’s version is 0, then continue.
                            if version == 0 {
                                None
                            } else {
                                // Step 4.3.5: Let info be a new IDBDatabaseInfo dictionary.
                                // Step 4.3.6: Set info’s name dictionary member to db’s name.
                                // Step 4.3.7: Set info’s version dictionary member to db’s version.
                                // Step 4.3.8: Append info to result.
                                Some(DatabaseInfo {
                                    name: description.name.clone(),
                                    version,
                                })
                            }
                        } else {
                            None
                        }
                    })
                    .collect();

                // IndexedDB `databases()` / "get a list of databases" returns the visible list;
                // filtering out non-user-visible entries must not turn success into an internal error.
                // https://w3c.github.io/IndexedDB/#dom-idbfactory-databases
                let result = Ok(info_list);

                // Step 4.4: Queue a database task to resolve p with result.
                if sender.send(result).is_err() {
                    debug!("Couldn't send SyncOperation::GetDatabases reply.");
                }
            },
            SyncOperation::CloseDatabase(origin, id, db_name) => {
                self.close_database(origin, id, db_name);
            },
            SyncOperation::OpenDatabase(sender, storage_key, db_name, version, id, proxy_map) => {
                let origin = storage_key.origin().clone();
                self.open_a_database_connection(sender, origin, db_name, version, id, proxy_map);
            },
            SyncOperation::AbortPendingUpgrades {
                pending_upgrades,
                origin,
            } => {
                self.abort_pending_upgrades(pending_upgrades, origin);
            },
            SyncOperation::DeleteDatabase(callback, storage_key, db_name, id, proxy_map) => {
                let idb_description = IndexedDBDescription {
                    origin: storage_key.origin().clone(),
                    name: db_name,
                };
                self.start_delete_database(idb_description, id, proxy_map, callback);
            },
            SyncOperation::GetObjectStore(sender, origin, db_name, store_name) => {
                // FIXME:(arihant2math) Should we error out more aggressively here?
                let result = match self.get_database(origin, db_name) {
                    Some(db) => db.object_store(&store_name).map_err(BackendError::DbErr),
                    None => Err(BackendError::DbNotFound),
                };
                let _ = sender.send(result);
            },
            SyncOperation::Commit(callback, origin, db_name, txn) => {
                // https://w3c.github.io/IndexedDB/#commit-a-transaction
                if let Some(db) = self.get_database_mut(origin.clone(), db_name.clone()) {
                    if db.can_commit_now(txn) {
                        db.commit_transaction(&origin, &db_name, txn, vec![callback]);
                    } else {
                        db.queue_pending_commit_callback(txn, callback);
                    }
                    db.schedule_transactions(origin, &db_name);
                } else if callback
                    .send(TxnCompleteMsg {
                        origin,
                        db_name: db_name.clone(),
                        txn,
                        // If the database entry has already been removed, treat commit as a
                        // no-op success so script side completion does not spuriously abort.
                        result: Ok(()),
                    })
                    .is_err()
                {
                    error!(
                        "Failed to send commit completion for missing db '{}' txn {}.",
                        db_name, txn
                    );
                }
            },
            SyncOperation::Abort(abort_callback, origin, db_name, txn) => {
                self.handle_abort(abort_callback, origin, db_name, txn);
            },
            SyncOperation::UpgradeTransactionFinished {
                origin,
                db_name,
                txn,
                committed,
            } => {
                self.handle_upgrade_transaction_finished(db_name, origin, txn, committed);
            },
            SyncOperation::RequestHandled {
                origin,
                db_name,
                txn,
                request_id,
            } => {
                // https://w3c.github.io/IndexedDB/#transaction-lifecycl
                // The implementation must attempt to commit an inactive transaction
                // when all requests placed against the transaction have completed
                // and their returned results handled, no new requests have been
                // placed against the transaction, and the transaction has not been aborted

                let should_notify =
                    if let Some(db) = self.get_database_mut(origin.clone(), db_name.clone()) {
                        db.mark_request_handled(txn, request_id);
                        db.can_notify_txn_maybe_commit(txn)
                    } else {
                        false
                    };
                if should_notify {
                    self.handle_sync_operation(SyncOperation::TxnMaybeCommit {
                        origin,
                        db_name,
                        txn,
                    });
                }
            },
            SyncOperation::TxnMaybeCommit {
                origin,
                db_name,
                txn,
            } => {
                self.handle_txn_maybe_commit(origin, db_name, txn);
            },
            SyncOperation::TransactionFinished {
                origin,
                db_name,
                txn,
            } => {
                let maybe_commit_txns =
                    if let Some(db) = self.get_database_mut(origin.clone(), db_name.clone()) {
                        db.end_transaction(&origin, &db_name, txn);
                        db.schedule_transactions(origin.clone(), &db_name);
                        db.maybe_commit_candidates()
                    } else {
                        Vec::new()
                    };
                for candidate in maybe_commit_txns {
                    self.handle_txn_maybe_commit(origin.clone(), db_name.clone(), candidate);
                }
            },
            SyncOperation::CreateTransaction {
                sender,
                origin,
                db_name,
                mode,
                scope,
            } => {
                let key = IndexedDBDescription {
                    origin: origin.clone(),
                    name: db_name.clone(),
                };
                if let Some(db) = self.databases.get_mut(&key) {
                    let transaction_id = self.serial_number_counter;
                    self.serial_number_counter += 1;
                    db.register_transaction(transaction_id, mode, scope);
                    db.schedule_transactions(origin, &db_name);
                    let _ = sender.send(Ok(transaction_id));
                } else {
                    let _ = sender.send(Err(BackendError::DbNotFound));
                }
            },
            // No script sends `UpgradeVersion`. A version is written when an upgrade commits and
            // nowhere else, so both answer with the one that is stored.
            SyncOperation::UpgradeVersion(sender, origin, db_name, ..) |
            SyncOperation::Version(sender, origin, db_name) => {
                if let Some(db) = self.get_database(origin, db_name) {
                    let _ = sender.send(db.version().map_err(backend_error_from_sqlite_error));
                } else {
                    let _ = sender.send(Err(BackendError::DbNotFound));
                }
            },
            SyncOperation::NotifyEndOfVersionChange {
                name,
                id,
                old_version,
                origin,
            } => {
                self.handle_version_change_done(name, id, old_version, origin);
            },
            SyncOperation::Exit(_) => {
                unreachable!("We must've already broken out of event loop.");
            },
        }
    }

    /// Handling for the `Abort` message which will call [`Self::abort`] if the transaction
    /// being aborted is not ongoing. If the transaction is in process, abort is delayed until
    /// the batch finishes.
    fn handle_abort(
        &mut self,
        abort_callback: GenericCallback<TxnCompleteMsg>,
        origin: ImmutableOrigin,
        database_name: String,
        transaction: u64,
    ) {
        let message = || TxnCompleteMsg {
            origin: origin.clone(),
            db_name: database_name.clone(),
            txn: transaction,
            result: Err(BackendError::Abort),
        };

        let Some(database) = self.get_database_mut(origin.clone(), database_name.clone()) else {
            // We didn't find the database, so just treat the transaction as aborted.
            if abort_callback.send(message()).is_err() {
                error!(
                    "Failed to send abort completion for database \
                    '{database_name}' transaction {transaction}.",
                );
            }
            return;
        };

        database
            .pending_abort_callbacks
            .entry(transaction)
            .or_default()
            .push(abort_callback);

        // If the transaction is running wait to abort until after it finishes to actually
        // abort.
        if database.running_readwrite == Some(transaction) ||
            database.running_readonly.contains(&transaction) ||
            database.is_committing(transaction)
        {
            return;
        }

        database.abort(&origin, &database_name, transaction);
    }

    /// Tells the quota which sites stay: those with a connection, a waiting request, a
    /// transaction or requests that still run.
    fn note_sites_in_use(&self) {
        let waiting = self
            .connection_queues
            .iter()
            .filter(|(_, queue)| !queue.is_empty())
            .map(|(key, _)| key);
        let busy = self
            .databases
            .iter()
            // The pool may still write for a transaction that is gone.
            .filter(|(_, database)| {
                !database.transactions.is_empty() ||
                    database.writer.is_some() ||
                    database.engine.is_busy()
            })
            .map(|(key, _)| key);
        self.quota.set_in_use(
            self.connections
                .keys()
                .chain(waiting)
                .chain(busy)
                .map(|key| key.origin.ascii_serialization().into_owned()),
        );
    }

    /// Deletes the sites that are chosen to make room.
    fn evict_doomed(&mut self) {
        evict_doomed(
            &mut self.databases,
            &self.quota,
            &self.client_storage,
            &self.web_storage,
        );
    }

    /// The person clears the data of the `sites`. Every connection to it is closed as the
    /// standard says for a forced close
    /// (<https://w3c.github.io/IndexedDB/#close-a-database-connection>): its transactions are
    /// aborted and it gets a `close` event. Requests to open or delete that still wait fail.
    fn clear_data_for_sites(
        &mut self,
        sites: Vec<String>,
        client_storage: ClientStorageThreadHandle,
    ) {
        let keys: HashSet<IndexedDBDescription> = self
            .databases
            .keys()
            .chain(self.connections.keys())
            .chain(self.connection_queues.keys())
            .filter(|key| sites.contains(&site_of(&key.origin.ascii_serialization())))
            .cloned()
            .collect();
        for key in keys {
            let connections = self.connections.remove(&key).unwrap_or_default();
            for (id, connection) in &connections {
                if connection
                    .sender
                    .send(ConnectionMsg::ForceClose {
                        name: key.name.clone(),
                        id: *id,
                    })
                    .is_err()
                {
                    debug!("Script exit before its connection was closed");
                }
            }
            for request in self.connection_queues.remove(&key).into_iter().flatten() {
                match request {
                    // One that has a connection hears of it through that.
                    OpenRequest::Open {
                        sender,
                        db_name,
                        id,
                        ..
                    } if !connections.contains_key(&id) => {
                        let _ = sender.send(ConnectionMsg::AbortError { name: db_name, id });
                    },
                    OpenRequest::Open { .. } => {},
                    OpenRequest::Delete { sender, .. } => {
                        let _ = sender.send(Err(BackendError::Abort));
                    },
                }
            }
            if let Some(database) = self.databases.remove(&key) {
                // A write that it waits for must not wait for room from this thread.
                self.quota.set_writes_awaited(true);
                database.close_for_clearing(&key);
                self.quota.set_writes_awaited(false);
            }
        }

        // Also the databases that nothing has opened since the browser started.
        delete_databases_of_sites(&client_storage, sites, false);
    }

    fn collect_memory_reports(&self) -> Vec<Report> {
        let mut reports = vec![];
        perform_memory_report(|ops| {
            reports.push(Report {
                path: path!["indexeddb"],
                kind: ReportKind::ExplicitJemallocHeapSize,
                size: self.connections.size_of(ops) +
                    self.databases.size_of(ops) +
                    self.connection_queues.size_of(ops),
            });
        });
        reports
    }
}

/// Deletes the sites that are chosen to make room. One with requests that still run stays: they
/// can themselves wait for room from this thread, so nothing here waits for them.
fn evict_doomed(
    databases: &mut HashMap<IndexedDBDescription, IndexedDBEnvironment<SqliteEngine>>,
    quota: &Quota,
    client_storage: &ClientStorageThreadHandle,
    web_storage: &GenericSender<WebStorageThreadMsg>,
) {
    let busy: Vec<String> = databases
        .iter()
        .filter(|(_, database)| database.engine.is_busy())
        .map(|(key, _)| site_of(&key.origin.ascii_serialization()))
        .collect();
    quota.keep_in_use(&busy);
    let sites = quota.doomed();
    if sites.is_empty() {
        return;
    }
    // Closed before their files are deleted. Only this thread starts requests for them.
    databases.retain(|key, _| !sites.contains(&site_of(&key.origin.ascii_serialization())));
    let Some(mut emptied) = delete_databases_of_sites(client_storage, sites.clone(), true) else {
        // Not asked again.
        return quota.not_deleted(|_, site| sites.iter().any(|other| other == site));
    };
    if emptied.is_empty() {
        return;
    }
    // A tab can have come while the databases were deleted. Client storage hears of the tabs,
    // in order with this question: once it has answered, what came before is in the quota.
    let Some((sender, receiver)) = servo_base::generic_channel::channel() else {
        return warn!("localStorage is not deleted: no channel could be made");
    };
    let message = ClientStorageThreadMessage::DatabaseOrigins { sender };
    if client_storage.send(message).is_err() ||
        receiver.try_recv_timeout(CLIENT_STORAGE_WAIT).is_err()
    {
        return warn!("localStorage is not deleted: client storage has left");
    }
    emptied.retain(|site| !quota.stays(site));
    if emptied.is_empty() {
        return;
    }
    let Some((sender, receiver)) = servo_base::generic_channel::channel() else {
        return warn!("localStorage is not deleted: no channel could be made");
    };
    let message = WebStorageThreadMsg::ClearDataForSites(sender, WebStorageType::Local, emptied);
    if web_storage.send(message).is_ok() {
        let _ = receiver.try_recv_timeout(CLIENT_STORAGE_WAIT);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use profile_traits::generic_callback::GenericCallback;
    use servo_base::generic_channel;
    use servo_base::id::{
        PIPELINE_NAMESPACE, PipelineNamespace, PipelineNamespaceId, TEST_PAINTER_ID, WebViewId,
    };
    use servo_base::threadpool::ThreadPool;
    use servo_url::ImmutableOrigin;
    use servo_url::origin::Scheme;
    use storage_traits::client_storage::{
        ClientStorageThreadHandle, ClientStorageThreadMessage, StorageIdentifier, StorageKey,
        StorageType,
    };
    use storage_traits::indexeddb::{
        AsyncOperation, AsyncReadOnlyOperation, AsyncReadWriteOperation, BackendError,
        IndexedDBKeyRange, IndexedDBKeyType, IndexedDBThreadMsg, IndexedDBTxnMode, TxnCompleteMsg,
    };
    use storage_traits::webstorage_thread::WebStorageThreadMsg;
    use url::Host;
    use vedro::StoredDatabase;

    use super::{
        IndexedDBDescription, IndexedDBEnvironment, IndexedDBManager, WriteSlot, ask_for_room,
        delete_stored_database, evict_doomed,
    };
    use crate::indexeddb::engines::{KvsEngine, SqliteEngine};
    use crate::quota::{Limits, Quota, Room};
    use crate::{ClientStorageThreadFactory, DataDirectory};

    fn test_origin() -> ImmutableOrigin {
        ImmutableOrigin::Tuple(
            Scheme::Other("test_origin".to_string()),
            Host::Domain("localhost".to_string()),
            80,
        )
    }

    fn test_environment(base_dir: &tempfile::TempDir) -> IndexedDBEnvironment<SqliteEngine> {
        let description = IndexedDBDescription {
            name: "test_db".to_string(),
            origin: test_origin(),
        };
        let engine = SqliteEngine::new(
            base_dir.path().to_path_buf(),
            true,
            &description,
            ThreadPool::global(),
        )
        .unwrap();
        let (sender, _receiver) = generic_channel::channel().unwrap();
        IndexedDBEnvironment::new(engine, sender)
    }

    #[test]
    fn test_abort_answers_the_waiting_requests_before_it_reports_the_abort() {
        let base_dir = tempfile::tempdir().expect("Failed to create temp dir");
        let mut env = test_environment(&base_dir);
        env.register_transaction(1, IndexedDBTxnMode::Readwrite, vec![]);

        // With one process a callback runs as it is sent to, so this is the order of sending.
        let sent = Arc::new(Mutex::new(Vec::new()));
        for _ in 0..2 {
            let sent = sent.clone();
            let callback = GenericCallback::new(move |_| sent.lock().unwrap().push("request"))
                .expect("Could not create callback");
            env.queue_operation(
                "books",
                1,
                IndexedDBTxnMode::Readwrite,
                AsyncOperation::ReadWrite(AsyncReadWriteOperation::Clear(callback)),
            );
        }
        let abort_sent = sent.clone();
        let callback = GenericCallback::new(move |_| abort_sent.lock().unwrap().push("abort"))
            .expect("Could not create callback");
        env.pending_abort_callbacks
            .entry(1)
            .or_default()
            .push(callback);

        assert!(env.abort(&test_origin(), "test_db", 1));

        assert_eq!(*sent.lock().unwrap(), ["request", "request", "abort"]);
    }

    #[test]
    fn test_request_handled_after_the_transaction_finished_is_not_noted() {
        let base_dir = tempfile::tempdir().expect("Failed to create temp dir");
        let mut env = test_environment(&base_dir);
        env.register_transaction(1, IndexedDBTxnMode::Readwrite, vec![]);
        env.finish_transaction(&test_origin(), "test_db", 1);

        env.mark_request_handled(1, 0);
        env.mark_request_handled(1, 5);

        assert!(env.handled_next_unhandled_request_id.is_empty());
        assert!(env.handled_pending.is_empty());
    }

    /// A transaction that has put one record under the generated key 1, and has run.
    fn environment_with_a_written_record(
        base_dir: &tempfile::TempDir,
    ) -> IndexedDBEnvironment<SqliteEngine> {
        let mut env = test_environment(base_dir);
        env.engine.create_store("books", None, true).unwrap();
        env.register_transaction(1, IndexedDBTxnMode::Readwrite, vec!["books".to_string()]);
        let callback = GenericCallback::new(|_| {}).expect("Could not create callback");
        env.queue_operation(
            "books",
            1,
            IndexedDBTxnMode::Readwrite,
            AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                callback,
                key: Some(IndexedDBKeyType::Number(1.0)),
                value: vec![1],
                should_overwrite: false,
                key_generator_current_number: Some(2),
                index_keys: vec![],
            }),
        );
        let (sender, receiver) = generic_channel::channel().unwrap();
        env.start_transaction(test_origin(), "test_db".to_string(), 1, Some(sender));
        receiver.recv().unwrap().unwrap();
        env
    }

    /// What a connection that is not the writer's reads: the number of records, and the number
    /// of the key generator.
    fn committed(base_dir: &tempfile::TempDir) -> (i64, i64) {
        let connection =
            rusqlite::Connection::open(base_dir.path().join(vedro::DATABASE_FILE)).unwrap();
        connection
            .query_row(
                "SELECT (SELECT COUNT(*) FROM object_data), auto_increment FROM object_store",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    /// Starts the commit of `txn`, and gives where its outcome arrives.
    fn commit(
        env: &mut IndexedDBEnvironment<SqliteEngine>,
        txn: u64,
    ) -> mpsc::Receiver<Result<(), BackendError>> {
        let (sender, receiver) = mpsc::channel();
        let callback = GenericCallback::new(move |answer: Result<TxnCompleteMsg, _>| {
            let _ = sender.send(answer.expect("an answer").result);
        })
        .expect("Could not create callback");
        env.commit_transaction(&test_origin(), "test_db", txn, vec![callback]);
        receiver
    }

    fn wait_for_commit(env: &mut IndexedDBEnvironment<SqliteEngine>, txn: u64) {
        commit(env, txn)
            .recv_timeout(Duration::from_secs(10))
            .expect("the commit")
            .unwrap();
        assert_eq!(env.writer_ended(), Some(txn));
    }

    #[test]
    fn test_writes_are_in_the_database_only_once_committed() {
        let base_dir = tempfile::tempdir().expect("Failed to create temp dir");
        let mut env = environment_with_a_written_record(&base_dir);

        // The number is told before the commit, the record is not there yet.
        assert_eq!(env.key_generator_current_number("books"), Ok(Some(2)));
        assert_eq!(committed(&base_dir), (0, 1));

        wait_for_commit(&mut env, 1);
        env.finish_transaction(&test_origin(), "test_db", 1);

        assert_eq!(committed(&base_dir), (1, 2));
        assert_eq!(env.key_generator_current_number("books"), Ok(Some(2)));
    }

    #[test]
    fn test_abort_takes_back_records_and_the_key_generator() {
        let base_dir = tempfile::tempdir().expect("Failed to create temp dir");
        let mut env = environment_with_a_written_record(&base_dir);

        env.abort_transaction(&test_origin(), "test_db", 1);
        env.engine.wait_until_idle();

        assert_eq!(committed(&base_dir), (0, 1));
        assert_eq!(env.key_generator_current_number("books"), Ok(Some(1)));
    }

    #[test]
    fn test_an_abort_is_answered_once_the_roll_back_is_done() {
        let base_dir = tempfile::tempdir().expect("Failed to create temp dir");
        let mut env = environment_with_a_written_record(&base_dir);
        env.engine.wait_until_idle();
        let (sender, answered) = mpsc::channel();
        let callback = GenericCallback::new(move |_| {
            let _ = sender.send(());
        })
        .expect("Could not create callback");
        env.pending_abort_callbacks
            .entry(1)
            .or_default()
            .push(callback);
        let writer = match &env.writer {
            Some(WriteSlot::Writing(_, writer)) => writer.clone(),
            _ => panic!("the transaction has written"),
        };

        writer.while_held(|| {
            assert!(env.abort(&test_origin(), "test_db", 1));
            assert!(
                answered.recv_timeout(Duration::from_millis(500)).is_err(),
                "answered before the roll-back"
            );
            assert!(env.will_report_an_end());
        });

        env.engine.wait_until_idle();
        let deadline = Instant::now() + Duration::from_secs(10);
        while env.is_ending(1) {
            assert!(Instant::now() < deadline, "the roll-back was not reported");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(env.writer_ended(), Some(1));
        env.abort(&test_origin(), "test_db", 1);
        answered
            .recv_timeout(Duration::from_secs(10))
            .expect("the answer");
        assert!(env.pending_abort_callbacks.is_empty());
        assert_eq!(committed(&base_dir), (0, 1));
    }

    #[test]
    fn test_the_read_before_a_commit_does_not_ask_for_each_object_store() {
        let directory = std::path::PathBuf::from("/vedro-memory/test-many-object-stores");
        let description = IndexedDBDescription {
            name: "test_db".to_string(),
            origin: test_origin(),
        };
        let engine =
            SqliteEngine::new(directory, true, &description, ThreadPool::global()).unwrap();
        let (sender, _receiver) = generic_channel::channel().unwrap();
        let env = IndexedDBEnvironment::new(engine, sender);
        for number in 0..20_000 {
            env.engine
                .create_store(&format!("store {number}"), None, number % 2 == 0)
                .unwrap();
        }

        let start = Instant::now();
        let snapshot = env.snapshot().expect("a snapshot");
        let took = start.elapsed();

        assert_eq!(snapshot.object_stores.len(), 20_000);
        // Several statements for each store take seconds here.
        assert!(took < Duration::from_millis(500), "{took:?}");
    }

    #[test]
    fn test_a_commit_that_waits_outlives_its_page() {
        let base_dir = tempfile::tempdir().expect("Failed to create temp dir");
        let mut env = environment_with_a_written_record(&base_dir);
        let (sender, answered) = mpsc::channel();
        let callback = GenericCallback::new(move |_| {
            let _ = sender.send(());
        })
        .expect("Could not create callback");
        env.queue_pending_commit_callback(1, callback);

        env.end_transaction(&test_origin(), "test_db", 1);
        assert_eq!(committed(&base_dir), (0, 1));

        let callbacks = env.take_pending_commit_callbacks(1);
        env.commit_transaction(&test_origin(), "test_db", 1, callbacks);
        // The page says again that it is going while the commit runs.
        env.end_transaction(&test_origin(), "test_db", 1);
        answered
            .recv_timeout(Duration::from_secs(10))
            .expect("the commit");
        assert_eq!(env.writer_ended(), Some(1));
        assert!(env.txn_info.get(&1).is_some_and(|info| info.abandoned));
        env.finish_transaction(&test_origin(), "test_db", 1);
        assert_eq!(committed(&base_dir), (1, 2));
        assert!(env.txn_info.is_empty());
    }

    #[test]
    fn test_a_database_in_memory_is_read_beside_a_large_uncommitted_write() {
        // The name of a database that an engine without files holds: nothing is on the disk.
        let directory = std::path::PathBuf::from("/vedro-memory/test-large-uncommitted-write");
        let description = IndexedDBDescription {
            name: "test_db".to_string(),
            origin: test_origin(),
        };
        let engine =
            SqliteEngine::new(directory.clone(), true, &description, ThreadPool::global()).unwrap();
        let (sender, _receiver) = generic_channel::channel().unwrap();
        let mut env = IndexedDBEnvironment::new(engine, sender);
        env.engine.create_store("books", None, false).unwrap();
        env.register_transaction(1, IndexedDBTxnMode::Readwrite, vec!["books".to_string()]);
        let callback = GenericCallback::new(|_| {}).expect("Could not create callback");
        env.queue_operation(
            "books",
            1,
            IndexedDBTxnMode::Readwrite,
            AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                callback,
                key: Some(IndexedDBKeyType::Number(1.0)),
                // More than the cache of the writer holds.
                value: vec![1; 32 << 20],
                should_overwrite: false,
                key_generator_current_number: None,
                index_keys: vec![],
            }),
        );
        let (sender, receiver) = generic_channel::channel().unwrap();
        env.start_transaction(test_origin(), "test_db".to_string(), 1, Some(sender));
        receiver.recv().unwrap().unwrap();

        let records = || {
            let database = vedro::database_in(&directory, vedro::DATABASE_FILE);
            rusqlite::Connection::open(database)
                .unwrap()
                .query_row("SELECT COUNT(*) FROM object_data", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap()
        };
        assert_eq!(env.object_store_names(), Ok(vec!["books".to_string()]));
        assert_eq!(records(), 0);
        wait_for_commit(&mut env, 1);
        assert_eq!(records(), 1);
    }

    /// A database in memory cannot be read while a commit puts the writes into it. The thread
    /// that commits is not the one that reads, so the reads must not wait for it.
    #[test]
    fn test_a_database_in_memory_is_answered_for_while_its_commit_runs() {
        let directory = std::path::PathBuf::from("/vedro-memory/test-read-during-commit");
        let description = IndexedDBDescription {
            name: "test_db".to_string(),
            origin: test_origin(),
        };
        let engine =
            SqliteEngine::new(directory.clone(), true, &description, ThreadPool::global()).unwrap();
        let (sender, _receiver) = generic_channel::channel().unwrap();
        let mut env = IndexedDBEnvironment::new(engine, sender);
        env.engine.create_store("books", None, true).unwrap();
        env.register_transaction(1, IndexedDBTxnMode::Readwrite, vec!["books".to_string()]);
        env.queue_operation(
            "books",
            1,
            IndexedDBTxnMode::Readwrite,
            AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                callback: GenericCallback::new(|_| {}).expect("Could not create callback"),
                key: Some(IndexedDBKeyType::Number(1.0)),
                value: vec![1],
                should_overwrite: false,
                key_generator_current_number: Some(2),
                index_keys: vec![],
            }),
        );
        let (sender, receiver) = generic_channel::channel().unwrap();
        env.start_transaction(test_origin(), "test_db".to_string(), 1, Some(sender));
        receiver.recv().unwrap().unwrap();
        env.engine.wait_until_idle();

        let holder =
            rusqlite::Connection::open(vedro::database_in(&directory, vedro::DATABASE_FILE))
                .unwrap();
        let writer = match &env.writer {
            Some(WriteSlot::Writing(_, writer)) => writer.clone(),
            _ => panic!("the transaction has written"),
        };
        let mut committed = None;
        writer.while_held(|| {
            committed = Some(commit(&mut env, 1));
            // Locks the database as the commit does when it puts the writes into it.
            holder.execute_batch("BEGIN IMMEDIATE;").unwrap();

            assert_eq!(env.version().unwrap(), 0);
            assert_eq!(env.object_store_names(), Ok(vec!["books".to_string()]));
            let store = env.object_store("books").unwrap();
            assert_eq!(store.key_generator_current_number, Some(2));
        });

        holder.execute_batch("ROLLBACK;").unwrap();
        committed
            .expect("a commit")
            .recv_timeout(Duration::from_secs(10))
            .expect("the commit")
            .unwrap();
    }

    #[test]
    fn test_a_database_that_cannot_be_read_is_deleted_as_one_of_version_0() {
        if PIPELINE_NAMESPACE.get().is_none() {
            PipelineNamespace::install(PipelineNamespaceId(1));
        }
        let storage_directory = DataDirectory::temporary_with_fallback(None);
        let handle: ClientStorageThreadHandle = ClientStorageThreadFactory::new(
            &storage_directory,
            generic_channel::channel().expect("a channel"),
        );
        let proxy_map = handle
            .obtain_a_storage_bottle_map(
                StorageType::Local,
                Some(WebViewId::new(TEST_PAINTER_ID)),
                StorageKey::new(test_origin()).unwrap(),
                StorageIdentifier::IndexedDB,
            )
            .recv()
            .unwrap()
            .unwrap();
        let create = || {
            handle
                .create_database(proxy_map.bottle_id, "test_db".to_string())
                .recv()
                .unwrap()
                .unwrap()
        };
        let (path, _) = create();
        std::fs::write(path.join(vedro::DATABASE_FILE), [0x5a; 8192]).unwrap();
        let key = IndexedDBDescription {
            name: "test_db".to_string(),
            origin: test_origin(),
        };

        let version =
            delete_stored_database(&handle, proxy_map.bottle_id, &key, ThreadPool::global());

        assert_eq!(version, Ok(0));
        let (_, made_anew) = create();
        assert!(made_anew);
    }

    #[test]
    fn a_write_does_not_wait_for_room_while_its_end_is_awaited() {
        let (sender, receiver) = generic_channel::channel().unwrap();
        let quota = Quota::new(Limits::private());
        quota.set_writes_awaited(true);
        // Nothing answers.
        assert!(!ask_for_room(&sender, &quota));
        assert!(matches!(
            receiver.try_recv(),
            Ok(IndexedDBThreadMsg::MakeRoom(_))
        ));
    }

    /// A batch waits for room after its transaction has finished, and its site is chosen for
    /// another's write: the eviction does not wait for it, and the site stays.
    #[test]
    fn a_site_whose_requests_still_run_is_not_deleted() {
        // Which part of a name is the site is read from a resource.
        use servo_default_resources as _;

        let directory = tempfile::tempdir().expect("Failed to create temp dir");
        let description = IndexedDBDescription {
            name: "db".to_string(),
            origin: ImmutableOrigin::Tuple(Scheme::Https, Host::Domain("a.test".to_string()), 443),
        };
        let mut engine = SqliteEngine::new(
            directory.path().to_path_buf(),
            true,
            &description,
            ThreadPool::global(),
        )
        .unwrap();
        engine.create_store("books", None, false).unwrap();
        let size = engine.size().unwrap();

        let (a, b, e) = (directory.path(), Path::new("/none/b"), Path::new("/none/e"));
        let quota = Arc::new(Quota::new(Limits {
            site: 10_000_000,
            total: 1_000_000 + size + 1_000,
        }));
        quota.sync(
            &[("a", a), ("b", b), ("e", e)].map(|(name, path)| StoredDatabase {
                bottle_id: 1,
                name: "db".to_owned(),
                origin: format!("https://{name}.test"),
                path: path.to_owned(),
            }),
        );
        quota.record(a, size);
        quota.record(b, 1_000_000);
        // Holds the batch where it waits for room, as a busy IndexedDB thread would.
        let (waits, waiting) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = Mutex::new(released);
        quota.set_room_maker(move || {
            let _ = waits.send(());
            let _ = released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10));
            false
        });
        engine.set_quota(quota.clone(), a.to_owned());

        let (sender, _receiver) = generic_channel::channel().unwrap();
        let mut env = IndexedDBEnvironment::new(engine, sender);
        env.register_transaction(1, IndexedDBTxnMode::Readwrite, vec!["books".to_string()]);
        let (answer, answered) = std::sync::mpsc::channel();
        let callback = GenericCallback::new(move |result| {
            let _ = answer.send(result.unwrap());
        })
        .expect("Could not create callback");
        env.queue_operation(
            "books",
            1,
            IndexedDBTxnMode::Readwrite,
            AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                callback,
                key: Some(IndexedDBKeyType::Number(1.0)),
                value: vec![0; 100_000],
                should_overwrite: false,
                key_generator_current_number: None,
                index_keys: Vec::new(),
            }),
        );
        env.schedule_transactions(description.origin.clone(), &description.name);
        waiting.recv_timeout(Duration::from_secs(10)).unwrap();
        env.finish_transaction(&description.origin, &description.name, 1);

        // `b` has a tab by now, so `a` is chosen.
        quota.set_in_tabs(["https://b.test".to_owned()].into_iter());
        assert_eq!(quota.try_grow(e, 2_000), Room::Wanted);
        assert_eq!(quota.doomed(), ["a.test"]);

        let (client, messages) = generic_channel::channel().unwrap();
        drop(messages);
        let (web_storage, _web_messages) = generic_channel::channel().unwrap();
        let (manager_sender, manager_port) = generic_channel::channel().unwrap();
        let mut manager = IndexedDBManager::new(
            manager_port,
            manager_sender,
            quota.clone(),
            ClientStorageThreadHandle::new(client),
            web_storage,
        );
        manager.databases.insert(description.clone(), env);
        manager.evict_doomed();
        assert!(manager.databases.contains_key(&description));
        assert!(quota.doomed().is_empty());
        // It stays in use for as long as its requests run, also without a transaction.
        manager.note_sites_in_use();
        assert_eq!(quota.try_grow(e, 2_000), Room::Refused);

        release.send(()).unwrap();
        let result = answered.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(
            matches!(result, Err(BackendError::QuotaExceeded)),
            "{result:?}"
        );
    }

    /// A read that still runs when its transaction has finished: there is no writer, and the
    /// site is in use all the same.
    #[test]
    fn a_site_whose_reads_still_run_is_in_use() {
        // Which part of a name is the site is read from a resource.
        use servo_default_resources as _;

        let directory = tempfile::tempdir().expect("Failed to create temp dir");
        let description = IndexedDBDescription {
            name: "db".to_string(),
            origin: ImmutableOrigin::Tuple(Scheme::Https, Host::Domain("a.test".to_string()), 443),
        };
        let engine = SqliteEngine::new(
            directory.path().to_path_buf(),
            true,
            &description,
            ThreadPool::global(),
        )
        .unwrap();
        engine.create_store("books", None, false).unwrap();

        let (a, b, e) = (directory.path(), Path::new("/none/b"), Path::new("/none/e"));
        let quota = Arc::new(Quota::new(Limits {
            site: 10_000_000,
            // Room for the write only if `a` goes.
            total: 1_002_000,
        }));
        quota.sync(
            &[("a", a), ("b", b), ("e", e)].map(|(name, path)| StoredDatabase {
                bottle_id: 1,
                name: "db".to_owned(),
                origin: format!("https://{name}.test"),
                path: path.to_owned(),
            }),
        );
        quota.record(a, 1_000);
        quota.record(b, 1_000_000);
        // `b` has a tab, so only `a` could make room.
        quota.set_in_tabs(["https://b.test".to_owned()].into_iter());

        let (sender, _receiver) = generic_channel::channel().unwrap();
        let mut env = IndexedDBEnvironment::new(engine, sender);
        env.register_transaction(1, IndexedDBTxnMode::Readonly, vec!["books".to_string()]);
        // Holds the batch in the answer to its read.
        let (reads, reading) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let callback = GenericCallback::new(move |_| {
            let _ = reads.send(());
            let _ = released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10));
        })
        .expect("Could not create callback");
        env.queue_operation(
            "books",
            1,
            IndexedDBTxnMode::Readonly,
            AsyncOperation::ReadOnly(AsyncReadOnlyOperation::Count {
                callback,
                key_range: IndexedDBKeyRange::only(IndexedDBKeyType::Number(1.0)),
            }),
        );
        env.schedule_transactions(description.origin.clone(), &description.name);
        reading.recv_timeout(Duration::from_secs(10)).unwrap();
        env.finish_transaction(&description.origin, &description.name, 1);
        assert!(env.writer.is_none());
        assert!(env.transactions.is_empty());

        let (client, _messages) = generic_channel::channel().unwrap();
        let (web_storage, _web_messages) = generic_channel::channel().unwrap();
        let (manager_sender, manager_port) = generic_channel::channel().unwrap();
        let mut manager = IndexedDBManager::new(
            manager_port,
            manager_sender,
            quota.clone(),
            ClientStorageThreadHandle::new(client),
            web_storage,
        );
        manager.databases.insert(description.clone(), env);
        manager.note_sites_in_use();
        assert_eq!(quota.try_grow(e, 2_000), Room::Refused);

        release.send(()).unwrap();
        manager.databases[&description].engine.wait_until_idle();
        manager.note_sites_in_use();
        assert_eq!(quota.try_grow(e, 2_000), Room::Wanted);
    }

    /// A tab that comes while the databases are deleted: client storage has heard of it before
    /// it answers the next question, and `localStorage` stays.
    #[test]
    fn local_storage_of_a_site_that_got_a_tab_meanwhile_is_not_deleted() {
        // Which part of a name is the site is read from a resource.
        use servo_default_resources as _;

        let quota = Arc::new(Quota::new(Limits {
            site: 100,
            total: 100,
        }));
        quota.sync(&["a", "e"].map(|name| StoredDatabase {
            bottle_id: 1,
            name: "db".to_owned(),
            origin: format!("https://{name}.test"),
            path: PathBuf::from(format!("/none/{name}")),
        }));
        quota.record(Path::new("/none/a"), 100);
        assert_eq!(quota.try_grow(Path::new("/none/e"), 100), Room::Wanted);

        let (client, messages) = generic_channel::channel().unwrap();
        let (web_storage, web_messages) = generic_channel::channel().unwrap();
        let of_client = quota.clone();
        let client_storage = std::thread::spawn(move || {
            while let Ok(message) = messages.recv() {
                match message {
                    ClientStorageThreadMessage::DeleteDatabasesOfSites {
                        sites, sender, ..
                    } => {
                        let _ = sender.send(sites);
                    },
                    ClientStorageThreadMessage::DatabaseOrigins { sender } => {
                        of_client.set_in_tabs(["https://a.test".to_owned()].into_iter());
                        let _ = sender.send(Vec::new());
                    },
                    _ => panic!("not sent by an eviction"),
                }
            }
        });
        let web = std::thread::spawn(move || {
            let mut cleared = Vec::new();
            while let Ok(message) = web_messages.recv() {
                if let WebStorageThreadMsg::ClearDataForSites(sender, _, sites) = message {
                    cleared.extend(sites);
                    let _ = sender.send(());
                }
            }
            cleared
        });
        evict_doomed(
            &mut HashMap::new(),
            &quota,
            &ClientStorageThreadHandle::new(client),
            &web_storage,
        );
        drop(web_storage);
        assert!(web.join().unwrap().is_empty());
        client_storage.join().unwrap();
    }
}
