// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! F31 (issue #511, item 5 of the second review): what the first process sends **to** a content
//! process must not stop the thread that sends.
//!
//! The constellation sends each event loop its messages into a channel that the process reads (its
//! script port): `TickAllAnimations` for every frame while an animation runs, `SendImageKeysBatch`,
//! and the hang monitor's control messages. A process that stopped reading its port (taken over,
//! or a script thread stuck in a loop) filled the socket in a few hundred frames, and a plain
//! `send` into a full socket waits: the constellation's thread waited with it, and every page.
//! `preck_broker::ProcessSender` puts the message into the process's own queue, which a thread of
//! its own writes.

#![cfg(any(target_os = "linux", windows))]

use std::sync::{Mutex, MutexGuard, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use preck_broker::{AnswerBounds, ProcessRecord, ProcessSender, gate};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{GenericSender, SendError, TryReceiveError, channel, use_ipc};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn ipc() -> MutexGuard<'static, ()> {
    static ONCE: Once = Once::new();
    let lock = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    ONCE.call_once(|| {
        descriptor_limit::raise();
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
    });
    assert!(use_ipc(), "the channels are between processes");
    lock
}

/// A message of 64 KiB: the socket of a process's port holds three of them.
fn message(number: usize) -> String {
    format!("{number:08}{}", "x".repeat(64 * 1024))
}

fn number_of(message: &str) -> usize {
    message[..8].parse().expect("a number")
}

/// The reviewer's attack: an event loop stand-in that never reads its port, 1,000 sends of 64 KiB
/// from the constellation's thread. They return within a second (the first one that does not fit
/// the process's queue fails, and so does every one after it), and **another event loop still
/// gets its messages**.
#[test]
fn check_f31_a_process_that_never_reads_its_port_does_not_stop_the_constellation() {
    let _one = ipc();
    let hostile = ProcessRecord::quiet_with_answer_bounds(
        "never-reads-its-port",
        AnswerBounds {
            large_unsent_bytes: 0,
            ..AnswerBounds::default()
        },
    );
    let honest = ProcessRecord::quiet("reads-its-port");
    let (hostile_port, _unread) = channel::<String>().expect("a channel");
    let (honest_port, honest_reads) = channel::<String>().expect("a channel");
    let to_hostile = ProcessSender::new(&hostile, "test-port", hostile_port);
    let to_honest = ProcessSender::new(&honest, "test-port", honest_port);

    let start = Instant::now();
    let mut sent = 0;
    let mut failed = 0;
    for number in 0..1_000 {
        match to_hostile.send(message(number)) {
            Ok(()) => sent += 1,
            Err(SendError::Disconnected) => failed += 1,
            Err(error) => panic!("an unexpected error: {error:?}"),
        }
    }
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "1,000 sends of 64 KiB to a process that reads nothing took {:?}: the sender waited",
        start.elapsed()
    );
    assert!(sent > 0, "the first messages were queued");
    assert!(
        failed > 0,
        "{sent} messages of 64 KiB fit in 32 MiB: not 1,000"
    );
    assert!(to_hostile.dropped() > 0, "what was dropped is counted");

    // The other event loop, the same thread, still gets its message, at once.
    to_honest
        .send(message(7))
        .expect("the honest process's queue takes it");
    let got = honest_reads
        .try_recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("the other event loop's message arrives"));
    assert_eq!(number_of(&got), 7);
}

/// A process that reads gets every message, in the order in which they were sent, with none
/// dropped: 1,000 messages of 64 KiB, read as they come. They are 64 MiB and the queue takes 32,
/// so the sender waits while 16 MiB are unsent: the test is not about how fast a machine writes a
/// pipe (on a Windows runner the sender once got more than 32 MiB ahead).
#[test]
fn check_f31_a_process_that_reads_its_port_gets_every_message_in_order() {
    let _one = ipc();
    let record = ProcessRecord::quiet("reads");
    let (port, reads) = channel::<String>().expect("a channel");
    let sender = ProcessSender::new(&record, "test-port", port);
    let reader = thread::spawn(move || {
        let mut numbers = Vec::new();
        while numbers.len() < 1_000 {
            match reads.try_recv_timeout(Duration::from_secs(20)) {
                Ok(message) => numbers.push(number_of(&message)),
                Err(_) => break,
            }
        }
        numbers
    });
    for number in 0..1_000 {
        let start = Instant::now();
        while sender.unsent() >= 256 {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "the process reads, and still {} messages wait before message {number}",
                sender.unsent()
            );
            thread::sleep(Duration::from_millis(1));
        }
        sender
            .send(message(number))
            .expect("the process reads, so the queue has room");
    }
    let numbers = reader.join().expect("the reader");
    assert_eq!(numbers, (0..1_000).collect::<Vec<_>>());
    assert_eq!(sender.dropped(), 0);
}

