// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Checks 30 and 31, the profilers, the hang monitor, the namespace request and the threads of
//! the client-storage gate (issue #400, F8 of `docs/design/process-broker.md`).
//!
//! Each test says what a content process that holds one site may send and may not, for every
//! message of its channel, and some go through the real gate (a thread of the first process, a
//! channel of the process's own, a stand-in for what reads on the far side).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use background_hang_monitor_api::{
    HangAlert, HangAnnotation, MonitoredComponentId, MonitoredComponentType, ScriptHangAnnotation,
};
use preck_broker::profilers::{
    MOST_HELD_NAMESPACE_REQUESTS, NAMESPACE, check_hang, check_memory, check_namespace, check_time,
    namespace_gate_at,
};
use preck_broker::{
    MOST_BOTTLES, MOST_HANG_ALERTS, NAMESPACE_RATE, NamespaceAsked, NamespaceRate, ProcessRecord,
    admit_hang_monitor, admit_memory_profiler, admit_namespace_requests, admit_time_profiler,
    storage,
};
use profile_traits::mem::{self, Reporter};
use profile_traits::time::{self, ProfilerCategory};
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSender, ReceiveError, TryReceiveError, channel,
};
use servo_base::id::{
    PipelineNamespaceId, PipelineNamespaceInstaller, PipelineNamespaceRequest, ScriptEventLoopId,
    TEST_SCRIPT_EVENT_LOOP_ID,
};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage_traits::client_storage::{
    ClientStorageThreadMessage, StorageIdentifier, StorageKey, StorageProxyMap, StorageType,
};

fn own() -> ServoUrl {
    ServoUrl::parse("http://www.own.example/page.html").expect("an address")
}

/// A process that holds one site, and runs the script event loop `event_loop`, and has a number
/// of its own from the system.
fn running(event_loop: ScriptEventLoopId) -> Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    record.hold_url(&own());
    record.set_event_loop(event_loop);
    record.set_process_id(unique_process_id());
    record
}

/// A number that no other test's process has: the names of the memory profiler are for the whole
/// first process.
fn unique_process_id() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1_000_000);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The name of the system reporter that `record`'s process makes.
fn system_name(record: &ProcessRecord) -> String {
    format!(
        "system-content-{}",
        record.process_id().expect("the process has a number")
    )
}

