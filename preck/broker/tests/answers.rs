// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! F31 (issue #511): a content process that never reads its answers must not stop a thread of the
//! first process.
//!
//! A message of a content process carries the sender for its answer, and a thread of the first
//! process (the constellation, the WebGL thread, the network, ...) writes the answer into it. A
//! send into a Unix socket whose buffer is full waits until the process reads. The gates read
//! each message inside the process's scope, which replaces every sender in it by one that the
//! first process answers into without waiting (`preck_broker::answers`).
//!
//! The channels are real ones between processes (`multiprocess`), as in the engine, and the test
//! plays both sides in one program: the "process" keeps the receiving end of a reply channel and
//! never reads it, and a stand-in for the constellation answers each request into the sender it
//! reads, **in its own thread, as the real constellation does** (`let _ = sender.send(..)`). An
//! answer is 64 KiB, so the socket's buffer (about 200 KiB) is full after a few of them; without
//! the scope the stand-in is stopped at the fourth answer.

#![cfg(any(target_os = "linux", windows))]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use embedder_traits::{EmbedderMsg, EventLoopWaker, ScriptToEmbedderChan};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{BodyChunkRequest, BodySource, Referrer, RequestBody, RequestBuilder};
use net_traits::{CoreResourceMsg, FetchChannels};
use preck_broker::{AnswerBounds, ProcessRecord, gate, resource};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{
    ANSWER_OVERHEAD, GenericCallback, GenericOneshotSender, GenericSender, TryReceiveError,
    channel, oneshot, use_ipc,
};
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;

/// A message with a sender for its answer, of each kind that a message of a content process
/// carries one: a reply channel, a callback, and a oneshot.
#[derive(Debug, Deserialize, Serialize)]
enum Ask {
    Reply(GenericSender<Vec<u8>>),
    Callback(GenericCallback<Vec<u8>>),
    Once(GenericOneshotSender<Vec<u8>>),
}

/// The size of an answer: the socket holds three of them.
const ANSWER: usize = 64 * 1024;

