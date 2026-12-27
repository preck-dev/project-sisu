// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! **Check 66, a fetch that is turned away** (issue #1731): what waits in the first process for
//! its answer is the sender and the answer, counted with the answer's size and its descriptor,
//! and every one is answered, also when the process's share of descriptors is used up.

// The channels between processes are what the bound is about.
#![cfg(target_os = "linux")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, RequestBuilder};
use net_traits::{CoreResourceMsg, FetchChannels, FetchResponseMsg};
use preck_broker::{AnswerBounds, DescriptorBudget, ProcessRecord, gate_answering, resource};
use servo_base::generic_channel::{GenericCallback, GenericReceiver, GenericSender, channel};
use servo_base::id::TEST_WEBVIEW_ID;
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;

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

/// A fetch whose address has `size` bytes more, and which counts its network error in `errors`.
fn fetch(size: usize, errors: &Arc<AtomicUsize>) -> CoreResourceMsg {
    let errors = Arc::clone(errors);
    let callback = GenericCallback::new(move |answer: Result<FetchResponseMsg, _>| {
        if matches!(answer, Ok(FetchResponseMsg::ProcessResponse(_, Err(_)))) {
            errors.fetch_add(1, Ordering::SeqCst);
        }
    })
    .expect("a callback");
    let address =
        ServoUrl::parse(&format!("https://own.example/?{}", "x".repeat(size))).expect("an address");
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(address).expect("not a blob address"),
        Referrer::NoReferrer,
    );
    CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback))
}

/// The gate to the network of `record`, filled with 12 fetches that the network keeps, with the
/// process's writer held until the returned sender is dropped.
struct FullGate {
    gate: GenericSender<CoreResourceMsg>,
    _held: Vec<CoreResourceMsg>,
    _network: GenericReceiver<CoreResourceMsg>,
    release: crossbeam_channel::Sender<()>,
}

fn full_gate(record: &Arc<ProcessRecord>) -> FullGate {
    let (target, network) = channel::<CoreResourceMsg>().expect("a channel");
    let gate = gate_answering(
        record,
        resource::CHANNEL,
        target,
        |_, message| Some(message),
        resource::turned_away,
    );
    let ignored = Arc::default();
    for _ in 0..12 {
        gate.send(fetch(0, &ignored)).expect("the gate takes it");
    }
    let held = (0..12)
        .map(|_| network.recv().expect("a fetch that was passed on"))
        .collect();
    assert_eq!(record.answers().open_channels(), 12);
    let (release, blocked) = crossbeam_channel::bounded::<()>(0);
    assert!(record.answers().submit(
        Box::new(move || {
            let _ = blocked.recv();
        }),
        1,
    ));
    FullGate {
        gate,
        _held: held,
        _network: network,
        release,
    }
}

#[test]
fn check_66_a_fetch_that_is_turned_away_keeps_its_answer_only_and_is_counted() {
    const SIZE: usize = 4 * 1024 * 1024;
    const FETCHES: usize = 32;
    let _one = one_at_a_time();
    let record = ProcessRecord::quiet_with_answer_bounds("big", AnswerBounds::with_channels(16));
    let full = full_gate(&record);

    let errors = Arc::new(AtomicUsize::new(0));
    let descriptors = record.answers().descriptors();
    let queued = record.answers().unsent_bytes();
    let memory = resident();
    for _ in 0..FETCHES {
        full.gate
            .send(fetch(SIZE, &errors))
            .expect("the gate takes it");
    }
    wait_until("each fetch to be turned away", || {
        record.refused() == FETCHES
    });
    let grown = resident().saturating_sub(memory);
    assert!(
        grown < FETCHES * SIZE / 2,
        "{FETCHES} owed answers keep {grown} bytes"
    );
    // Two answers each, and each names the refusal: far more than the cost of a job alone.
    let counted = record.answers().unsent_bytes() - queued;
    assert!(
        counted > FETCHES * 500,
        "{FETCHES} owed answers are counted as {counted} bytes"
    );
    assert_eq!(record.answers().descriptors(), descriptors + FETCHES);

    drop(full.release);
    wait_until("an error for each fetch", || {
        errors.load(Ordering::SeqCst) == FETCHES && record.answers().descriptors() == descriptors
    });
}

#[test]
fn check_66_without_a_descriptor_left_the_gate_waits_and_every_fetch_is_answered() {
    let _one = one_at_a_time();
    // 120 descriptors for content processes: 32 for the process itself, 4 for each of the 12
    // senders of the gate, and so 40 owed answers of 1 each.
    let record = ProcessRecord::quiet_with_budget(
        "budget",
        AnswerBounds::with_channels(16),
        DescriptorBudget::for_limit(160),
    );
    let full = full_gate(&record);
    assert_eq!(record.answers().descriptors(), 48);

    let errors = Arc::new(AtomicUsize::new(0));
    // From a thread of its own, as the process is: its send can wait.
    let sender = thread::spawn({
        let (gate, errors) = (full.gate.clone(), Arc::clone(&errors));
        move || {
            for _ in 0..100 {
                gate.send(fetch(0, &errors)).expect("the gate takes it");
            }
        }
    });
    // 40 with their descriptors, and the one in hand, at which the gate stops.
    wait_until("the gate to stop", || record.refused() >= 41);
    thread::sleep(Duration::from_millis(500));
    assert_eq!(record.refused(), 41);
    assert_eq!(record.answers().descriptors(), 88);
    assert_eq!(errors.load(Ordering::SeqCst), 0);

    drop(full.release);
    wait_until("an error for each fetch", || {
        errors.load(Ordering::SeqCst) == 100 && record.answers().descriptors() == 48
    });
    sender.join().expect("every fetch was sent");
}
