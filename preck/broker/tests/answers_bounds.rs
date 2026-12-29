// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! F31 and F37 (issue #511), the bounds of what the first process holds and queues for a content
//! process. Each test is one attack of the reviews of PR 514, and one honest page.
//!
//! * the queue of unsent answers is bounded in **bytes**, not in number (250 answers of 1 MiB);
//! * a queued answer holds the count of its sender, so the descriptors it holds are counted;
//! * a message that a sender in it turns away is **read whole** and refused whole (the gate goes
//!   on, and no descriptor is left behind);
//! * an answer that is dropped **closes** the sender, so that a stream has no hole in it, and an
//!   honest stream of 20,000 answers is not dropped at all;
//! * an honest page with hundreds of fetches in flight does not turn away the requests of its
//!   other channels, and a fetch that is turned away is **answered** with a network error.
//!
//! The tests count descriptors and memory of the whole program, so they run **one at a time**.

#![cfg(target_os = "linux")]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ipc_channel::ipc::IpcReceiver;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, RequestBuilder};
use net_traits::{CoreResourceMsg, FetchChannels, FetchResponseMsg};
use preck_broker::{AnswerBounds, ProcessRecord, gate, gate_answering, resource};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSender, GenericSharedMemory, ReceiveError,
    TryReceiveError, channel, use_ipc,
};
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Channels between processes, as in the engine with several processes (with crossbeam channels
/// there is no socket to fill and no descriptor to count), and the limit on descriptors that the
/// engine runs under.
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

fn descriptors() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .expect("the descriptors of this program")
        .count()
}

/// The resident memory of this program, in bytes.
fn resident() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").expect("the status of this program");
    let line = status
        .lines()
        .find(|line| line.starts_with("VmRSS:"))
        .expect("a VmRSS line");
    let kib: usize = line
        .split_whitespace()
        .nth(1)
        .and_then(|number| number.parse().ok())
        .expect("a number of KiB");
    kib * 1024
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

/// Wait until `count` has come to `goal`, however long the machine takes for it: this fails only
/// when `count` stands still for 30 seconds, and says how far it came.
fn wait_for_count(what: &str, goal: usize, mut count: impl FnMut() -> usize) {
    let mut last = count();
    let mut since = Instant::now();
    while last < goal {
        assert!(
            since.elapsed() < Duration::from_secs(30),
            "waited for {what}: {last} of {goal}, and no more for 30 seconds"
        );
        thread::sleep(Duration::from_millis(5));
        let now = count();
        if now != last {
            last = now;
            since = Instant::now();
        }
    }
}

/// The number of descriptors once it has stood still for 200 milliseconds.
fn settled_descriptors() -> usize {
    let start = Instant::now();
    let mut last = descriptors();
    let mut since = Instant::now();
    while since.elapsed() < Duration::from_millis(200) {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the descriptors did not settle"
        );
        thread::sleep(Duration::from_millis(10));
        let now = descriptors();
        if now != last {
            last = now;
            since = Instant::now();
        }
    }
    last
}

/// A message with the sender for its answer.
#[derive(Debug, Deserialize, Serialize)]
enum Ask {
    /// An answer of the given number of bytes, numbered, `times` times.
    Reply(GenericSender<Vec<u8>>, usize, usize),
    /// What a message of a WebSocket fetch looks like to a reader: a callback, and a receiver
    /// after it.
    Socket(GenericCallback<Vec<u8>>, GenericReceiver<Vec<u8>>),
    /// `first` numbered answers at once, and, when the test says so ([`LATER`]), `later` more,
    /// numbered on.
    Phased(GenericSender<Vec<u8>>, usize, usize),
    /// An answer of the given number of bytes **in shared memory** (the message holds only its
    /// index).
    Shm(GenericSender<GenericSharedMemory>, usize),
    /// The answer is a receiver of a channel that the service made, with `511` waiting in it
    /// (the P2 probe of the Reviewer's round 2).
    Receiver(GenericSender<GenericReceiver<u32>>),
    /// The same with a plain `IpcReceiver`, which the measure of an answer would take the
    /// descriptor out of: the sender is turned away.
    PlainReceiver(GenericSender<IpcReceiver<u32>>),
}

/// The test says that the service may send the rest of a phased stream.
static LATER: AtomicBool = AtomicBool::new(false);