fn ipc() {
    static ONCE: Once = Once::new();
    // Channels between processes, as in the engine with several processes: with crossbeam channels
    // there is no socket to fill, and the test could not fail.
    ONCE.call_once(|| {
        // The limit on descriptors that the engine runs under, as the tests run in parallel.
        descriptor_limit::raise();
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
    });
    assert!(use_ipc(), "the channels are between processes");
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "waited for {what} for 20 seconds"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// The constellation, a stand-in: it answers each request in the thread that reads it, with a
/// plain blocking send into the sender that it read, as the constellation does, and does nothing
/// else. The number of answers it has made is the first byte of each answer and the count.
fn constellation(record: &Arc<ProcessRecord>) -> (GenericSender<Ask>, Arc<AtomicUsize>) {
    let (target, port) = channel::<Ask>().expect("a channel");
    let answered = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&answered);
    thread::spawn(move || {
        while let Ok(ask) = port.recv() {
            let answer = vec![counter.load(Ordering::SeqCst) as u8; ANSWER];
            match ask {
                Ask::Reply(sender) => {
                    let _ = sender.send(answer);
                },
                Ask::Callback(callback) => {
                    let _ = callback.send(answer);
                },
                Ask::Once(sender) => {
                    let _ = sender.send(answer);
                },
            }
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });
    (gate(record, "test", target, |_, ask| Some(ask)), answered)
}

#[test]
fn check_f31_a_process_that_never_reads_does_not_stop_the_thread_that_answers() {
    ipc();
    let record = ProcessRecord::quiet_with_answer_bounds("never-reads", few_unsent());
    let (gate, answered) = constellation(&record);
    // The process keeps the receiving end of its reply channel, and never reads it.
    let (reply, unread) = channel::<Vec<u8>>().expect("a channel");

    let asks = 200;
    for _ in 0..asks {
        gate.send(Ask::Reply(reply.clone()))
            .expect("the gate takes it");
    }
    wait_until(
        "the constellation to answer all of them (it is stopped at the fourth if it waits for the \
         process)",
        || answered.load(Ordering::SeqCst) == asks,
    );

    // What the process has not read waits in the first process, in a queue of a size that it
    // cannot grow: the answers over it are dropped, not kept.
    let answers = record.answers();
    wait_until(
        "the writer to stand still, with every answer queued or dropped",
        || {
            let (unsent, written, dropped) =
                (answers.unsent(), answers.written(), answers.dropped());
            thread::sleep(Duration::from_millis(100));
            unsent + written + dropped == asks &&
                unsent == answers.unsent() &&
                written == answers.written()
        },
    );
    assert!(
        answers.unsent_bytes() <= UNSENT_BYTES + ANSWER + ANSWER_OVERHEAD,
        "{} bytes of answers wait for a process that does not read, and the queue holds {}",
        answers.unsent_bytes(),
        UNSENT_BYTES
    );
    assert!(
        answers.dropped() > 0,
        "{asks} answers of {ANSWER} bytes to a process that reads none do not fit"
    );

    // The process reads, at last: it gets the answers in the order they were made. Some may be
    // missing in the middle: each request carried a copy of the sender, which is closed by itself,
    // and an answer that finds the queue full is dropped while a later one may fit, once the
    // writer has written the first few. Only a process that has stopped reading sees this (F31 of
    // `docs/design/process-broker.md`, "Copies of one sender").
    let mut read = 0;
    let mut last = None;
    loop {
        match unread.try_recv_timeout(Duration::from_secs(2)) {
            Ok(answer) => {
                assert_eq!(answer.len(), ANSWER);
                assert!(
                    last.is_none_or(|last| last < answer[0]),
                    "answer {} came after answer {last:?}",
                    answer[0]
                );
                last = Some(answer[0]);
                read += 1;
            },
            Err(TryReceiveError::Empty) => break,
            Err(_) => panic!("the process's reply channel failed"),
        }
    }
    assert!(read > 0, "the process was given none of its answers");
    assert_eq!(
        read + answers.dropped(),
        asks,
        "every answer was either given to the process or dropped, and none was lost in between"
    );
    // The first process holds nothing for the senders that were answered into.
    wait_until("the first process to let go of the senders", || {
        answers.open_channels() == 0
    });
}

/// The answers into copies of one sender come in the order in which they were made, although each
/// copy is replaced by a channel of its own. Pages rely on it: `CacheStorage`, `Cache`, the
/// service worker container and `CookieStore` send a copy of one callback with every request, and
/// give each answer to the promise that has waited longest.
#[test]
fn check_f31_answers_into_copies_of_one_sender_come_in_order() {
    ipc();
    let record = ProcessRecord::quiet("copies-of-one-sender");
    let (gate, _answered) = constellation(&record);
    let (reply, answers) = channel::<Vec<u8>>().expect("a channel");

    // As many at once as the bounds on senders and on bytes allow, so that none is dropped.
    let (rounds, asks) = (5, 300);
    for round in 0..rounds {
        for _ in 0..asks {
            gate.send(Ask::Reply(reply.clone()))
                .expect("the gate takes it");
        }
        for ask in 0..asks {
            let answer = answers
                .try_recv_timeout(Duration::from_secs(20))
                .unwrap_or_else(|_| panic!("round {round}: answer {ask} arrives"));
            assert_eq!(
                answer[0],
                (round * asks + ask) as u8,
                "round {round}: answer {ask} is out of order"
            );
        }
        wait_until("the first process to let go of the senders", || {
            record.answers().open_channels() == 0
        });
    }
    assert_eq!(record.answers().dropped(), 0);
}

#[test]
fn check_f31_a_process_that_does_not_read_stops_only_its_own_answers() {
    ipc();
    let hostile = ProcessRecord::quiet("hostile");
    let honest = ProcessRecord::quiet("honest");
    // One stand-in of the constellation serves both, as the real one does: one thread, many
    // processes.
    let (target, port) = channel::<(usize, Ask)>().expect("a channel");
    let answered = Arc::new(AtomicUsize::new(0));
    {
        let answered = Arc::clone(&answered);
        thread::spawn(move || {
            while let Ok((_, ask)) = port.recv() {
                if let Ask::Reply(sender) = ask {
                    let _ = sender.send(vec![7; ANSWER]);
                }
                answered.fetch_add(1, Ordering::SeqCst);
            }
        });
    }
    let hostile_gate = gate(&hostile, "test", target.clone(), |_, message| Some(message));
    let honest_gate = gate(&honest, "test", target, |_, message| Some(message));

    let (hostile_reply, _unread) = channel::<Vec<u8>>().expect("a channel");
    for _ in 0..50 {
        hostile_gate
            .send((0, Ask::Reply(hostile_reply.clone())))
            .expect("the gate takes it");
    }
    wait_until("the hostile process's answers to be taken", || {
        answered.load(Ordering::SeqCst) == 50
    });
    // Its writer is now stuck in a send that the process never lets end.
    wait_until("the hostile process to have answers waiting", || {
        hostile.answers().unsent() > 0
    });

    // The honest process asks the same thread, and is answered.
    let (reply, answers) = channel::<Vec<u8>>().expect("a channel");
    honest_gate
        .send((1, Ask::Reply(reply)))
        .expect("the gate takes it");
    let answer = answers
        .try_recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| {
            panic!("the honest process is answered although another does not read")
        });
    assert_eq!(answer.len(), ANSWER);
    assert_eq!(honest.answers().dropped(), 0);
}