/// A name that no other test uses: the names of the memory profiler are for the whole first
/// process.
fn unique_name(prefix: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    format!("{prefix}{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn reporter() -> Reporter {
    Reporter(GenericCallback::new(|_| {}).expect("a callback"))
}

fn register(name: &str) -> mem::ProfilerMsg {
    mem::ProfilerMsg::RegisterReporter(name.to_owned(), reporter())
}

fn unregister(name: &str) -> mem::ProfilerMsg {
    mem::ProfilerMsg::UnregisterReporter(name.to_owned())
}

fn report() -> mem::ProfilerMsg {
    let (callback, _port) = GenericCallback::new_blocking().expect("a callback");
    mem::ProfilerMsg::Report(callback)
}

// ---------------------------------------------------------------------------------------------
// Check 30: the threads of the first process that a request for a bottle starts.

/// The tests that start threads of the gate and count them take turns.
static BOTTLE_THREADS: Mutex<()> = Mutex::new(());

fn obtain_bottle() -> (
    ClientStorageThreadMessage,
    GenericReceiver<Result<StorageProxyMap, String>>,
) {
    let (sender, receiver) = channel().expect("a channel");
    (
        ClientStorageThreadMessage::ObtainBottleMap {
            storage_type: StorageType::Local,
            webview: None,
            storage_key: StorageKey::new(own().origin()).expect("a storage key"),
            storage_identifier: StorageIdentifier::LocalStorage,
            sender,
        },
        receiver,
    )
}

/// How many threads of this program are named `name` (Linux: each thread's name is in
/// `/proc/self/task/<id>/comm`).
#[cfg(target_os = "linux")]
fn threads_named(name: &str) -> usize {
    std::fs::read_dir("/proc/self/task")
        .expect("the threads of this program")
        .filter_map(Result::ok)
        .filter(|task| {
            std::fs::read_to_string(task.path().join("comm"))
                .is_ok_and(|comm| comm.trim_end() == name)
        })
        .count()
}

/// Wait until `threads_named("Gate:bottle") - before` is `expected`. A thread is counted as a
/// request a moment before it ends, and its name is set a moment after it starts, so the figure
/// is steady only after a short wait.
#[cfg(target_os = "linux")]
fn wait_for_bottle_threads(before: usize, expected: usize, what: &str) {
    wait_until(what, || {
        threads_named("Gate:bottle").saturating_sub(before) == expected
    });
    // And it stays so: a thread past the limit would show here.
    thread::sleep(Duration::from_millis(50));
    assert_eq!(threads_named("Gate:bottle") - before, expected, "{what}");
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "waited for {what} for 10 seconds"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// Check 30, through the gate that the process is given: `ObtainBottleMap` starts a thread of the
/// first process that waits for the answer, and a process may have only
/// `MOST_PENDING_BOTTLE_REQUESTS` of them at a time. The client-storage thread of this test never
/// answers, which is the worst case: the threads would then wait for ever.
#[test]
#[cfg(target_os = "linux")]
fn check_30_obtain_bottle_map_cannot_start_unbounded_threads_of_the_first_process() {
    use std::sync::mpsc;

    use preck_broker::{MOST_PENDING_BOTTLE_REQUESTS, admit_storage_threads};
    use servo_base::generic_channel::GenericSend;
    use storage_traits::StorageThreads;
    use storage_traits::client_storage::ClientStorageThreadHandle;

    let _alone = BOTTLE_THREADS.lock().unwrap_or_else(|e| e.into_inner());
    let record = running(ScriptEventLoopId::new());
    let (client_storage, client_storage_port) =
        channel::<ClientStorageThreadMessage>().expect("a channel");
    // The other three channels are not used.
    let (idb, _a) = channel().expect("a channel");
    let (web, _b) = channel().expect("a channel");
    let (cache, _c) = channel().expect("a channel");
    let threads = admit_storage_threads(
        &record,
        &StorageThreads::new(client_storage, idb, web, cache),
    );

    let to_gate: GenericSender<ClientStorageThreadMessage> = GenericSend::sender(&threads);

    // What reaches the client-storage thread is kept, with the senders of the answers: the
    // thread of the stand-in does not answer.
    let (kept, kept_port) = mpsc::channel();
    let _stand_in = thread::spawn(move || {
        while let Ok(message) = client_storage_port.recv() {
            let _ = kept.send(message);
        }
    });

    // Threads of an earlier test (they are counted by name, and a thread ends a moment after its
    // request does).
    wait_until("the threads of earlier tests to end", || {
        threads_named("Gate:bottle") == 0
    });
    let before = threads_named("Gate:bottle");
    let asked = MOST_PENDING_BOTTLE_REQUESTS * 8;
    let mut receivers = Vec::new();
    for _ in 0..asked {
        let (message, receiver) = obtain_bottle();
        receivers.push(receiver);
        to_gate.send(message).expect("the gate takes the message");
    }

    // Everything past the limit is refused at the gate.
    wait_until("the gate to have read every request", || {
        record.refused() == asked - MOST_PENDING_BOTTLE_REQUESTS
    });
    assert_eq!(
        record.pending_bottle_requests(),
        MOST_PENDING_BOTTLE_REQUESTS
    );
    wait_for_bottle_threads(
        before,
        MOST_PENDING_BOTTLE_REQUESTS,
        "one thread for each request that was passed on, and none for the others",
    );
    let mut passed = Vec::new();
    for _ in 0..MOST_PENDING_BOTTLE_REQUESTS {
        passed.push(
            kept_port
                .recv_timeout(Duration::from_secs(10))
                .expect("a passed request"),
        );
    }
    assert!(kept_port.recv_timeout(Duration::from_millis(200)).is_err());
    assert!(
        record
            .refusals()
            .iter()
            .all(|refusal| refusal.message == "ObtainBottleMap" &&
                refusal.channel == "client-storage"),
        "{:?}",
        record.refusals()
    );

    drop(receivers);

    // When the client-storage thread answers, the thread of the gate ends and the process may ask
    // again.
    for message in passed.drain(..MOST_PENDING_BOTTLE_REQUESTS / 2) {
        let ClientStorageThreadMessage::ObtainBottleMap { sender, .. } = message else {
            panic!("a request for a bottle");
        };
        let (handle, _port) = channel().expect("a channel");
        sender
            .send(Ok(StorageProxyMap {
                bottle_id: 1,
                handle: ClientStorageThreadHandle::new(handle),
            }))
            .expect("the answer is taken");
    }
    wait_until("the answered threads to end", || {
        record.pending_bottle_requests() == MOST_PENDING_BOTTLE_REQUESTS / 2
    });
    wait_for_bottle_threads(
        before,
        MOST_PENDING_BOTTLE_REQUESTS / 2,
        "the threads of the answered requests ended, and no others",
    );
    let (message, _receiver) = obtain_bottle();
    to_gate.send(message).expect("the gate takes it");
    assert!(
        kept_port.recv_timeout(Duration::from_secs(10)).is_ok(),
        "a request after the others were answered is passed on"
    );

    // A client-storage thread that goes away ends the threads that wait for it.
    drop(passed);
    wait_until("the threads of dropped requests to end", || {
        record.pending_bottle_requests() <= 1
    });
}

/// Check 30, the bottles that a process was given: not more than `MOST_BOTTLES`.
#[test]
fn check_30_a_process_is_given_a_bounded_number_of_bottles() {
    let _alone = BOTTLE_THREADS.lock().unwrap_or_else(|e| e.into_inner());
    let record = running(ScriptEventLoopId::new());
    let (message, _receiver) = obtain_bottle();
    assert!(
        storage::client_storage_rule(&record, message).is_some(),
        "the first is passed on"
    );
    for bottle in 0..MOST_BOTTLES as i64 {
        record.grant_bottle(bottle);
    }
    assert_eq!(record.bottles_held(), MOST_BOTTLES);
    let (message, receiver) = obtain_bottle();
    assert!(storage::client_storage_rule(&record, message).is_none());
    assert!(
        record
            .refusals()
            .last()
            .is_some_and(|refusal| refusal.reason.contains(&format!("{MOST_BOTTLES} bottles"))),
        "{:?}",
        record.refusals()
    );
    assert!(receiver.try_recv_timeout(Duration::from_millis(1)).is_err());
}

// ---------------------------------------------------------------------------------------------
// Check 31: the memory profiler.

/// Every message of the memory profiler, one by one (4 of 4).
#[test]
fn check_31_the_memory_profiler_takes_a_content_process_reporters_and_nothing_else() {
    let loop_id = ScriptEventLoopId::new();
    let record = running(loop_id);

    // `Exit` and `Report` are the first process's own.
    for (name, message) in [("Exit", mem::ProfilerMsg::Exit), ("Report", report())] {
        let refused = check_memory(&record, &message).expect_err("the first process's own");
        assert_eq!(refused.message, name);
        assert!(refused.reason.contains("only the first process"));
    }

    // A reporter of a content process, by the name that it is made with.
    let own_script = format!("script-reporter-{loop_id:?}");
    let system = system_name(&record);
    let dedicated = unique_name("dedicated-worker-reporter-");
    for name in [&own_script, &system, &dedicated] {
        assert!(
            check_memory(&record, &register(name)).is_ok(),
            "{name} is a reporter of a content process"
        );
    }

    // Names that are not: the first process's own reporters, a number that is not one, the
    // script thread of another process, a name with a path in it, a name that is too long.
    let other_loop = ScriptEventLoopId::new();
    for name in [
        "system-main".to_owned(),
        "system-fonts".to_owned(),
        "paint".to_owned(),
        "canvas".to_owned(),
        String::new(),
        "system-content-".to_owned(),
        "system-content-12ab".to_owned(),
        format!("system-content-{}", "1".repeat(11)),
        format!("script-reporter-{other_loop:?}"),
        "script-reporter-".to_owned(),
        "dedicated-worker-reporter-".to_owned(),
        "dedicated-worker-reporter-a/b".to_owned(),
        format!("dedicated-worker-reporter-{}", "a".repeat(200)),
        "web-storage-1".to_owned(),
    ] {
        let refused = check_memory(&record, &register(&name))
            .expect_err(&format!("{name:?} is not a name of a content process"));
        assert_eq!(refused.message, "RegisterReporter", "{name:?}");
    }
    // A process that runs no script event loop has no script reporter.
    let worker_manager = ProcessRecord::quiet("manager");
    assert!(check_memory(&worker_manager, &register(&own_script)).is_err());
}

#[test]
fn check_31_a_reporter_is_registered_once_and_unregistered_only_by_the_process_that_made_it() {
    let record = running(ScriptEventLoopId::new());
    let other = running(ScriptEventLoopId::new());
    let name = unique_name("dedicated-worker-reporter-");

    // `UnregisterReporter` takes any reporter away by its name: not one that it did not register.
    assert!(check_memory(&record, &unregister(&name)).is_err());
    assert!(check_memory(&record, &unregister("system-main")).is_err());
    assert!(mem_rule(&record, unregister("system-main")).is_none());

    assert!(mem_rule(&record, register(&name)).is_some());
    assert!(record.holds_reporter(&name));
    // The memory profiler panics at a second registration of a name, and ends all reporting. The
    // same name from the same process or from another is refused here.
    assert!(check_memory(&record, &register(&name)).is_err());
    assert!(mem_rule(&record, register(&name)).is_none());
    assert!(mem_rule(&other, register(&name)).is_none());
    assert!(
        other
            .refusals()
            .last()
            .is_some_and(|refusal| refusal.reason.contains("registered already")),
        "{:?}",
        other.refusals()
    );
    // The other process may not take it away.
    assert!(mem_rule(&other, unregister(&name)).is_none());
    assert!(record.holds_reporter(&name));
    // Its own process may, and the name is free again.
    assert!(mem_rule(&record, unregister(&name)).is_some());
    assert!(!record.holds_reporter(&name));
    assert!(mem_rule(&other, register(&name)).is_some());
}

fn mem_rule(record: &Arc<ProcessRecord>, message: mem::ProfilerMsg) -> Option<mem::ProfilerMsg> {
    preck_broker::profilers::memory_rule(record, message)
}

/// A process registers the system reporter of its own number, and no other: a process that took
/// the name of one that is not started yet would leave that one without.
#[test]
fn check_31_a_process_registers_the_system_reporter_of_its_own_number_and_no_other() {
    let record = running(ScriptEventLoopId::new());
    let own = record.process_id().expect("a number");
    let neighbour_number = unique_process_id();

    for number in [
        format!("{}", own + 1),
        format!("{}", own - 1),
        "0".to_owned(),
        "1".to_owned(),
        format!("0{own}"),
        neighbour_number.to_string(),
    ] {
        let name = format!("system-content-{number}");
        let refused = check_memory(&record, &register(&name)).expect_err(&format!(
            "{name} is not the system reporter of this process"
        ));
        assert_eq!(refused.message, "RegisterReporter");
        assert!(
            refused.reason.contains("not the system reporter"),
            "{}",
            refused.reason
        );
        assert!(mem_rule(&record, register(&name)).is_none(), "{name}");
        assert!(!record.holds_reporter(&name));
    }

    // The process that has that number is not left without by the attempts above.
    let neighbour = ProcessRecord::quiet("neighbour");
    neighbour.set_process_id(neighbour_number);
    let neighbours = format!("system-content-{neighbour_number}");
    assert!(mem_rule(&neighbour, register(&neighbours)).is_some());
    assert_eq!(neighbour.refused(), 0);

    assert!(mem_rule(&record, register(&system_name(&record))).is_some());
}

/// The process may send before the constellation has returned from starting it and told the
/// record its number: the gate waits for the number, and refuses when there will be none.
#[test]
fn check_31_the_system_reporter_waits_for_the_number_of_the_process_and_is_refused_without_one() {
    let starting = ProcessRecord::quiet("starting");
    starting.hold_url(&own());
    let (profiler, port) = channel::<mem::ProfilerMsg>().expect("a channel");
    let gated = admit_memory_profiler(&starting, &mem::ProfilerChan(profiler));
    let number = unique_process_id();
    let name = format!("system-content-{number}");

    gated.send(register(&name));
    assert!(
        port.try_recv_timeout(Duration::from_millis(300)).is_err(),
        "nothing passes before the record has the number"
    );
    starting.set_process_id(number);
    let passed = port
        .try_recv_timeout(Duration::from_secs(10))
        .map_err(|_| "nothing arrived")
        .expect("the registration, once the number is known");
    assert!(matches!(passed, mem::ProfilerMsg::RegisterReporter(ref n, _) if *n == name));
    assert_eq!(starting.refused(), 0);

    // A record that was closed without a number (the process was never started): at once.
    let lost = ProcessRecord::quiet("lost");
    lost.close();
    let began = Instant::now();
    let refused = check_memory(&lost, &register(&format!("system-content-{}", number + 1)))
        .expect_err("a process that has no number has no system reporter");
    assert!(
        refused.reason.contains("does not know"),
        "{}",
        refused.reason
    );
    assert!(began.elapsed() < Duration::from_secs(5));
}

/// The number of a process that was collected goes to a later process: its name is let go.
#[test]
fn check_31_the_system_reporter_name_is_let_go_when_the_process_is_collected() {
    let number = unique_process_id();
    let name = format!("system-content-{number}");
    let first = ProcessRecord::quiet("first");
    first.set_process_id(number);
    assert!(mem_rule(&first, register(&name)).is_some());

    // The system gives the number again.
    let second = ProcessRecord::quiet("second");
    second.set_process_id(number);
    assert!(mem_rule(&second, register(&name)).is_none());
    assert!(
        second
            .refusals()
            .last()
            .is_some_and(|refusal| refusal.reason.contains("registered already")),
        "{:?}",
        second.refusals()
    );

    // The constellation collects the first process: it takes the reporter out of the profiler and
    // lets the name go.
    preck_broker::profilers::release_reporter_name(&name);
    assert!(mem_rule(&second, register(&name)).is_some());
}

#[test]
fn check_31_a_process_registers_a_bounded_number_of_reporters() {
    let record = running(ScriptEventLoopId::new());
    // A page needs a system reporter, a script reporter and one for each live worker.
    const { assert!(preck_broker::MOST_REPORTERS <= 64) };
    let prefix = unique_name("dedicated-worker-reporter-w");
    for index in 0..preck_broker::MOST_REPORTERS {
        assert!(
            mem_rule(&record, register(&format!("{prefix}-{index}"))).is_some(),
            "reporter {index}"
        );
    }
    assert!(mem_rule(&record, register(&format!("{prefix}-more"))).is_none());
    let limit = format!("registered {} reporters", preck_broker::MOST_REPORTERS);
    assert!(
        record
            .refusals()
            .last()
            .is_some_and(|refusal| refusal.reason.contains(&limit)),
        "{:?}",
        record.refusals()
    );
}

/// The constellation collects a process: every reporter it registered is taken out of the
/// profiler (each is a descriptor of the first process), and the names go, so that a later
/// process may have them; and nothing is registered for it afterwards.
#[test]
fn check_31_the_reporters_of_a_collected_process_are_all_unregistered() {
    let record = running(ScriptEventLoopId::new());
    let worker = unique_name("dedicated-worker-reporter-collected");
    let mut names = vec![
        system_name(&record),
        format!("script-reporter-{:?}", record.event_loop().expect("a loop")),
        worker.clone(),
        unique_name("shared-worker-reporter-collected"),
    ];
    for name in &names {
        assert!(mem_rule(&record, register(name)).is_some(), "{name}");
    }

    let (profiler, port) = channel::<mem::ProfilerMsg>().expect("a channel");
    preck_broker::profilers::unregister_reporters(&record, &mem::ProfilerChan(profiler));

    let mut told = Vec::new();
    while let Ok(message) = port.try_recv_timeout(Duration::from_millis(300)) {
        match message {
            mem::ProfilerMsg::UnregisterReporter(name) => told.push(name),
            other => panic!("only unregistrations are sent: {other:?}"),
        }
    }
    told.sort();
    names.sort();
    assert_eq!(told, names, "the profiler is told of every reporter");
    for name in &names {
        assert!(!record.holds_reporter(name), "{name}");
    }

    // The names are free: another process may register them.
    let other = running(ScriptEventLoopId::new());
    assert!(mem_rule(&other, register(&worker)).is_some());
    // And nothing more is registered for the collected process, which cannot answer: a
    // registration that was on its way is dropped, and not counted.
    let late = unique_name("dedicated-worker-reporter-late");
    assert!(mem_rule(&record, register(&late)).is_none());
    assert!(!record.holds_reporter(&late));
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
    assert!(
        mem_rule(&other, register(&late)).is_some(),
        "the name is free"
    );
}

/// The same, when the process is collected after the gate has read the message and before the
/// rule has taken it.
#[test]
fn check_31_a_registration_that_meets_the_collection_in_the_rule_is_dropped_and_not_counted() {
    let record = running(ScriptEventLoopId::new());
    record.close();
    let name = unique_name("dedicated-worker-reporter-meets");
    assert!(mem_rule(&record, register(&name)).is_none());
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
    assert!(mem_rule(&record, unregister(&name)).is_none());
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
}

/// The order of issue #738, through the process's own gate: the process registers, ends, and the
/// constellation collects it before the gate has read the `UnregisterReporter` that the process
/// sent as it ended. That message is honest: it is not counted, and it does not reach the
/// profiler, where the name may be another process's by then.
#[test]
fn check_31_a_late_unregistration_of_a_collected_reporter_is_dropped_and_not_counted() {
    let record = running(ScriptEventLoopId::new());
    let other = running(ScriptEventLoopId::new());
    let name = unique_name("dedicated-worker-reporter-late");
    let (profiler, port) = channel::<mem::ProfilerMsg>().expect("a channel");
    let profiler = mem::ProfilerChan(profiler);
    let gated = admit_memory_profiler(&record, &profiler);
    let next = || port.try_recv_timeout(Duration::from_secs(10)).ok();

    gated.send(register(&name));
    assert!(matches!(
        next(),
        Some(mem::ProfilerMsg::RegisterReporter(..))
    ));
    preck_broker::profilers::unregister_reporters(&record, &profiler);
    assert!(matches!(
        next(),
        Some(mem::ProfilerMsg::UnregisterReporter(_))
    ));
    assert!(mem_rule(&other, register(&name)).is_some());

    gated.send(unregister(&name));
    // The gate reads in order: once this is refused, the one before has been read.
    gated.send(mem::ProfilerMsg::Exit);
    let began = Instant::now();
    while !record.refusals().iter().any(|r| r.message == "Exit") {
        assert!(began.elapsed() < Duration::from_secs(10), "the gate reads");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());
    assert!(
        port.try_recv_timeout(Duration::from_millis(300)).is_err(),
        "nothing reaches the profiler"
    );
    // The name is still the other process's.
    assert!(other.holds_reporter(&name));
    let third = running(ScriptEventLoopId::new());
    assert!(mem_rule(&third, register(&name)).is_none());
}

/// A collected process is excused only for what the collection took out, once for each name.
#[test]
fn check_31_a_collected_process_may_not_unregister_what_it_did_not_hold() {
    let record = running(ScriptEventLoopId::new());
    let other = running(ScriptEventLoopId::new());
    let held = unique_name("dedicated-worker-reporter-held");
    let given_up = unique_name("dedicated-worker-reporter-given-up");
    let others = unique_name("dedicated-worker-reporter-others");
    assert!(mem_rule(&record, register(&held)).is_some());
    assert!(mem_rule(&record, register(&given_up)).is_some());
    assert!(mem_rule(&record, unregister(&given_up)).is_some());
    assert!(mem_rule(&other, register(&others)).is_some());

    let (profiler, _port) = channel::<mem::ProfilerMsg>().expect("a channel");
    preck_broker::profilers::unregister_reporters(&record, &mem::ProfilerChan(profiler));

    for name in ["system-main", &others, &given_up] {
        let before = record.refused();
        assert!(check_memory(&record, &unregister(name)).is_err(), "{name}");
        assert!(mem_rule(&record, unregister(name)).is_none(), "{name}");
        assert_eq!(record.refused(), before + 1, "{name}");
    }
    assert!(other.holds_reporter(&others));

    let before = record.refused();
    assert!(check_memory(&record, &unregister(&held)).is_ok());
    assert!(mem_rule(&record, unregister(&held)).is_none());
    assert_eq!(record.refused(), before);
    // The process sends one for each registration: a second one is not an honest one.
    assert!(mem_rule(&record, unregister(&held)).is_none());
    assert_eq!(record.refused(), before + 1);
}

/// `close` wakes a gate that waits for the number of the process: the process was never started,
/// and nothing will tell the record. Without the wake the gate waits its whole time.
#[test]
fn check_31_closing_the_record_ends_the_wait_for_the_number_of_the_process() {
    let starting = ProcessRecord::quiet("starting");
    starting.hold_url(&own());
    let (profiler, _port) = channel::<mem::ProfilerMsg>().expect("a channel");
    let gated = admit_memory_profiler(&starting, &mem::ProfilerChan(profiler));
    gated.send(register(&format!("system-content-{}", unique_process_id())));
    thread::sleep(Duration::from_millis(300));
    assert_eq!(starting.refused(), 0, "the gate waits for the number");

    starting.close();
    let began = Instant::now();
    while starting.refused() == 0 && began.elapsed() < Duration::from_secs(4) {
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        starting.refused(),
        1,
        "refused at once when the record is closed, not after the wait of the gate"
    );
}

/// Check 31 through the gate: the profiler thread of the first process, a stand-in, reads only
/// what the rule passed on.
#[test]
fn check_31_the_memory_profiler_of_the_first_process_reads_only_what_the_gate_passes() {
    let loop_id = ScriptEventLoopId::new();
    let record = running(loop_id);
    let (profiler, port) = channel::<mem::ProfilerMsg>().expect("a channel");
    let gated = admit_memory_profiler(&record, &mem::ProfilerChan(profiler));
    let name = system_name(&record);

    gated.send(mem::ProfilerMsg::Exit);
    gated.send(report());
    gated.send(register("system-main"));
    gated.send(unregister("system-main"));
    gated.send(register(&name));
    gated.send(unregister(&name));
    // The order of the gate's messages is the order sent: what passed is the last two.
    let first = port
        .try_recv_timeout(Duration::from_secs(10))
        .map_err(|_| "nothing arrived")
        .expect("a message");
    assert!(matches!(first, mem::ProfilerMsg::RegisterReporter(ref n, _) if *n == name));
    let second = port
        .try_recv_timeout(Duration::from_secs(10))
        .map_err(|_| "nothing arrived")
        .expect("a message");
    assert!(matches!(second, mem::ProfilerMsg::UnregisterReporter(ref n) if *n == name));
    assert!(port.try_recv_timeout(Duration::from_millis(200)).is_err());
    assert_eq!(record.refused(), 4);
}

// ---------------------------------------------------------------------------------------------
// Check 31: the time profiler.

fn time_message() -> time::ProfilerMsg {
    time::ProfilerMsg::Time(
        (ProfilerCategory::Painting, None),
        (CrossProcessInstant::now(), CrossProcessInstant::now()),
    )
}

/// Every message of the time profiler, one by one (5 of 5).
#[test]
fn check_31_the_time_profiler_takes_what_a_content_process_times_and_nothing_else() {
    let record = running(ScriptEventLoopId::new());
    assert!(check_time(&record, &time_message()).is_ok());
    assert!(check_time(&record, &time::ProfilerMsg::BlockedLayoutQuery("a".into())).is_ok());

    let (data, _data_port) = channel().expect("a channel");
    let (exit, _exit_port) = channel().expect("a channel");
    for (name, message) in [
        (
            "Get",
            time::ProfilerMsg::Get((ProfilerCategory::Painting, None), data),
        ),
        ("Print", time::ProfilerMsg::Print),
        ("Exit", time::ProfilerMsg::Exit(exit)),
    ] {
        let refused = check_time(&record, &message).expect_err("the first process's own");
        assert_eq!(refused.message, name);
        assert!(refused.reason.contains("only the first process"));
    }
}

#[test]
fn check_31_the_time_profiler_of_the_first_process_reads_only_what_the_gate_passes() {
    let record = running(ScriptEventLoopId::new());
    let (profiler, port) = channel::<time::ProfilerMsg>().expect("a channel");
    let gated = admit_time_profiler(&record, &time::ProfilerChan(Some(profiler)));
    let (exit, _exit_port) = channel().expect("a channel");
    gated.send(time::ProfilerMsg::Exit(exit));
    gated.send(time::ProfilerMsg::Print);
    gated.send(time_message());
    assert!(matches!(
        port.try_recv_timeout(Duration::from_secs(10)),
        Ok(time::ProfilerMsg::Time(..))
    ));
    assert!(port.try_recv_timeout(Duration::from_millis(200)).is_err());
    assert_eq!(record.refused(), 2);

    // A browser that was not started to profile has no time profiler: nothing to gate.
    assert!(
        admit_time_profiler(&record, &time::ProfilerChan(None))
            .0
            .is_none()
    );
}

// ---------------------------------------------------------------------------------------------
// Check 31: the hang monitor.

fn alert(event_loop: ScriptEventLoopId, permanent: bool) -> HangAlert {
    let component = MonitoredComponentId(event_loop, MonitoredComponentType::Script);
    let annotation = HangAnnotation::Script(ScriptHangAnnotation::Functional);
    if permanent {
        HangAlert::Permanent(component, annotation, None)
    } else {
        HangAlert::Transient(component, annotation)
    }
}

/// Both alerts (2 of 2): a process speaks for its own script event loop.
#[test]
fn check_31_a_hang_alert_names_the_script_event_loop_of_the_process_that_sent_it() {
    let own = ScriptEventLoopId::new();
    let record = running(own);
    for permanent in [false, true] {
        assert!(check_hang(&record, &alert(own, permanent)).is_ok());
        let refused = check_hang(&record, &alert(TEST_SCRIPT_EVENT_LOOP_ID, permanent))
            .expect_err("the hang of another process's page");
        assert_eq!(
            refused.message,
            if permanent { "Permanent" } else { "Transient" }
        );
        assert!(refused.reason.contains("it runs"), "{}", refused.reason);
    }
    // A process that runs no script event loop has none to report.
    let manager = ProcessRecord::quiet("manager");
    assert!(check_hang(&manager, &alert(own, false)).is_err());
    assert!(check_hang(&manager, &alert(own, true)).is_err());
}

#[test]
fn check_31_hang_alerts_are_few_and_reach_the_constellation_through_the_gate() {
    let own = ScriptEventLoopId::new();
    let record = running(own);
    let (constellation, port) = channel::<HangAlert>().expect("a channel");
    let gated = admit_hang_monitor(&record, constellation);

    gated
        .send(alert(TEST_SCRIPT_EVENT_LOOP_ID, true))
        .expect("sent");
    for _ in 0..MOST_HANG_ALERTS + 10 {
        gated.send(alert(own, false)).expect("sent");
    }
    for _ in 0..MOST_HANG_ALERTS {
        assert!(matches!(
            port.try_recv_timeout(Duration::from_secs(10)),
            Ok(HangAlert::Transient(..))
        ));
    }
    assert!(port.try_recv_timeout(Duration::from_millis(300)).is_err());
    // One for another process's page and ten past the limit.
    assert_eq!(record.refused(), 11);
    never_ends::never_ends(&record, || {
        assert!(preck_broker::profilers::hang_rule(&record, alert(own, false)).is_none());
    });
}

/// Check 50: bottles.
#[test]
fn check_50_a_page_that_asks_for_too_many_bottles_does_not_end_its_process() {
    let _alone = BOTTLE_THREADS.lock().unwrap_or_else(|e| e.into_inner());
    let record = running(ScriptEventLoopId::new());
    let ask = || {
        let (message, receiver) = obtain_bottle();
        let passed = preck_broker::storage::client_storage_rule(&record, message);
        (passed, receiver)
    };
    // Kept unanswered: each holds one of the first process's threads.
    let unanswered: Vec<_> = (0..preck_broker::MOST_PENDING_BOTTLE_REQUESTS)
        .map(|_| ask())
        .collect();
    never_ends::never_ends(&record, || assert!(ask().0.is_none()));
    drop(unanswered);
}

#[path = "support/never_ends.rs"]
mod never_ends;

// ---------------------------------------------------------------------------------------------
// Check 31: the request for a pipeline namespace.

/// The rate, at the pace of a test: three in a window of 700 ms.
const SLOW: NamespaceRate = NamespaceRate {
    most: 3,
    window: Duration::from_millis(700),
};

fn namespace_request() -> (
    PipelineNamespaceRequest,
    GenericReceiver<PipelineNamespaceId>,
) {
    let (reply, port) = channel::<PipelineNamespaceId>().expect("a channel");
    (PipelineNamespaceRequest(reply), port)
}

/// The constellation, a stand-in: it gives the next number to each request it reads. It counts
/// how many it gave.
fn constellation_of_numbers() -> (GenericSender<PipelineNamespaceRequest>, Arc<AtomicU32>) {
    let (constellation, port) = channel::<PipelineNamespaceRequest>().expect("a channel");
    let given = Arc::new(AtomicU32::new(0));
    {
        let given = Arc::clone(&given);
        thread::spawn(move || {
            while let Ok(PipelineNamespaceRequest(reply)) = port.recv() {
                let number = given.fetch_add(1, Ordering::Relaxed) + 2;
                let _ = reply.send(PipelineNamespaceId(number));
            }
        });
    }
    (constellation, given)
}

/// The same stand-in behind [`admit_namespace_requests`], which says whose each request is.
fn constellation_of_named_numbers() -> (crossbeam_channel::Sender<NamespaceAsked>, Arc<AtomicU32>) {
    let (constellation, port) = crossbeam_channel::unbounded::<NamespaceAsked>();
    let given = Arc::new(AtomicU32::new(0));
    {
        let given = Arc::clone(&given);
        thread::spawn(move || {
            while let Ok((_, Ok(PipelineNamespaceRequest(reply)))) = port.recv() {
                let number = given.fetch_add(1, Ordering::Relaxed) + 2;
                let _ = reply.send(PipelineNamespaceId(number));
            }
        });
    }
    (constellation, given)
}

/// A request over the rate is held until the window allows it, and then passed on: not dropped,
/// not refused, and not counted as refused.
#[test]
fn check_31_a_request_over_the_rate_is_held_until_the_window_allows_it() {
    let record = running(ScriptEventLoopId::new());
    assert!(check_namespace(&record, SLOW).is_ok());
    let (constellation, given) = constellation_of_numbers();
    let gated = namespace_gate_at(SLOW, MOST_HELD_NAMESPACE_REQUESTS, &record, constellation);

    let began = Instant::now();
    let mut ports = Vec::new();
    for _ in 0..SLOW.most {
        let (request, port) = namespace_request();
        gated.send(request).expect("the gate takes it");
        ports.push(port);
    }
    for (index, port) in ports.iter().enumerate() {
        port.try_recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("request {index} is answered"));
    }
    assert!(
        began.elapsed() < SLOW.window / 2,
        "the first {} are not held",
        SLOW.most
    );

    // Looking uses nothing up, and says how long.
    let wait = check_namespace(&record, SLOW).expect_err("over the rate");
    assert!(wait > Duration::ZERO && wait <= SLOW.window, "{wait:?}");
    assert!(check_namespace(&record, SLOW).is_err());

    // The next is held until the oldest one has left the window, and then passed on.
    let (request, port) = namespace_request();
    gated.send(request).expect("the gate takes it");
    assert!(
        port.try_recv_timeout(SLOW.window / 4).is_err(),
        "held, not answered at once"
    );
    port.try_recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| panic!("answered once the window allows it"));
    assert!(
        began.elapsed() >= SLOW.window,
        "held for the window: {:?}",
        began.elapsed()
    );
    assert_eq!(given.load(Ordering::Relaxed) as usize, SLOW.most + 1);
    assert_eq!(record.refused(), 0);
}

