// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 39: what an answer carries is counted until the process has taken it (#532). The bounds
//! here are small; the engine's are far above what a page has unread.

#![cfg(target_os = "linux")]

use std::sync::{Arc, Once};
use std::thread;
use std::time::{Duration, Instant};

use ipc_channel::ipc::{self, IpcReceiver, IpcSender};
use ipc_channel::platform::OsIpcSender;
use preck_broker::{AnswerBounds, DescriptorBudget, ProcessRecord, ProcessSender};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{
    GenericSender, GenericSharedMemory, channel, proxy_ipc_sender, use_ipc,
};
use servo_config::opts::{self, Opts};

#[derive(Debug, Deserialize, Serialize)]
enum Sent {
    Regions(Vec<GenericSharedMemory>),
    Bytes(Vec<u8>),
    Channel(GenericSender<u8>),
}

fn ipc_channels() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
    });
    assert!(use_ipc(), "the channels are between processes");
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "waited for {what} for 30 seconds"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// Long enough for a writer that does not wait to have written everything.
fn a_while() {
    thread::sleep(Duration::from_millis(200));
}

/// A process with at most `in_flight` descriptors unread, three quarters of them in answers.
fn process(in_flight: usize, budget: &Arc<DescriptorBudget>) -> Arc<ProcessRecord> {
    ipc_channels();
    ProcessRecord::quiet_with_budget(
        "process",
        AnswerBounds {
            in_flight,
            ..AnswerBounds::default()
        },
        Arc::clone(budget),
    )
}

/// A sender that the first process answers into, and what the process reads.
fn answered(record: &Arc<ProcessRecord>) -> (IpcSender<Sent>, IpcReceiver<Sent>) {
    let (theirs, unread) = ipc::channel::<Sent>().expect("a channel");
    let ours = proxy_ipc_sender(&record.answers().scope_of("test"), theirs).expect("admitted");
    (ours, unread)
}

fn regions(count: usize) -> Sent {
    Sent::Regions(vec![GenericSharedMemory::from_byte(1, 10); count])
}

fn read_regions(unread: &IpcReceiver<Sent>, answers: usize) {
    for _ in 0..answers {
        assert!(matches!(unread.recv(), Ok(Sent::Regions(_))));
    }
}

#[test]
fn check_39_what_an_answer_carries_is_counted_until_it_is_taken() {
    let budget = DescriptorBudget::unlimited();
    let record = process(256, &budget);
    let answers = record.answers();
    let (ours, unread) = answered(&record);
    ours.send(regions(3)).expect("sent");
    let (sender, _receiver) = channel::<u8>().expect("a channel");
    let (other, unread_other) = answered(&record);
    other.send(Sent::Channel(sender)).expect("sent");
    // Nothing in this one is counted.
    other.send(Sent::Bytes(vec![1; 10])).expect("sent");
    wait_until("all to be written", || answers.written() == 3);
    a_while();
    assert_eq!(answers.in_flight(), 4);
    assert_eq!(answers.in_flight_bytes(), 30);
    assert_eq!(budget.in_flight(), 4);

    // The sender is held until what is in it has been taken.
    drop((ours, other));
    a_while();
    assert_eq!(answers.open_channels(), 2);

    read_regions(&unread, 1);
    wait_until("its regions to be given back", || answers.in_flight() == 1);
    assert_eq!(answers.in_flight_bytes(), 0);
    assert!(matches!(unread_other.recv(), Ok(Sent::Channel(_))));
    assert!(matches!(unread_other.recv(), Ok(Sent::Bytes(_))));
    wait_until("all to be given back", || {
        answers.in_flight() == 0 && answers.open_channels() == 0
    });
    assert_eq!(budget.in_flight(), 0);
    assert_eq!(answers.most_in_flight(), 4);
    assert_eq!(answers.waited(), 0);
}