#[test]
fn check_f31_a_callback_that_is_never_read_does_not_stop_the_thread_that_answers() {
    ipc();
    let record = ProcessRecord::quiet("never-reads-a-callback");
    let (gate, answered) = constellation(&record);
    // A callback whose messages the process never reads: `new_blocking` keeps the receiving end.
    let (callback, _unread) = GenericCallback::<Vec<u8>>::new_blocking().expect("a callback");

    let asks = 100;
    for _ in 0..asks {
        gate.send(Ask::Callback(callback.clone()))
            .expect("the gate takes it");
    }
    wait_until("the constellation to answer all of them", || {
        answered.load(Ordering::SeqCst) == asks
    });
    // The constellation is done when the answers are in the first process's senders. They are
    // counted when the process's router has read them from there, which may be later.
    wait_until("an answer to be queued or dropped", || {
        record.answers().dropped() + record.answers().unsent() > 0
    });
}

#[test]
fn check_f31_an_answer_into_a_oneshot_reaches_the_process_that_reads() {
    ipc();
    let record = ProcessRecord::quiet("reads");
    let (gate, answered) = constellation(&record);
    let (sender, receiver) = oneshot::<Vec<u8>>().expect("a oneshot");
    gate.send(Ask::Once(sender)).expect("the gate takes it");
    let answer = receiver.recv().expect("the answer reaches the process");
    assert_eq!(answer.len(), ANSWER);
    assert_eq!(answered.load(Ordering::SeqCst), 1);
    assert_eq!(record.answers().dropped(), 0);

    let (reply, answers) = channel::<Vec<u8>>().expect("a channel");
    gate.send(Ask::Reply(reply)).expect("the gate takes it");
    assert_eq!(
        answers
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("the answer reaches the process"))
            .len(),
        ANSWER
    );
    wait_until("the first process to let go of the senders", || {
        record.answers().open_channels() == 0
    });
}

#[test]
fn check_f31_a_process_may_have_only_so_many_senders_that_are_answered_into() {
    ipc();
    // A bound of a few, so that the test does not fill what an engine's process may (1,024
    // senders cost the first process 3,072 descriptors, and the program of the test has the whole
    // system's limit for all its tests together).
    let most = 32;
    let record = ProcessRecord::quiet_with_answer_bounds(
        "many-senders",
        AnswerBounds {
            channels: most,
            per_channel: most,
            ..AnswerBounds::default()
        },
    );
    // The stand-in keeps every sender it reads and answers none, as the constellation does
    // for a request that waits for something.
    let (target, port) = channel::<Ask>().expect("a channel");
    let held: Arc<Mutex<Vec<Ask>>> = Arc::default();
    {
        let held = Arc::clone(&held);
        thread::spawn(move || {
            while let Ok(ask) = port.recv() {
                held.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(ask);
            }
        });
    }
    let gate = gate(&record, "test", target, |_, ask| Some(ask));

    let extra = 10;
    let mut unreads = Vec::new();
    for _ in 0..most + extra {
        let (reply, unread) = channel::<Vec<u8>>().expect("a channel");
        // The process gives its only sender away with the message.
        gate.send(Ask::Reply(reply)).expect("the gate takes it");
        unreads.push(unread);
    }
    wait_until("the gate to have read them all", || {
        record.refused() == extra &&
            held.lock().unwrap_or_else(PoisonError::into_inner).len() == most
    });
    assert_eq!(record.answers().open_channels(), most);

    // A message that carries more than the process may have is read whole and refused whole, and
    // the sender in it is dropped, so that the process sees what it waits for close.
    let closed = unreads
        .iter()
        .filter(|unread| {
            matches!(
                unread.try_recv_timeout(Duration::from_millis(100)),
                Err(TryReceiveError::ReceiveError(_))
            )
        })
        .count();
    assert_eq!(closed, extra, "the senders over the bound are closed");

    // When the constellation lets go of what it holds, so does the first process.
    held.lock().unwrap_or_else(PoisonError::into_inner).clear();
    wait_until("the first process to let go of the senders", || {
        record.answers().open_channels() == 0
    });
}