/// A request that is held for a process that is gone is dropped (its reply channel closes: nobody
/// waits for ever), and the gate's thread ends.
#[test]
fn check_31_a_held_request_of_a_process_that_is_gone_is_dropped() {
    let record = running(ScriptEventLoopId::new());
    let slowest = NamespaceRate {
        most: 1,
        window: Duration::from_secs(600),
    };
    let (constellation, given) = constellation_of_numbers();
    let gated = namespace_gate_at(
        slowest,
        MOST_HELD_NAMESPACE_REQUESTS,
        &record,
        constellation,
    );
    let (first, first_port) = namespace_request();
    gated.send(first).expect("the gate takes it");
    first_port
        .try_recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| panic!("the first is answered"));

    let (held, held_port) = namespace_request();
    gated.send(held).expect("the gate takes it");
    assert!(
        matches!(
            held_port.try_recv_timeout(Duration::from_millis(400)),
            Err(TryReceiveError::Empty)
        ),
        "held while the process is there"
    );
    record.close();
    // The gate looks again within 200 ms: it drops what it holds, so the channel closes.
    assert!(
        matches!(
            held_port.try_recv_timeout(Duration::from_secs(5)),
            Err(TryReceiveError::ReceiveError(ReceiveError::Disconnected))
        ),
        "dropped once the process is gone"
    );
    assert_eq!(given.load(Ordering::Relaxed), 1);
}