#[test]
fn check_39_a_process_at_its_bound_waits_and_others_are_answered() {
    let budget = DescriptorBudget::unlimited();
    // Six descriptors for the answers.
    let record = process(8, &budget);
    let answers = record.answers();
    let channels: Vec<_> = (0..20).map(|_| answered(&record)).collect();
    for (ours, _) in &channels {
        ours.send(regions(1)).expect("sent");
    }
    wait_until("the writer to wait", || answers.waited() > 0);
    a_while();
    assert_eq!(answers.written(), 6);
    assert_eq!(answers.in_flight(), 6);

    let other = process(8, &budget);
    let (ours, unread) = answered(&other);
    ours.send(regions(1)).expect("sent");
    read_regions(&unread, 1);

    // Nothing was dropped.
    for (_, unread) in &channels {
        read_regions(unread, 1);
    }
    // What is read may not be counted yet, so the writes are waited for too.
    wait_until("all to be written and given back", || {
        answers.written() == 20 && budget.in_flight() == 0
    });
    assert_eq!(answers.dropped(), 0);
    assert_eq!(answers.most_in_flight(), 6);
}

#[test]
fn check_39_all_processes_together_have_a_total_and_one_that_reads_is_answered() {
    // 100 descriptors in flight for all processes together.
    let budget = DescriptorBudget::for_limit(400);
    assert_eq!(budget.most_in_flight(), 100);
    let full = process(256, &budget);
    let (ours, _unread) = answered(&full);
    for _ in 0..4 {
        ours.send(regions(30)).expect("sent");
    }
    wait_until("the writer to wait", || full.answers().waited() > 0);
    assert_eq!(budget.in_flight(), 90);

    let record = process(256, &budget);
    let answers = record.answers();
    let (ours, unread) = answered(&record);
    for _ in 0..4 {
        ours.send(regions(20)).expect("sent");
    }
    // The first is written whatever the total; the next waits for it to be taken.
    wait_until("the writer to wait", || answers.waited() > 0);
    a_while();
    assert_eq!(answers.written(), 1);
    read_regions(&unread, 4);
    wait_until("all to be written and given back", || {
        answers.written() == 4 && answers.in_flight() == 0
    });
    assert_eq!(answers.dropped(), 0);
    assert_eq!(budget.in_flight(), 90);
}

/// A message larger than one fragment sends a channel of its own, and its writer does not wait
/// for it to be read: the same broadcast to many receivers is that many descriptors.
#[test]
fn check_39_the_channel_of_a_large_message_is_counted() {
    let budget = DescriptorBudget::unlimited();
    // Twelve descriptors for the answers.
    let record = process(16, &budget);
    let answers = record.answers();
    let channels: Vec<_> = (0..20).map(|_| answered(&record)).collect();
    let size = OsIpcSender::get_max_fragment_size() + 64 * 1024;
    for (ours, _) in &channels {
        ours.send(Sent::Bytes(vec![1; size])).expect("sent");
    }
    wait_until("the writer to wait", || answers.waited() > 0);
    a_while();
    assert_eq!(answers.written(), 12);
    assert_eq!(answers.in_flight(), 12);
    for (_, unread) in &channels {
        assert!(matches!(unread.recv(), Ok(Sent::Bytes(bytes)) if bytes.len() == size));
    }
    wait_until("all to be given back", || answers.in_flight() == 0);
    assert_eq!(answers.dropped(), 0);
}

/// A port has a part of its own: a script may wait for an answer while it has not read its port.
#[test]
fn check_39_a_port_waits_alone() {
    let budget = DescriptorBudget::unlimited();
    // One descriptor for each port.
    let record = process(8, &budget);
    let answers = record.answers();
    let (port, unread_port) = channel::<Sent>().expect("a channel");
    let sender = ProcessSender::new(&record, "test-port", port);
    for _ in 0..3 {
        sender.send(regions(1)).expect("queued");
    }
    wait_until("the writer to wait", || answers.waited() > 0);
    a_while();
    assert_eq!(sender.written(), 1);

    let (ours, unread) = answered(&record);
    ours.send(regions(1)).expect("sent");
    read_regions(&unread, 1);

    for _ in 0..3 {
        assert!(matches!(unread_port.recv(), Ok(Sent::Regions(_))));
    }
    wait_until("all to be given back", || answers.in_flight() == 0);
    assert_eq!(sender.dropped(), 0);
}