/// A large message waits under the second bound, as an answer does (#1617, #2327): with that
/// bound at 64 MiB, two messages of 40 MiB into a port that is not read are queued (the first
/// into an empty queue) and the third stops the sender.
#[test]
fn check_1617_a_port_keeps_only_so_many_large_messages() {
    let _one = ipc();
    let record = ProcessRecord::quiet_with_answer_bounds(
        "large-port",
        AnswerBounds {
            large_unsent_bytes: 64 << 20,
            ..AnswerBounds::default()
        },
    );
    let (port, _unread) = channel::<String>().expect("a channel");
    let sender = ProcessSender::new(&record, "test-port", port);
    let large = || "x".repeat(40 << 20);
    sender.send(large()).expect("the queue is empty");
    sender.send(large()).expect("it waits its turn");
    for _ in 0..2 {
        assert!(matches!(sender.send(large()), Err(SendError::Disconnected)));
    }
    assert_eq!(sender.unsent(), 2);
    assert_eq!(sender.dropped(), 1);
}

/// Once a message has been dropped, none that comes after it is sent: the process that reads
/// again gets `0..n` and then nothing, never a piece missing in the middle.
#[test]
fn check_f31_a_port_that_is_dropped_from_never_resumes() {
    let _one = ipc();
    let record = ProcessRecord::quiet_with_answer_bounds(
        "port-resumes",
        AnswerBounds {
            unsent_bytes: 1 << 20,
            large_unsent_bytes: 0,
            ..AnswerBounds::default()
        },
    );
    let (port, reads) = channel::<String>().expect("a channel");
    let sender = ProcessSender::new(&record, "test-port", port);
    let mut first_failure = None;
    for number in 0..200 {
        if sender.send(message(number)).is_err() && first_failure.is_none() {
            first_failure = Some(number);
        }
    }
    let first_failure = first_failure.expect("200 messages of 64 KiB do not fit in 1 MiB");
    // The process reads now, and the queue has room again: the later sends still fail.
    let mut got = 0;
    while let Ok(message) = reads.try_recv_timeout(Duration::from_millis(500)) {
        assert_eq!(
            number_of(&message),
            got,
            "a hole in what the process was sent"
        );
        got += 1;
    }
    assert!(got > 0 && got <= first_failure);
    assert!(
        matches!(sender.send(message(1_000)), Err(SendError::Disconnected)),
        "a message sent after one that was dropped must not be sent"
    );
    assert!(matches!(
        reads.try_recv_timeout(Duration::from_millis(300)),
        Err(TryReceiveError::Empty)
    ));
}

/// What a script waits for while its port is full. A busy page (a script that runs for seconds
/// while an animation ticks) does not read its script port, and the constellation goes on sending
/// `TickAllAnimations` into it. The same script then asks the first process a question that it
/// waits for (reading `document.cookie` waits for the network's answer). If the messages for the
/// port and the answers were in one queue with one writer, the writer would wait for the script to
/// read the port, and the script for the answer that is queued behind: for ever. The ports have
/// queues and writers of their own.
#[test]
fn check_f31_a_full_port_does_not_stand_in_front_of_the_answer_a_script_waits_for() {
    #[derive(Deserialize, Serialize)]
    struct Ask(GenericSender<u32>);

    let _one = ipc();
    let record = ProcessRecord::quiet("busy-page");
    let (port, _unread) = channel::<String>().expect("a channel");
    let to_port = ProcessSender::new(&record, "test-port", port);
    // 4,000 small messages: about 280 fit in the socket (Linux) and about 1,240 in the pipe
    // (Windows), the rest wait in the queue of the port, and its writer is stopped by the first
    // that does not fit.
    for number in 0..4_000 {
        let _ = to_port.send(format!("tick {number:042}"));
    }
    // The writer of the port has written what fits and is stopped by the first that does not.
    thread::sleep(Duration::from_millis(500));
    assert!(
        to_port.unsent() > 1_000,
        "the port is not full: {} messages wait",
        to_port.unsent()
    );

    // The network, as the constellation: a gate that answers each question at once into the sender
    // in it.
    let (target, requests) = channel::<Ask>().expect("a channel");
    thread::spawn(move || {
        while let Ok(Ask(reply)) = requests.recv() {
            let _ = reply.send(511);
        }
    });
    let network = gate(&record, "test", target, |_, ask| Some(ask));
    let (reply, answers) = channel::<u32>().expect("a channel");
    network.send(Ask(reply)).expect("the gate takes it");
    assert_eq!(
        answers
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!(
                "the answer did not arrive in 10 s: the port that is full stands in front of it"
            )),
        511
    );
    assert!(
        to_port.unsent() > 1_000,
        "the port is still full: the answer did not wait for it"
    );
}