/// A stand-in for the constellation: it answers each `Reply` in the thread that reads it, with
/// plain blocking sends into the sender that it read (as the constellation does), holds each
/// `Socket`, and counts the messages it has read.
struct Service {
    gate: GenericSender<Ask>,
    read: Arc<AtomicUsize>,
    held: Arc<Mutex<Vec<Ask>>>,
}

fn service(
    record: &Arc<ProcessRecord>,
    channel_name: &'static str,
    answers_first: bool,
) -> Service {
    let (target, port) = channel::<Ask>().expect("a channel");
    let read = Arc::new(AtomicUsize::new(0));
    let held: Arc<Mutex<Vec<Ask>>> = Arc::default();
    {
        let (read, held) = (Arc::clone(&read), Arc::clone(&held));
        thread::spawn(move || {
            while let Ok(ask) = port.recv() {
                match ask {
                    Ask::Reply(sender, size, times) if answers_first => {
                        for number in 0..times {
                            let mut answer = vec![0u8; size.max(4)];
                            answer[..4].copy_from_slice(&(number as u32).to_le_bytes());
                            if sender.send(answer).is_err() {
                                break;
                            }
                        }
                    },
                    Ask::Shm(sender, size) if answers_first => {
                        let _ = sender.send(GenericSharedMemory::from_byte(7, size));
                    },
                    Ask::Receiver(sender) if answers_first => {
                        let (to_page, from_service) = channel::<u32>().expect("a channel");
                        let _ = sender.send(from_service);
                        // Sent after the receiver was answered, and read after it arrives; the
                        // sending end is dropped, and the message stays in the channel.
                        let _ = to_page.send(511);
                    },
                    Ask::Phased(sender, first, later) => {
                        let send = |number: usize| {
                            let mut answer = vec![0u8; 64];
                            answer[..4].copy_from_slice(&(number as u32).to_le_bytes());
                            sender.send(answer).is_ok()
                        };
                        for number in 0..first {
                            if !send(number) {
                                break;
                            }
                        }
                        while !LATER.load(Ordering::SeqCst) {
                            thread::sleep(Duration::from_millis(5));
                        }
                        for number in first..first + later {
                            let _ = send(number);
                        }
                    },
                    ask => held
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(ask),
                }
                read.fetch_add(1, Ordering::SeqCst);
            }
        });
    }
    Service {
        gate: gate(record, channel_name, target, |_, ask| Some(ask)),
        read,
        held,
    }
}

fn number_of(answer: &[u8]) -> u32 {
    u32::from_le_bytes(answer[..4].try_into().expect("four bytes"))
}

/// Item 1 of the second review: 250 answers of 1 MiB for a process that never reads. The queue
/// held them all (255 MiB of the first process's memory); it holds what the bound says.
#[test]
fn check_f31_the_unsent_answers_are_bounded_in_bytes() {
    let _one = ipc();
    // Without the room for large answers: every answer is under the queue's bound.
    let record = ProcessRecord::quiet_with_answer_bounds(
        "bytes",
        AnswerBounds {
            large_unsent_bytes: 0,
            ..AnswerBounds::default()
        },
    );
    let service = service(&record, "test", true);
    let (reply, _unread) = channel::<Vec<u8>>().expect("a channel");
    let before = resident();

    let asks = 250;
    for _ in 0..asks {
        // One answer of 1 MiB for each request, each into a copy of the sender that the process
        // keeps and never reads.
        service
            .gate
            .send(Ask::Reply(reply.clone(), 1 << 20, 1))
            .expect("the gate takes it");
    }
    // 250 MiB pass through the service and the router, byte by byte in a debug build: a busy
    // machine takes more than 30 seconds for them (issue #2282).
    wait_for_count("the service to have answered them all", asks, || {
        service.read.load(Ordering::SeqCst)
    });
    let answers = record.answers();
    wait_until("the answers to be queued or dropped", || {
        let (unsent, written, dropped) = (answers.unsent(), answers.written(), answers.dropped());
        thread::sleep(Duration::from_millis(100));
        unsent + written + dropped == asks && unsent == answers.unsent()
    });
    let grown = resident().saturating_sub(before);
    assert!(
        grown < 64 << 20,
        "the first process's memory grew by {} MiB for a process that reads nothing ({} answers \
         wait, {} dropped)",
        grown >> 20,
        answers.unsent(),
        answers.dropped()
    );
    assert!(
        answers.dropped() > 0,
        "{asks} answers of 1 MiB do not fit in {} MiB",
        answers.bounds().unsent_bytes >> 20
    );
    assert!(
        answers.unsent_bytes() <= answers.bounds().unsent_bytes + (1 << 20) + 1024,
        "{} bytes wait",
        answers.unsent_bytes()
    );
}