/// The body of a request that a page streams (`BodyChunkRequest`): the network asks the process for
/// each chunk through a plain `IpcSender` that the process wrote into the request, which is not a
/// generic sender, so the scope of the gate does not find it. The network's fetch thread asks
/// again and again for a process that never reads, and must not be stopped.
#[test]
fn check_f31_the_body_stream_of_a_request_does_not_stop_the_network_that_asks_for_chunks() {
    ipc();
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let record = ProcessRecord::quiet_with_answer_bounds("body-stream", few_unsent());
    record.hold_url(&own);
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &own);
    // The process keeps the receiving end of the stream, and never reads it.
    let (stream, _unread) = ipc_channel::ipc::channel::<BodyChunkRequest>().expect("a channel");
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(own.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(own.origin())
    .body(Some(RequestBody::new(stream, BodySource::Object, None)));
    let Some(CoreResourceMsg::Fetch(builder, _)) = resource::rule(
        &record,
        CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch),
    ) else {
        panic!("a request for the process's own origin is passed on");
    };
    let net_side = builder
        .body
        .expect("the body is still there")
        .clone_stream()
        .lock()
        .clone()
        .expect("the stream is still there");

    // The fetch thread of the network asks for chunks until the queue is over its bound and one
    // is dropped. How many the process's socket holds before that differs from machine to
    // machine, so there is no fixed number, only a cap.
    let most_asks = 5_000_000;
    let answers = record.answers();
    let done = Arc::new(AtomicBool::new(false));
    {
        let done = Arc::clone(&done);
        let answers = Arc::clone(answers);
        thread::spawn(move || {
            for _ in 0..most_asks {
                if answers.dropped() > 0 || net_side.send(BodyChunkRequest::Chunk).is_err() {
                    break;
                }
            }
            done.store(true, Ordering::SeqCst);
        });
    }
    let start = Instant::now();
    while !done.load(Ordering::SeqCst) {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "the network is stopped: it is if the process's stream is written into directly"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        answers.unsent_bytes() <= UNSENT_BYTES + 2 * ANSWER_OVERHEAD,
        "{} bytes of asks wait for a process that does not read",
        answers.unsent_bytes()
    );
    assert!(
        answers.dropped() > 0,
        "{most_asks} asks do not fit in the queue"
    );
}

/// The body of a `keepalive` request comes with the request (issue #1061), so the request of a
/// process that has ended since it sent it is passed on, with its stream closed. Without the kept
/// bytes, or without `keepalive`, there is nobody to read the body from, and it is dropped.
#[test]
fn a_kept_body_is_passed_on_for_a_process_that_has_ended() {
    ipc();
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    for (keep_alive, kept, passed) in [
        (true, true, true),
        (true, false, false),
        (false, true, false),
    ] {
        let record = ProcessRecord::quiet_with_answer_bounds("body-ended", few_unsent());
        record.hold_url(&own);
        record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &own);
        record.close();
        let (stream, _unread) = ipc_channel::ipc::channel::<BodyChunkRequest>().expect("a channel");
        let body = RequestBody::new(stream, BodySource::Object, Some(1));
        if kept {
            body.keep(b"x");
        }
        let mut builder = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(own.clone()).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(own.origin())
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .body(Some(body));
        builder.keep_alive = keep_alive;
        let ruled = resource::rule(
            &record,
            CoreResourceMsg::Fetch(
                builder,
                FetchChannels::ResponseMsg(GenericCallback::new(|_| {}).expect("a callback")),
            ),
        );
        assert_eq!(
            ruled.is_some(),
            passed,
            "keepalive {keep_alive}, kept {kept}"
        );
        if let Some(CoreResourceMsg::Fetch(builder, _)) = ruled {
            let body = builder.body.expect("the body is still there");
            assert!(body.clone_stream().lock().is_none(), "the stream is closed");
        }
    }
}