#[test]
fn check_31_the_constellation_gives_numbers_at_the_rate_the_gate_allows() {
    let record = running(ScriptEventLoopId::new());
    let (constellation, given) = constellation_of_named_numbers();
    let gated: GenericSender<PipelineNamespaceRequest> =
        admit_namespace_requests(&record, constellation);
    let (reply, answers) = channel::<PipelineNamespaceId>().expect("a channel");
    let most = NAMESPACE_RATE.most;
    // One request in flight at a time, as an honest process has: the rate's worth is given at
    // once, and the next is held.
    for _ in 0..most {
        gated
            .send(PipelineNamespaceRequest(reply.clone()))
            .expect("the gate takes it");
        answers
            .try_recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("an answer"));
    }
    gated
        .send(PipelineNamespaceRequest(reply))
        .expect("the gate takes it");
    assert!(
        answers
            .try_recv_timeout(Duration::from_millis(500))
            .is_err()
    );
    assert_eq!(given.load(Ordering::Relaxed) as usize, most);
    assert_eq!(record.refused(), 0);
    // The process goes: what is still held ends with it.
    record.close();
}

/// A burst that the gate can hold is answered after the window, all of it, in order; what it
/// cannot hold is refused and counted.
#[test]
fn check_31_a_burst_over_the_rate_is_answered_after_the_window() {
    let record = running(ScriptEventLoopId::new());
    let (constellation, given) = constellation_of_numbers();
    let gated = namespace_gate_at(SLOW, MOST_HELD_NAMESPACE_REQUESTS, &record, constellation);
    let (reply, answers) = channel::<PipelineNamespaceId>().expect("a channel");
    let began = Instant::now();
    let burst = SLOW.most + MOST_HELD_NAMESPACE_REQUESTS;
    for _ in 0..burst {
        gated
            .send(PipelineNamespaceRequest(reply.clone()))
            .expect("the gate takes it");
    }
    for index in 0..SLOW.most {
        answers
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("answer {index} of the first window"));
    }
    assert!(
        began.elapsed() < SLOW.window,
        "the first window's worth comes at once"
    );
    for index in SLOW.most..burst {
        answers
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("answer {index}, after the window"));
    }
    assert!(
        began.elapsed() >= SLOW.window,
        "the rest after a window: {:?}",
        began.elapsed()
    );
    assert!(
        answers
            .try_recv_timeout(Duration::from_millis(300))
            .is_err()
    );
    assert_eq!(given.load(Ordering::Relaxed) as usize, burst);
    assert_eq!(record.refused(), 0);
}