/// Item 2 of the second review: a queued answer holds a copy of the sender, and so the count of
/// it. 250 requests with fresh senders after the writer has been stopped by an answer that is
/// never read: the first process holds a descriptor for each, and says so.
#[test]
fn check_f31_a_queued_answer_keeps_the_count_of_its_sender() {
    let _one = ipc();
    let channels = 64;
    let record = ProcessRecord::quiet_with_answer_bounds(
        "held",
        AnswerBounds {
            channels,
            per_channel: channels,
            ..AnswerBounds::default()
        },
    );
    let service = service(&record, "test", true);
    // The writer is stopped by an answer of 4 MiB into a sender that nobody reads.
    let (stopper, _stopped) = channel::<Vec<u8>>().expect("a channel");
    service
        .gate
        .send(Ask::Reply(stopper, 4 << 20, 1))
        .expect("the gate takes it");
    wait_until("the writer to be stopped", || {
        record.answers().unsent() == 1
    });
    thread::sleep(Duration::from_millis(200));
    let before = settled_descriptors();

    // Fresh senders, each with an answer that has to wait behind it, and each given away: the
    // process keeps only the receiving end.
    let mut keep = Vec::new();
    let asks = 250;
    for _ in 0..asks {
        let (reply, unread) = channel::<Vec<u8>>().expect("a channel");
        service
            .gate
            .send(Ask::Reply(reply, 64, 1))
            .expect("the gate takes it");
        keep.push(unread);
    }
    let answers = record.answers();
    wait_until("the gate to have read them all", || {
        service.read.load(Ordering::SeqCst) + record.refused() == asks + 1
    });
    wait_until("the bound to be reached", || {
        answers.open_channels() == channels
    });
    thread::sleep(Duration::from_millis(300));
    let held = settled_descriptors();
    assert_eq!(
        answers.open_channels(),
        channels,
        "the count stays up while the answers wait, and the senders over the bound are turned away"
    );
    assert_eq!(
        answers.turned_away(),
        asks - (channels - 1),
        "the senders over the bound are turned away"
    );
    // The descriptors that the first process holds: at most three for each counted sender (and
    // the channels of the requests that it is reading now), never one for each request. (This
    // program is the process too: it holds the receiving end of each request, `asks` of them.)
    assert!(
        held <= before + asks + 3 * answers.open_channels() + 16,
        "the first process holds {} descriptors more than before, for {} senders it counts",
        held.saturating_sub(before + asks),
        answers.open_channels()
    );
    drop(keep);
}

/// Item 3 of the second review (and round 1 of the first): a message that carries a callback and
/// then a receiver, with the bound full, is read whole and refused whole. 50 of them, a bound of 2:
/// the gate refuses all 50 and goes on, the senders it held before are still held, and the
/// descriptors of the first process do not grow.
#[test]
fn check_f31_a_message_that_is_turned_away_is_read_whole() {
    let _one = ipc();
    let record = ProcessRecord::quiet_with_answer_bounds(
        "whole",
        AnswerBounds {
            channels: 2,
            per_channel: 2,
            ..AnswerBounds::default()
        },
    );
    let service = service(&record, "test", false);
    // Fill the bound: the service keeps both senders and answers none.
    let mut keep = Vec::new();
    for _ in 0..2 {
        let (reply, unread) = channel::<Vec<u8>>().expect("a channel");
        service
            .gate
            .send(Ask::Reply(reply, 64, 1))
            .expect("the gate takes it");
        keep.push(unread);
    }
    wait_until("the bound to be full", || {
        record.answers().open_channels() == 2
    });
    let before = settled_descriptors();

    let messages = 50;
    for _ in 0..messages {
        let (callback, _answers) = GenericCallback::<Vec<u8>>::new_blocking().expect("a callback");
        let (_given, receiver) = channel::<Vec<u8>>().expect("a channel");
        service
            .gate
            .send(Ask::Socket(callback, receiver))
            .expect("the gate takes it");
    }
    wait_until("the gate to have refused them all", || {
        record.refused() == messages
    });
    assert_eq!(record.answers().turned_away(), messages);
    assert_eq!(
        service
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len(),
        2,
        "nothing of a message that was turned away is passed on"
    );
    assert_eq!(record.answers().open_channels(), 2);
    let after = settled_descriptors();
    assert!(
        after <= before + 8,
        "the first process holds {after} descriptors after {messages} messages that were turned \
         away, and held {before} before"
    );
    // The gate's thread is alive: when the bound has room again, a message is read and passed on.
    service
        .held
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    wait_until("the first process to let go of the senders", || {
        record.answers().open_channels() == 0
    });
    let (callback, _answers) = GenericCallback::<Vec<u8>>::new_blocking().expect("a callback");
    let (_given, receiver) = channel::<Vec<u8>>().expect("a channel");
    service
        .gate
        .send(Ask::Socket(callback, receiver))
        .expect("the gate takes it");
    wait_until(
        "the gate to read a message after those it turned away",
        || {
            service
                .held
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len() ==
                1
        },
    );
    drop(keep);
}