/// A POST whose body is streamed and that is redirected with 307 or 308 (`RequestBody::
/// extract_source`): the network sends `Extract(receiver)` into the stream that the page wrote, and
/// asks for the chunks of the body again through the receiver's other end. The stream is the one
/// the first process answers into; it must not take the receiver's descriptor out of the request
/// when it counts it (the measure of an answer serializes it). Found by the second review of #514
/// (round 3): the redirected body was lost with "Request body stream has already been closed".
#[test]
fn check_f31_a_redirected_request_gets_its_body_again_through_the_stream() {
    ipc();
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let record = ProcessRecord::quiet_with_answer_bounds("body-redirect", few_unsent());
    record.hold_url(&own);
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &own);
    // The process reads its end of the stream, as the page's body handler does.
    let (stream, process_side) =
        ipc_channel::ipc::channel::<BodyChunkRequest>().expect("a channel");
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(own.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(own.origin())
    .body(Some(RequestBody::new(stream, BodySource::Object, None)));
    let Some(CoreResourceMsg::Fetch(builder, _)) = resource::rule(
        &record,
        CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch),
    ) else {
        panic!("a request for the process's own origin is passed on");
    };
    let mut body = builder.body.expect("the body is still there");

    // The network follows a 307: it sends Extract(port) into the stream, and from then on asks
    // for chunks through the new channel.
    assert!(body.extract_source());
    let received = process_side
        .try_recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|error| {
            panic!("the process never got Extract(receiver), the body is lost: {error:?}")
        });
    let BodyChunkRequest::Extract(port) = received else {
        panic!("what arrived is not Extract");
    };
    body.clone_stream()
        .lock()
        .as_ref()
        .expect("the stream is still there")
        .send(BodyChunkRequest::Chunk)
        .expect("the network asks for a chunk of the body again");
    match port.try_recv_timeout(Duration::from_secs(10)) {
        Ok(BodyChunkRequest::Chunk) => {},
        other => panic!("the chunk asked for through the received port did not arrive: {other:?}"),
    }
}

/// Found by the Reviewer (round 4 of #514): after a 307 or 308 the stream that the network writes
/// into (`extract_source` makes it in the first process) must not be one that the process reads
/// as it is. The network writes `Connect` and `Chunk` into it from the router that every fetch
/// uses (`http_loader`), and a process that reads `Extract(receiver)` and then never reads the
/// receiver would stop that router, and every page with it. The first process puts itself between
/// the stream and the process again at every redirect: 20,000 asks into the stream, after one
/// redirect and after a second one, return while the process reads nothing.
#[test]
fn check_f31_a_redirected_request_does_not_stop_the_network_that_asks_for_chunks() {
    flood_after_redirects(1, "body-redirect-flood-1");
    flood_after_redirects(2, "body-redirect-flood-2");
}

