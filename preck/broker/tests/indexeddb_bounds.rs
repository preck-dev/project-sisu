// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! **Check 63, very many IndexedDB requests at once** (issue #1628): what the first process holds
//! for them stays bounded, and none is left without an answer.

// The channels between processes are what the bound is about.
#![cfg(target_os = "linux")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use preck_broker::{AnswerBounds, DescriptorBudget, ProcessRecord, admit_storage_threads};
use profile_traits::generic_callback::GenericCallback;
use servo_base::generic_channel::{GenericReceiver, GenericSend, GenericSender, channel};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::{ImmutableOrigin, ServoUrl};
use storage_traits::StorageThreads;
use storage_traits::indexeddb::{
    AsyncOperation, AsyncReadOnlyOperation, AsyncReadWriteOperation, BackendError, BackendResult,
    IndexedDBKeyRange, IndexedDBThreadMsg, IndexedDBTxnMode, PutItemResult, SyncOperation,
    TxnCompleteMsg,
};

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;

const MANY: usize = 2000;

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "waited for {what} for 30 seconds"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn a_channel<T: serde::Serialize + for<'de> serde::Deserialize<'de>>()
-> (GenericSender<T>, GenericReceiver<T>) {
    channel().expect("a channel")
}

fn request(origin: &ImmutableOrigin, id: u64, errors: &Arc<AtomicUsize>) -> IndexedDBThreadMsg {
    let errors = Arc::clone(errors);
    let callback = GenericCallback::new(move |answer: Result<BackendResult<u64>, _>| {
        if matches!(answer, Ok(Err(BackendError::QuotaExceeded))) {
            errors.fetch_add(1, Ordering::SeqCst);
        }
    })
    .expect("a callback");
    IndexedDBThreadMsg::Async(
        origin.clone(),
        "database".to_owned(),
        "store".to_owned(),
        1,
        id,
        IndexedDBTxnMode::Readonly,
        AsyncOperation::ReadOnly(AsyncReadOnlyOperation::Count {
            callback,
            key_range: IndexedDBKeyRange::default(),
        }),
    )
}

fn commit(origin: &ImmutableOrigin, txn: u64, errors: &Arc<AtomicUsize>) -> IndexedDBThreadMsg {
    let errors = Arc::clone(errors);
    let callback = GenericCallback::new(move |answer: Result<TxnCompleteMsg, _>| {
        if answer.is_ok_and(|answer| matches!(answer.result, Err(BackendError::QuotaExceeded))) {
            errors.fetch_add(1, Ordering::SeqCst);
        }
    })
    .expect("a callback");
    IndexedDBThreadMsg::Sync(SyncOperation::Commit(
        callback,
        origin.clone(),
        "database".to_owned(),
        txn,
    ))
}

/// One test at a time: one of them measures the memory of the whole program.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    static SET: Once = Once::new();
    let one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    SET.call_once(|| {
        descriptor_limit::raise();
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
    });
    one
}

/// The gate to IndexedDB of the process of `record`, its origin, and the storage thread's end.
fn admitted(
    record: &Arc<ProcessRecord>,
) -> (
    StorageThreads,
    ImmutableOrigin,
    GenericReceiver<IndexedDBThreadMsg>,
) {
    let origin = ServoUrl::parse("https://own.example/")
        .expect("a URL")
        .origin();
    record.hold_origin(&origin);
    let (client_storage, _) = a_channel();
    let (indexed_db, storage) = a_channel::<IndexedDBThreadMsg>();
    let (web_storage, _) = a_channel();
    let (cache_storage, _) = a_channel();
    let threads = admit_storage_threads(
        record,
        &StorageThreads::new(client_storage, indexed_db, web_storage, cache_storage),
    );
    (threads, origin, storage)
}