/// Item 4 of the second review, the honest side: 20,000 answers of 64 bytes into a callback that
/// the process's router reads, as fast as the service can make them. None is dropped, and they
/// arrive in order.
#[test]
fn check_f31_an_honest_stream_of_small_answers_is_not_dropped() {
    let _one = ipc();
    let record = ProcessRecord::quiet("honest-stream");
    let service = service(&record, "test", true);
    let total = 20_000;
    let (reply, answers) = channel::<Vec<u8>>().expect("a channel");
    service
        .gate
        .send(Ask::Reply(reply, 64, total))
        .expect("the gate takes it");
    let mut expected = 0;
    while expected < total {
        let answer = answers
            .try_recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| panic!("answer {expected} of {total} did not arrive"));
        assert_eq!(
            number_of(&answer) as usize,
            expected,
            "an answer is missing"
        );
        expected += 1;
    }
    assert_eq!(
        record.answers().dropped(),
        0,
        "an honest stream lost answers"
    );
}

/// Item 4, the other side: a process that has not read a long stream gets the first answers and
/// then the end of the stream, **never a hole**: the numbers that arrive are `0..n`, and then the
/// channel closes.
#[test]
fn check_f31_a_stream_that_is_dropped_ends_and_has_no_hole() {
    let _one = ipc();
    let record = ProcessRecord::quiet_with_answer_bounds(
        "gap",
        AnswerBounds {
            unsent_bytes: 64 * 1024,
            large_unsent_bytes: 0,
            ..AnswerBounds::default()
        },
    );
    let service = service(&record, "test", true);
    let total = 20_000;
    let (reply, answers) = channel::<Vec<u8>>().expect("a channel");
    service
        .gate
        .send(Ask::Reply(reply, 64, total))
        .expect("the gate takes it");
    // The process reads nothing until the service has answered all of them.
    wait_until("the service to have answered all of them", || {
        service.read.load(Ordering::SeqCst) == 1
    });
    wait_until("the stream to be dropped", || {
        record.answers().dropped() > 0
    });
    thread::sleep(Duration::from_millis(300));
    let mut arrived = 0u32;
    loop {
        match answers.try_recv_timeout(Duration::from_secs(10)) {
            Ok(answer) => {
                assert_eq!(
                    number_of(&answer),
                    arrived,
                    "a hole in the stream at {arrived}"
                );
                arrived += 1;
            },
            // The end of the stream: the channel is closed.
            Err(TryReceiveError::ReceiveError(ReceiveError::Disconnected)) => break,
            Err(_) => panic!("the stream did not end after {arrived} answers"),
        }
    }
    assert!(arrived > 0, "the process got none of its answers");
    assert!(
        (arrived as usize) < total,
        "{total} answers of 64 bytes cannot fit in 64 KiB and the socket"
    );
    assert!(record.answers().dropped() > 0);
}