/// A request whose body is streamed is redirected `redirects` times, the process reads each
/// `Extract` that it is given and nothing else, and then the network asks 20,000 times.
fn flood_after_redirects(redirects: usize, name: &str) {
    ipc();
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let record = ProcessRecord::quiet_with_answer_bounds(name, few_unsent());
    record.hold_url(&own);
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &own);
    let (stream, process_side) =
        ipc_channel::ipc::channel::<BodyChunkRequest>().expect("a channel");
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(own.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(own.origin())
    .body(Some(RequestBody::new(stream, BodySource::Object, None)));
    let Some(CoreResourceMsg::Fetch(builder, _)) = resource::rule(
        &record,
        CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch),
    ) else {
        panic!("a request for the process's own origin is passed on");
    };
    let mut body = builder.body.expect("the body is still there");

    // The network asks for the chunks 20,000 times through the stream that it has now: a few
    // thousand fill the socket of a stream that the process reads as written. An ask into a
    // stream that is closed fails at once (the request fails), and counts: what the test looks
    // for is a network that is not stopped.
    let ask_20_000_times = |body: &RequestBody| {
        let net_side = body
            .clone_stream()
            .lock()
            .clone()
            .expect("the stream is still there");
        let asked = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&asked);
        thread::spawn(move || {
            for _ in 0..20_000 {
                let _ = net_side.send(BodyChunkRequest::Chunk);
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });
        wait_until(
            "the network to ask 20,000 times after a redirect (it is stopped after a few \
             thousand if the stream that it writes into is the one that the process reads)",
            || asked.load(Ordering::SeqCst) == 20_000,
        );
    };

    // Each redirect: the network sends `Extract(receiver)` through the stream that it has, and
    // the process reads it from the stream that it was given before (the first one, then each
    // `Extract`), and nothing after that.
    let mut reading = process_side;
    for _ in 0..redirects {
        assert!(body.extract_source());
        let BodyChunkRequest::Extract(next) = reading
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|error| panic!("the process never got Extract(receiver): {error:?}"))
        else {
            panic!("what arrived is not Extract");
        };
        reading = next;
    }
    ask_20_000_times(&body);
    let answers = record.answers();
    assert!(
        answers.unsent_bytes() <= UNSENT_BYTES + 2 * ANSWER_OVERHEAD,
        "{} bytes of asks wait for a process that does not read",
        answers.unsent_bytes()
    );
    // The process has read nothing of the last stream, and still holds it.
    drop(reading);
}

/// What `ScriptToEmbedderChan::new_checked` makes: the first process reads the process's messages
/// on a thread of its own, inside the process's scope, so the embedder that answers into the
/// sender of a message (here: a window's list of devices, 64 KiB) is never stopped by a process
/// that does not read it.
#[test]
fn check_f31_a_process_that_does_not_read_does_not_stop_the_embedder() {
    ipc();
    let record = ProcessRecord::quiet_with_answer_bounds("embedder", few_unsent());
    let (to_embedder, from_process) = crossbeam_channel::unbounded();
    let chat = ScriptToEmbedderChan::new_checked(
        to_embedder,
        Box::new(NoWaker),
        record.answers().scope_of("embedder"),
        Some,
        |_| {},
    )
    .expect("a way to the embedder");
    // The embedder, a stand-in: it answers each message in the thread that takes it (the main
    // thread of the first process), with a plain `send`.
    let answered = Arc::new(AtomicUsize::new(0));
    {
        let answered = Arc::clone(&answered);
        thread::spawn(move || {
            while let Ok(message) = from_process.recv() {
                let message_is_marker = matches!(message, EmbedderMsg::TakenByTheWindow(..));
                if let EmbedderMsg::GetSelectedBluetoothDevice(_, _, reply) = message {
                    let _ = reply.send(Some("x".repeat(ANSWER)));
                }
                // The gate's marker is no message of the process (#719).
                if !message_is_marker {
                    answered.fetch_add(1, Ordering::SeqCst);
                }
            }
        });
    }
    // The process never reads the replies.
    let (reply, _unread) = channel::<Option<String>>().expect("a channel");
    let asks = 200;
    for _ in 0..asks {
        chat.send(EmbedderMsg::GetSelectedBluetoothDevice(
            TEST_WEBVIEW_ID,
            Vec::new(),
            reply.clone(),
        ))
        .expect("the gate takes it");
    }
    wait_until(
        "the embedder to answer all of them (it is stopped at the fourth if it waits for the \
         process)",
        || answered.load(Ordering::SeqCst) == asks,
    );
    wait_until("the answers that do not fit to be dropped", || {
        record.answers().dropped() > 0
    });
}

/// The bounds of a process whose queue of answers is short, so that a test fills it with the few
/// answers that the process's socket and the queue hold: the engine's bound on the senders, and
/// `UNSENT_BYTES` of answers.
fn few_unsent() -> AnswerBounds {
    AnswerBounds {
        unsent_bytes: UNSENT_BYTES,
        large_unsent_bytes: 0,
        ..AnswerBounds::default()
    }
}

/// How many bytes of answers that the process has not read may wait, in the tests that fill the
/// queue: thirty-two answers of [`ANSWER`].
const UNSENT_BYTES: usize = 32 * (ANSWER + ANSWER_OVERHEAD);

#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {}
}
