// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! F31 and F44 on Windows (issue #510): a write that fails while the process is still there ends
//! its stream, and the message that it leaves behind does not end its reader.
//!
//! A message of more than about 68 KiB that a process does not take within a limit is given up
//! there (`preck_process::LARGE_SEND_LIMIT`, 30 seconds), and the process finds one that does not
//! read in its place. What came after it must not arrive: that would be a stream with a piece
//! missing. On the other systems the writer waits instead, so there is nothing to test.
//!
//! The limit is one for the whole program, so these tests have a program of their own.

#![cfg(windows)]

use std::sync::Once;
use std::thread;
use std::time::{Duration, Instant};

use bytes::Bytes;
use ipc_channel::platform::broker::set_large_send_limit;
use net_traits::request::RequestId;
use net_traits::{FetchResponseMsg, ResourceFetchTiming, ResourceTimingType};
use preck_broker::{ProcessRecord, ProcessSender, gate};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{
    GenericReceiver, GenericSender, ReceiveError, SendError, TryReceiveError, channel, use_ipc,
};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;

/// The sender for the answers to a message.
#[derive(Deserialize, Serialize)]
struct Ask(GenericSender<Vec<u8>>);

/// What is sent: a small message, one that needs more than one write into the pipe, and a small
/// one that waits in the queue while the large one is given up.
const MESSAGES: [(u8, usize); 3] = [(0, 16), (1, 80 * 1024), (2, 16)];

/// What the process finds when it reads.
#[derive(Debug, PartialEq)]
enum Read {
    /// The message with this number.
    Message(u8),
    /// A message that does not read.
    Unreadable,
    /// Nothing, and the channel is open.
    Nothing,
    Closed,
}

fn read(reads: &GenericReceiver<Vec<u8>>) -> Read {
    match reads.try_recv_timeout(Duration::from_secs(2)) {
        Ok(message) => Read::Message(message[0]),
        Err(TryReceiveError::Empty) => Read::Nothing,
        Err(TryReceiveError::ReceiveError(ReceiveError::Disconnected)) => Read::Closed,
        Err(TryReceiveError::ReceiveError(_)) => Read::Unreadable,
    }
}

fn ipc() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
        set_large_send_limit(Some(Duration::from_millis(300)));
    });
    assert!(use_ipc(), "the channels are between processes");
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "waited for {what} for 20 seconds"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// The other direction, for a thread that every page shares (canvas, WebGL): a message that
/// cannot be taken is an error of that message, and the thread goes on reading. Here it is one
/// that its sender has given up.
#[test]
fn check_f44_a_message_that_cannot_be_taken_does_not_end_route_bounded() {
    ipc();
    let (sender, receiver) = channel::<Vec<u8>>().expect("a channel");
    assert!(
        sender.send(vec![1; 80 * 1024]).is_err(),
        "nobody reads yet, so the large message is given up"
    );
    sender.send(vec![2; 16]).expect("a small message fits");

    let routed = receiver.route_bounded(1);
    let wait = Duration::from_secs(10);
    let first = routed.recv_timeout(wait).expect("the large one's place");
    assert!(first.is_err(), "the large message does not read");
    let second = routed.recv_timeout(wait).expect("the thread reads on");
    assert_eq!(second.expect("the small message")[0], 2);
}

#[test]
fn check_f31_an_answer_that_is_given_up_ends_its_stream() {
    ipc();
    let record = ProcessRecord::quiet("takes-no-large-answer");
    let (target, requests) = channel::<Ask>().expect("a channel");
    let to_gate = gate(&record, "test", target, |_, ask| Some(ask));
    let (reply, reads) = channel::<Vec<u8>>().expect("a channel");
    to_gate.send(Ask(reply)).expect("the gate takes it");
    let Ask(answers) = requests.recv().expect("the gate passes it on");

    for (number, size) in MESSAGES {
        answers
            .send(vec![number; size])
            .expect("the first process's own channel");
    }
    wait_until("the writer to be done with all three", || {
        record.answers().written() == 3
    });
    // And one that is made afterwards.
    answers
        .send(vec![3; 16])
        .expect("the first process's own channel");

    // The process reads only now.
    assert_eq!(read(&reads), Read::Message(0));
    assert_eq!(read(&reads), Read::Unreadable, "the large answer's place");
    assert_eq!(read(&reads), Read::Closed, "after an answer that was lost");
    // The stream ended although the first process still holds the sender that it answers into.
    drop(answers);
}

/// The same for a fetch (#1617): the process has one sender for all its fetches, so it is told in
/// a message that the fetch has failed.
#[test]
fn check_1617_a_fetch_whose_answer_is_given_up_ends_in_an_error() {
    #[derive(Deserialize, Serialize)]
    struct Fetch(GenericSender<FetchResponseMsg>);

    ipc();
    let record = ProcessRecord::quiet("takes-no-large-body");
    let (target, requests) = channel::<Fetch>().expect("a channel");
    let to_gate = gate(&record, "test", target, |_, ask| Some(ask));
    let (reply, reads) = channel::<FetchResponseMsg>().expect("a channel");
    // The process's own copy, which keeps the channel open.
    let _own = reply.clone();
    to_gate.send(Fetch(reply)).expect("the gate takes it");
    let Fetch(answers) = requests.recv().expect("the gate passes it on");

    let id = RequestId::default();
    let timing = ResourceFetchTiming::new(ResourceTimingType::Resource);
    for message in [
        FetchResponseMsg::ProcessResponseChunk(id, Bytes::from(vec![0; 80 * 1024])),
        FetchResponseMsg::ProcessResponseEOF(id, Ok(()), timing),
    ] {
        answers
            .send(message)
            .expect("the first process's own channel");
    }
    wait_until("the writer to be done with both", || {
        record.answers().written() == 2
    });

    let next = || reads.try_recv_timeout(Duration::from_secs(10));
    assert!(
        matches!(
            next(),
            Err(TryReceiveError::ReceiveError(error))
                if !matches!(error, ReceiveError::Disconnected)
        ),
        "the large body's place"
    );
    assert!(matches!(
        next(),
        Ok(FetchResponseMsg::ProcessResponse(_, Err(_)))
    ));
    assert!(matches!(
        next(),
        Ok(FetchResponseMsg::ProcessResponseEOF(_, Err(_), _))
    ));
    assert!(
        matches!(next(), Err(TryReceiveError::Empty)),
        "nothing more"
    );
}

#[test]
fn check_f31_a_message_for_a_port_that_is_given_up_stops_its_sender() {
    ipc();
    let record = ProcessRecord::quiet("takes-no-large-message");
    let (port, reads) = channel::<Vec<u8>>().expect("a channel");
    let sender = ProcessSender::new(&record, "test-port", port);
    for (number, size) in MESSAGES {
        sender
            .send(vec![number; size])
            .expect("the queue has room for it");
    }
    wait_until("the writer to be done with all three", || {
        sender.written() == 3
    });
    assert!(
        matches!(sender.send(vec![3; 16]), Err(SendError::Disconnected)),
        "a message sent after one that was lost must not be sent"
    );

    // The process reads only now.
    assert_eq!(read(&reads), Read::Message(0));
    assert_eq!(read(&reads), Read::Unreadable, "the large message's place");
    // The port is open for as long as the sender is there, as after a full queue.
    assert_eq!(read(&reads), Read::Nothing, "after a message that was lost");
}