/// Item 4 again, the attack that does not need a stream that is read late: the process reads **while
/// the service is still answering**, so that the queue has room again after a drop. The answers
/// after the one that was dropped must not arrive (they would be a stream with a hole in it): the
/// sender is closed at the first drop.
#[test]
fn check_f31_a_stream_that_is_dropped_ends_and_never_resumes() {
    let _one = ipc();
    let record = ProcessRecord::quiet_with_answer_bounds(
        "resume",
        AnswerBounds {
            unsent_bytes: 64 * 1024,
            large_unsent_bytes: 0,
            ..AnswerBounds::default()
        },
    );
    LATER.store(false, Ordering::SeqCst);
    let service = service(&record, "test", true);
    let first = 20_000;
    let (reply, answers) = channel::<Vec<u8>>().expect("a channel");
    service
        .gate
        .send(Ask::Phased(reply, first, 50))
        .expect("the gate takes it");
    wait_until("the stream to be dropped", || {
        record.answers().dropped() > 0
    });
    // The process reads now, until the queue is empty and the writer has caught up.
    let mut arrived = 0u32;
    while let Ok(answer) = answers.try_recv_timeout(Duration::from_millis(500)) {
        assert_eq!(
            number_of(&answer),
            arrived,
            "a hole in the stream at {arrived}"
        );
        arrived += 1;
    }
    assert!(arrived > 0, "the process got none of its answers");
    assert!((arrived as usize) < first, "the stream was not dropped");
    // The service answers on, and the process is reading: nothing more arrives, and the channel
    // is closed.
    LATER.store(true, Ordering::SeqCst);
    match answers.try_recv_timeout(Duration::from_secs(10)) {
        Ok(answer) => panic!(
            "answer {} arrived after the stream was dropped at {arrived}",
            number_of(&answer)
        ),
        Err(TryReceiveError::ReceiveError(ReceiveError::Disconnected)) => {},
        Err(_) => panic!("the stream did not end"),
    }
}

/// A fetch for the process's own origin, as a page makes it.
fn fetch(own: &ServoUrl) -> (CoreResourceMsg, GenericReceiver<FetchResponseMsg>) {
    let (callback, answers) =
        GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback");
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(own.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(own.origin());
    (
        CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)),
        answers,
    )
}

/// The network, a stand-in: it keeps each fetch that it is given, as it does for a request that
/// waits for the server (the callback is the sender that the first process holds, a descriptor).
fn network(
    record: &Arc<ProcessRecord>,
) -> (
    GenericSender<CoreResourceMsg>,
    Arc<Mutex<Vec<CoreResourceMsg>>>,
) {
    let (target, port) = channel::<CoreResourceMsg>().expect("a channel");
    let held: Arc<Mutex<Vec<CoreResourceMsg>>> = Arc::default();
    {
        let held = Arc::clone(&held);
        thread::spawn(move || {
            while let Ok(message) = port.recv() {
                held.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(message);
            }
        });
    }
    (
        gate_answering(
            record,
            resource::CHANNEL,
            target,
            resource::rule,
            resource::turned_away,
        ),
        held,
    )
}

/// The reviewer's page of round 1: 400 fetches in flight at once, and then a request on another
/// channel (a font request is a request with a sender that waits for the answer). The 400 callbacks
/// stay open; the other request is answered; and a fetch past the bound of the gate is **answered
/// with a network error**, not dropped.
#[test]
fn check_f31_hundreds_of_fetches_do_not_turn_away_the_requests_of_other_channels() {
    let _one = ipc();
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let record = ProcessRecord::quiet("gallery");
    record.hold_url(&own);
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &own);
    let (to_network, held) = network(&record);
    let other = service(&record, "other", true);

    let fetches = 400;
    let mut answers = Vec::new();
    for _ in 0..fetches {
        let (message, receiver) = fetch(&own);
        to_network.send(message).expect("the gate takes it");
        answers.push(receiver);
    }
    wait_until("the network to hold 400 fetches", || {
        held.lock().unwrap_or_else(PoisonError::into_inner).len() == fetches
    });
    assert_eq!(
        record.answers().turned_away(),
        0,
        "an honest page is turned away"
    );
    assert_eq!(record.refused(), 0);

    // A request on another channel, after them: answered.
    let (reply, reply_answers) = channel::<Vec<u8>>().expect("a channel");
    other
        .gate
        .send(Ask::Reply(reply, 64, 1))
        .expect("the gate takes it");
    assert_eq!(
        reply_answers
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("the request after 400 fetches is answered"))
            .len(),
        64
    );

    // And the network answers a fetch: the page gets it.
    let first = held
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(0);
    let CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)) = first else {
        panic!("a fetch");
    };
    callback
        .send(FetchResponseMsg::ProcessResponseChunk(
            builder.id,
            bytes::Bytes::from_static(b"hello"),
        ))
        .expect("the network answers");
    let received = answers[0]
        .try_recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("the page gets the answer"));
    assert!(matches!(
        received,
        FetchResponseMsg::ProcessResponseChunk(..)
    ));
}