/// Fill the gate of 12 senders with requests and commits that the storage thread keeps, and then
/// hold the process's writer until the returned sender is dropped.
fn full_gate_and_held_writer(
    record: &Arc<ProcessRecord>,
    threads: &StorageThreads,
    origin: &ImmutableOrigin,
    storage: &GenericReceiver<IndexedDBThreadMsg>,
) -> (Vec<IndexedDBThreadMsg>, crossbeam_channel::Sender<()>) {
    let ignored = Arc::new(AtomicUsize::new(0));
    for id in 0..9 {
        threads
            .send(request(origin, id, &ignored))
            .expect("the gate takes it");
    }
    for txn in 0..3 {
        threads
            .send(commit(origin, txn, &ignored))
            .expect("the gate takes it");
    }
    let held = (0..12)
        .map(|_| storage.recv().expect("a message that was passed on"))
        .collect();
    assert_eq!(record.answers().open_channels(), 12);
    let (release, blocked) = crossbeam_channel::bounded::<()>(0);
    assert!(record.answers().submit(
        Box::new(move || {
            let _ = blocked.recv();
        }),
        1,
    ));
    (held, release)
}

/// The memory of this program that is in RAM, in bytes.
fn resident() -> usize {
    let statm = std::fs::read_to_string("/proc/self/statm").expect("statm");
    let pages: usize = statm
        .split_whitespace()
        .nth(1)
        .and_then(|pages| pages.parse().ok())
        .expect("the resident pages");
    pages * 4096
}

#[test]
fn check_63_an_owed_answer_does_not_keep_its_message() {
    const VALUE: usize = 4 * 1024 * 1024;
    const PUTS: usize = 64;
    let _one = one_at_a_time();
    let record = ProcessRecord::quiet_with_answer_bounds("puts", AnswerBounds::with_channels(16));
    let (threads, origin, storage) = admitted(&record);
    let (held, release) = full_gate_and_held_writer(&record, &threads, &origin, &storage);

    let errors = Arc::new(AtomicUsize::new(0));
    let before = record.refused();
    let memory = resident();
    for id in 0..PUTS {
        let errors = Arc::clone(&errors);
        let callback =
            GenericCallback::new(move |answer: Result<BackendResult<PutItemResult>, _>| {
                if matches!(answer, Ok(Err(BackendError::QuotaExceeded))) {
                    errors.fetch_add(1, Ordering::SeqCst);
                }
            })
            .expect("a callback");
        threads
            .send(IndexedDBThreadMsg::Async(
                origin.clone(),
                "database".to_owned(),
                "store".to_owned(),
                1,
                id as u64,
                IndexedDBTxnMode::Readwrite,
                AsyncOperation::ReadWrite(AsyncReadWriteOperation::PutItem {
                    callback,
                    key: None,
                    value: vec![1; VALUE],
                    should_overwrite: true,
                    key_generator_current_number: None,
                    index_keys: vec![],
                }),
            ))
            .expect("the gate takes it");
    }
    wait_until("each put to be turned away", || {
        record.refused() - before == PUTS
    });
    let grown = resident().saturating_sub(memory);
    assert!(
        grown < PUTS * VALUE / 2,
        "{PUTS} owed answers keep {grown} bytes"
    );

    // What an answer itself repeats of its message is counted in the queue.
    let queued = record.answers().unsent_bytes();
    let callback = GenericCallback::new(|_: Result<TxnCompleteMsg, _>| {}).expect("a callback");
    threads
        .send(IndexedDBThreadMsg::Sync(SyncOperation::Commit(
            callback,
            origin,
            "n".repeat(1024 * 1024),
            9,
        )))
        .expect("the gate takes it");
    wait_until("the long name to be counted", || {
        record.answers().unsent_bytes() >= queued + 1024 * 1024
    });

    drop(release);
    wait_until("an error for each put", || {
        errors.load(Ordering::SeqCst) == PUTS
    });
    drop(held);
}