/// What the Senior's second round found: while the gate held one request, every further one waited
/// in a queue that had no end, and each kept a descriptor of the first process. Now the gate keeps
/// reading, holds [`MOST_HELD_NAMESPACE_REQUESTS`] and refuses the rest, counted. (The
/// descriptors are counted in `tests/namespace_descriptors.rs`.)
#[test]
fn check_31_the_requests_beyond_the_held_few_are_refused_and_counted() {
    let record = running(ScriptEventLoopId::new());
    let (constellation, given) = constellation_of_numbers();
    let gated = namespace_gate_at(SLOW, MOST_HELD_NAMESPACE_REQUESTS, &record, constellation);
    let (reply, answers) = channel::<PipelineNamespaceId>().expect("a channel");
    let extra = 20;
    for _ in 0..SLOW.most + MOST_HELD_NAMESPACE_REQUESTS + extra {
        gated
            .send(PipelineNamespaceRequest(reply.clone()))
            .expect("the gate takes it");
    }
    wait_until("the extra requests are refused", || {
        record.refused() == extra
    });
    let mut numbers = 0;
    while answers.try_recv_timeout(Duration::from_secs(4)).is_ok() {
        numbers += 1;
    }
    assert_eq!(numbers, SLOW.most + MOST_HELD_NAMESPACE_REQUESTS);
    assert_eq!(
        given.load(Ordering::Relaxed) as usize,
        SLOW.most + MOST_HELD_NAMESPACE_REQUESTS
    );
    assert_eq!(record.refused(), extra);
    let refusals = record.refusals();
    assert!(
        refusals
            .iter()
            .all(|refusal| refusal.channel == NAMESPACE &&
                refusal.message == "PipelineNamespaceRequest"),
        "{refusals:?}"
    );
}