/// A fetch that is turned away at the bound of its gate is answered with a network error, through
/// the queue that serves the process's answers, and the gate goes on.
#[test]
fn check_f31_a_fetch_that_is_turned_away_is_answered_with_a_network_error() {
    let _one = ipc();
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let record = ProcessRecord::quiet_with_answer_bounds(
        "turned-away",
        AnswerBounds {
            channels: 8,
            per_channel: 4,
            ..AnswerBounds::default()
        },
    );
    record.hold_url(&own);
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &own);
    let (to_network, held) = network(&record);

    let mut answers = Vec::new();
    for _ in 0..12 {
        let (message, receiver) = fetch(&own);
        to_network.send(message).expect("the gate takes it");
        answers.push(receiver);
    }
    wait_until("the gate to have read them all", || {
        record.answers().turned_away() > 0 &&
            held.lock().unwrap_or_else(PoisonError::into_inner).len() + record.refused() == 12
    });
    let passed = held.lock().unwrap_or_else(PoisonError::into_inner).len();
    assert!(
        (1..=4).contains(&passed),
        "{passed} fetches passed a bound of 4"
    );
    // Each fetch that was turned away got its answer: a network error, and then the end.
    let mut errors = 0;
    for receiver in &answers {
        if let Ok(FetchResponseMsg::ProcessResponse(_, Err(error))) =
            receiver.try_recv_timeout(Duration::from_millis(500))
        {
            assert!(
                format!("{error:?}").contains("answers for as many requests"),
                "the refusal names the bound: {error:?}"
            );
            errors += 1;
        }
    }
    assert_eq!(
        errors,
        12 - passed,
        "every fetch that was turned away is answered"
    );
    let refusal = record
        .refusals()
        .into_iter()
        .next()
        .expect("a refusal was recorded");
    assert!(
        refusal.reason.contains("bound"),
        "the log names the bound: {}",
        refusal.line()
    );
}

/// A process has `channels` senders in all its gates, and no gate more than `per_channel`: what a
/// page keeps waiting on one channel leaves room on the others.
#[test]
fn check_f31_one_gate_cannot_take_all_the_senders_of_a_process() {
    let _one = ipc();
    let record = ProcessRecord::quiet_with_answer_bounds(
        "two-gates",
        AnswerBounds {
            channels: 8,
            per_channel: 6,
            ..AnswerBounds::default()
        },
    );
    let a = service(&record, "a", false);
    let b = service(&record, "b", false);
    let mut keep = Vec::new();
    let mut ask = |service: &Service, times: usize| {
        for _ in 0..times {
            let (reply, unread) = channel::<Vec<u8>>().expect("a channel");
            service
                .gate
                .send(Ask::Reply(reply, 64, 1))
                .expect("the gate takes it");
            keep.push(unread);
        }
    };
    // The first gate asks for 9: it holds 6, and the 3 over are turned away.
    ask(&a, 9);
    wait_until("the first gate to be read", || {
        a.read.load(Ordering::SeqCst) == 6 && record.refused() == 3
    });
    assert_eq!(record.answers().open_channels(), 6);
    // The second gate still has room for the other 2 of the process, and no more.
    ask(&b, 3);
    wait_until("the second gate to be read", || {
        b.read.load(Ordering::SeqCst) == 2 && record.refused() == 4
    });
    assert_eq!(record.answers().open_channels(), 8);
    assert_eq!(record.answers().turned_away(), 4);
    let refusals = record.refusals();
    assert!(
        refusals
            .iter()
            .all(|refusal| refusal.reason.contains("bound")),
        "every refusal names the bound: {:?}",
        refusals
            .iter()
            .map(|refusal| refusal.line())
            .collect::<Vec<_>>()
    );
}

