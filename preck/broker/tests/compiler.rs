// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 68, the WebAssembly compilers of a content process (issue #1990).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use preck_broker::compiler::{CHANNEL, MOST_COMPILES};
use preck_broker::{ProcessRecord, admit_wasm_compiler};
use preck_wasm_requests::{CompilerChannels, CompilerRequest};
use servo_base::generic_channel::{GenericReceiver, GenericSender, channel};

const PATIENCE: Duration = Duration::from_secs(10);

struct Process {
    record: Arc<ProcessRecord>,
    gate: GenericSender<CompilerRequest>,
    compilers: GenericReceiver<CompilerRequest>,
    share: Arc<AtomicU64>,
}

fn process() -> Process {
    process_of_share(7)
}

fn process_of_share(share: u64) -> Process {
    let record = ProcessRecord::quiet("test");
    let (target, compilers) = channel().unwrap();
    let share = Arc::new(AtomicU64::new(share));
    let gate = admit_wasm_compiler(&record, share.clone(), target);
    Process {
        record,
        gate,
        compilers,
        share,
    }
}

impl Process {
    /// Asks for a compiler, naming an asker and a share that are not its own.
    fn ask(&self, number: u64) -> GenericReceiver<Option<CompilerChannels>> {
        let (reply, answer) = channel().unwrap();
        self.gate
            .send(CompilerRequest::Start {
                requester: 0,
                share: 1_000,
                number,
                reply,
            })
            .unwrap();
        answer
    }

    fn stop(&self, number: u64) {
        self.gate
            .send(CompilerRequest::Stop {
                requester: 0,
                number,
            })
            .unwrap();
    }

    fn passed(&self) -> CompilerRequest {
        self.compilers.try_recv_timeout(PATIENCE).ok().unwrap()
    }

    /// The asker that the first process named, and the number of the next start that passes.
    fn started(&self) -> (u64, u64) {
        match self.passed() {
            CompilerRequest::Start {
                requester, number, ..
            } => (requester, number),
            other => panic!("expected a start, got {other:?}"),
        }
    }

    fn stopped(&self) -> (u64, u64) {
        match self.passed() {
            CompilerRequest::Stop { requester, number } => (requester, number),
            other => panic!("expected a stop, got {other:?}"),
        }
    }
}

fn refused(answer: &GenericReceiver<Option<CompilerChannels>>) -> bool {
    matches!(answer.try_recv_timeout(PATIENCE), Ok(None))
}

#[test]
fn check_68_a_process_has_two_compiles_and_no_more() {
    let process = process();
    let _answers: Vec<_> = (0..MOST_COMPILES as u64).map(|n| process.ask(n)).collect();
    let (requester, _) = process.started();
    assert_ne!(requester, 0, "0 is the first process");
    assert_eq!(process.started(), (requester, 1));
    for number in 10..1_010 {
        assert!(refused(&process.ask(number)));
    }
    assert_eq!(process.record.refusals()[0].channel, CHANNEL);

    // The stop of a refused one is said nothing of; of one that runs it makes room.
    process.stop(10);
    process.stop(0);
    assert_eq!(process.stopped(), (requester, 0));
    let _answer = process.ask(2);
    assert_eq!(process.started(), (requester, 2));
}

#[test]
fn check_68_a_process_stops_only_its_own() {
    let one = process();
    let other = process();
    let _answer = one.ask(5);
    let (first, _) = one.started();
    // The other names the same number: it has no such compile.
    other.stop(5);
    let _answer = other.ask(6);
    let (second, number) = other.started();
    assert_eq!(number, 6);
    assert_ne!(first, second);
}

#[test]
fn check_68_the_share_of_a_compile_is_the_first_process_s_to_say() {
    let process = process_of_share(3);
    let _answer = process.ask(1);
    match process.passed() {
        CompilerRequest::Start { share, .. } => assert_eq!(share, 3),
        other => panic!("expected a start, got {other:?}"),
    }
}

#[test]
fn check_68_a_share_that_is_moved_is_that_of_the_next_compile() {
    let process = process_of_share(3);
    let share_of_next = |number| {
        let _answer = process.ask(number);
        match process.passed() {
            CompilerRequest::Start { share, .. } => share,
            other => panic!("expected a start, got {other:?}"),
        }
    };
    assert_eq!(share_of_next(1), 3);
    process.share.store(9, Ordering::Relaxed);
    assert_eq!(share_of_next(2), 9);
}

#[test]
fn check_68_the_end_of_a_process_is_told_and_no_process_can_say_it() {
    let process = process();
    let _answer = process.ask(1);
    let (requester, _) = process.started();
    process
        .gate
        .send(CompilerRequest::Gone {
            requester: requester + 1,
        })
        .unwrap();
    let Process {
        record,
        gate,
        compilers,
        ..
    } = process;
    drop(gate);
    // What the process said of another did not pass: the next is that it is gone itself.
    match compilers.try_recv_timeout(PATIENCE).ok().unwrap() {
        CompilerRequest::Gone { requester: of } => assert_eq!(of, requester),
        other => panic!("expected the end, got {other:?}"),
    }
    assert_eq!(record.refused(), 1);
}