/// What the Senior's probe showed: past the old lifetime limit of 16,384 numbers, the real
/// installer of a content process (which keeps a sender of its own, so that the channel it waits
/// on never closes) waited for ever, holding its lock. At a rate, the 16,385th install returns.
#[test]
fn check_31_the_16385th_install_through_the_gate_returns() {
    let record = running(ScriptEventLoopId::new());
    let (constellation, given) = constellation_of_numbers();
    let fast = NamespaceRate {
        most: 1_000_000,
        window: Duration::from_secs(60),
    };
    let gated = namespace_gate_at(fast, MOST_HELD_NAMESPACE_REQUESTS, &record, constellation);
    let mut installer = PipelineNamespaceInstaller::default();
    installer.set_sender(gated);
    let installer = Arc::new(Mutex::new(installer));

    let (done, finished) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for _ in 0..16_385 {
            // Each install is for a thread of its own, as in the engine: a thread has one
            // namespace.
            let installer = Arc::clone(&installer);
            thread::spawn(move || {
                installer
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .install_namespace();
            })
            .join()
            .expect("an install");
        }
        let _ = done.send(());
    });
    assert_eq!(
        finished.recv_timeout(Duration::from_secs(120)),
        Ok(()),
        "16,385 installs return"
    );
    assert_eq!(given.load(Ordering::Relaxed), 16_385);
    assert_eq!(record.refused(), 0);
}