#[test]
fn check_63_owed_answers_take_their_descriptors_from_the_budget() {
    let _one = one_at_a_time();
    // 120 descriptors for content processes: 32 for the process itself, 4 for each of the 12
    // senders of the gate, and so 40 owed answers of 1 each.
    let record = ProcessRecord::quiet_with_budget(
        "budget",
        AnswerBounds::with_channels(16),
        DescriptorBudget::for_limit(181),
    );
    let (threads, origin, storage) = admitted(&record);
    let (held, release) = full_gate_and_held_writer(&record, &threads, &origin, &storage);
    assert_eq!(record.answers().descriptors(), 48);

    let errors = Arc::new(AtomicUsize::new(0));
    let before = record.refused();
    // From a thread of its own, as the process is: its send can wait.
    let sender = thread::spawn({
        let errors = Arc::clone(&errors);
        move || {
            for txn in 0..100 {
                threads
                    .send(commit(&origin, txn, &errors))
                    .expect("the gate takes it");
            }
        }
    });
    // 40 with their descriptors, and the one in hand, at which the gate stops.
    wait_until("the gate to stop", || record.refused() - before >= 41);
    thread::sleep(Duration::from_millis(500));
    assert_eq!(record.refused() - before, 41);
    assert_eq!(record.answers().descriptors(), 88);

    drop(release);
    wait_until("every commit to be answered", || {
        record.answers().descriptors() == 48 && errors.load(Ordering::SeqCst) == 100
    });
    sender.join().expect("every commit was sent");
    drop(held);
}

#[test]
fn check_63_very_many_indexeddb_requests_are_each_answered_and_stay_bounded() {
    let _one = one_at_a_time();

    // 16 senders, 12 of them in one gate, 9 of those for requests.
    let record =
        ProcessRecord::quiet_with_answer_bounds("indexeddb", AnswerBounds::with_channels(16));
    let origin = ServoUrl::parse("https://own.example/")
        .expect("a URL")
        .origin();
    record.hold_origin(&origin);

    let (client_storage, _client_storage) = a_channel();
    let (indexed_db, storage) = a_channel::<IndexedDBThreadMsg>();
    let (web_storage, _web_storage) = a_channel();
    let (cache_storage, _cache_storage) = a_channel();
    let threads = admit_storage_threads(
        &record,
        &StorageThreads::new(client_storage, indexed_db, web_storage, cache_storage),
    );

    // The storage thread answers none of them: what it holds, stays held.
    let errors = Arc::new(AtomicUsize::new(0));
    for id in 0..MANY {
        threads
            .send(request(&origin, id as u64, &errors))
            .expect("the gate takes it");
    }
    let held: Vec<_> = (0..9)
        .map(|_| storage.recv().expect("a request that was passed on"))
        .collect();
    wait_until("an error for each request over the bound", || {
        errors.load(Ordering::SeqCst) == MANY - 9
    });
    wait_until("the refused to be let go", || {
        record.answers().open_channels() == 9
    });
    assert!(storage.try_recv().is_err(), "no more than 9 are passed on");

    // There is still room for what ends a transaction.
    let commit_errors = Arc::new(AtomicUsize::new(0));
    for txn in 0..3 {
        threads
            .send(commit(&origin, txn, &commit_errors))
            .expect("the gate takes it");
    }
    let commits: Vec<_> = (0..3)
        .map(|_| storage.recv().expect("a commit that was passed on"))
        .collect();
    assert_eq!(record.answers().open_channels(), 12);

    // Past the gate's bound, while the process takes no answer: the gate owes only so many, and
    // then reads no further.
    let (release, blocked) = crossbeam_channel::bounded::<()>(0);
    assert!(record.answers().submit(
        Box::new(move || {
            let _ = blocked.recv();
        }),
        1,
    ));
    let before = record.refused();
    // From a thread of its own, as the process is: its send waits once the gate reads no further.
    let sender = thread::spawn({
        let commit_errors = Arc::clone(&commit_errors);
        move || {
            for txn in 0..MANY {
                threads
                    .send(commit(&origin, txn as u64, &commit_errors))
                    .expect("the gate takes it");
            }
        }
    });
    wait_until("the gate to owe all it may", || {
        record.refused() - before >= 256
    });
    thread::sleep(Duration::from_millis(500));
    assert_eq!(record.refused() - before, 256);
    assert_eq!(commit_errors.load(Ordering::SeqCst), 0);

    // It takes them again: every one is answered.
    drop(release);
    wait_until("an error for each commit over the bound", || {
        commit_errors.load(Ordering::SeqCst) == MANY
    });
    sender.join().expect("every commit was sent");
    drop((held, commits));
}