/// Round 2 of the second review (A): an answer in shared memory costs its **length**, not the
/// index that the message holds. The writer is stopped by an answer of 4 MiB into a sender that
/// is never read, and 48 answers of 16 MiB of shared memory follow into senders that are never
/// read either: the bound of 32 MiB lets one of them wait behind the first, the bound of the large
/// answers (256 MiB, #1617) fifteen more, and the others are dropped, **and what the first process
/// holds does not grow with them** (it held 768 MiB while the queue said 4 MiB).
#[test]
fn check_f31_an_answer_in_shared_memory_is_counted_by_its_length() {
    let _one = ipc();
    let record = ProcessRecord::quiet("shared-memory");
    let service = service(&record, "test", true);
    let (stopper, _stopped) = channel::<Vec<u8>>().expect("a channel");
    service
        .gate
        .send(Ask::Reply(stopper, 4 << 20, 1))
        .expect("the gate takes it");
    wait_until("the writer to be stopped", || {
        record.answers().unsent() == 1
    });
    thread::sleep(Duration::from_millis(200));
    let before = resident();

    let asks = 48;
    let size = 16 << 20;
    let mut keep = Vec::new();
    for _ in 0..asks {
        let (reply, unread) = channel::<GenericSharedMemory>().expect("a channel");
        service
            .gate
            .send(Ask::Shm(reply, size))
            .expect("the gate takes it");
        keep.push(unread);
    }
    wait_until("the service to have answered them all", || {
        service.read.load(Ordering::SeqCst) == asks + 1
    });
    let answers = record.answers();
    wait_until("the answers to be queued or dropped", || {
        let (unsent, dropped) = (answers.unsent(), answers.dropped());
        thread::sleep(Duration::from_millis(100));
        unsent + dropped == asks + 1 && unsent == answers.unsent()
    });
    assert!(
        answers.dropped() >= asks - 16,
        "{} of {asks} answers of 16 MiB were dropped: they were counted at a few bytes each",
        answers.dropped()
    );
    assert!(
        answers.unsent_bytes() >= size,
        "the queue says {} bytes wait, and an answer of {size} bytes does",
        answers.unsent_bytes()
    );
    assert!(
        answers.unsent_bytes() <=
            answers.bounds().unsent_bytes + answers.bounds().large_unsent_bytes,
        "{} bytes wait",
        answers.unsent_bytes()
    );
    let grown = resident().saturating_sub(before);
    assert!(
        grown < 352 << 20,
        "the first process holds {} MiB more for a process that reads nothing",
        grown >> 20
    );
    // Each sender whose answer was dropped is closed: the process sees the end and no hole.
    let closed = keep
        .iter()
        .filter(|unread| {
            matches!(
                unread.try_recv_timeout(Duration::from_millis(200)),
                Err(TryReceiveError::ReceiveError(ReceiveError::Disconnected))
            )
        })
        .count();
    assert!(closed >= asks - 16, "{closed} senders were closed");
}

/// Round 2 of the review (P2 of the Reviewer): measuring an answer must not take what it carries
/// out of it. An answer that is a `GenericReceiver` arrives, and what is waiting in its channel
/// is read; an answer that is a plain `IpcReceiver` (which a measure would take the descriptor
/// out of, so that it arrived dead and the process waited for ever) is turned away at the
/// sender, whole, with the reason in the log, and nothing is passed on.
#[test]
fn check_f31_an_answered_receiver_arrives_and_a_plain_one_is_turned_away() {
    let _one = ipc();
    let record = ProcessRecord::quiet("receivers");
    let service = service(&record, "test", true);
    let (reply, answers) = channel::<GenericReceiver<u32>>().expect("a channel");
    service
        .gate
        .send(Ask::Receiver(reply))
        .expect("the gate takes it");
    let receiver = answers
        .try_recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("the receiver did not arrive"));
    assert_eq!(
        receiver
            .try_recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("what was sent into the receiver did not arrive")),
        511
    );

    let (reply, _unread) = channel::<IpcReceiver<u32>>().expect("a channel");
    service
        .gate
        .send(Ask::PlainReceiver(reply))
        .expect("the gate takes it");
    wait_until("the gate to have refused it", || record.refused() == 1);
    let refusals = record.refusals();
    assert!(
        refusals[0].reason.contains("IpcReceiver"),
        "the log names the reason: {}",
        refusals[0].line()
    );
    assert_eq!(
        service
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len(),
        0,
        "a message that was turned away is not passed on"
    );
}
