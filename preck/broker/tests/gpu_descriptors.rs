// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Checks 33 and 34 and the first process's descriptors (issue #400, F6).
//!
//! A message to the canvas thread or the WebGL thread can carry a sender for its answer
//! (`GetImageData`, most of the 227 `WebGLCommand`s, `CreateContext`), and a sender is a descriptor
//! of the first process once the message has been read off the channel. A thread that waits (a
//! thread that is behind, an answer that a process never reads) must not have a queue, in front of
//! it or inside it, that a process fills with descriptors until the first process has none left:
//! 12 to 4,736 in a third of a second was measured for the font service in slice 2.
//!
//! So this file counts the descriptors **at their peak, while the flood goes through**, at the three
//! places where a message waits:
//!
//! 1. **`GenericReceiver::route_bounded`**, which the canvas thread and the WebGL thread read their
//!    channels with (before, `route_preserving_errors`, whose queue has no end);
//! 2. **the canvas gate** and **the WebGL gate**, which read their own channels one message at a time,
//!    while the thread behind them does not read;
//! 3. **the WebGL gate while it answers refusals** into a sender that the process never reads.
//!
//! The channels are real ones between processes (`multiprocess`): with crossbeam channels a message
//! holds no descriptor, and the count could not fail. This file has one test that runs the floods in
//! turn, because it counts the descriptors of the whole program, and so must be the only test that
//! runs in it; and because it switches IPC on for the whole program.

#![cfg(any(target_os = "linux", windows))]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use euclid::default::Size2D;
use preck_broker::constellation::rule;
use preck_broker::{AnswerBounds, ProcessRecord, admit_webgl};
use servo_base::generic_channel::{GenericSender, channel, use_ipc};
use servo_base::id::{PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId};
use servo_canvas_traits::canvas::{CanvasCommand, CanvasId, CanvasMsg};
use servo_canvas_traits::webgl::{
    GlType, WebGLChan, WebGLCommand, WebGLContextId, WebGLCreateContextResult, WebGLMsg,
    WebGLMsgSender, WebGLPipeline, WebGLSLVersion, WebGLVersion,
};
use servo_config::opts::{self, Opts};
use servo_constellation_traits::ScriptToConstellationMessage;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::IdNamespace;

mod support;

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;

#[path = "support/open_handles.rs"]
mod open_handles;

use open_handles::{FLOOD, UNREAD};

/// How many senders that the first process answers into one of the process's gates may hold in
/// these tests: a bound that is small enough for a flood to pass it without filling the
/// descriptors of a test program (the engine's is [`preck_broker::MOST_ANSWER_CHANNELS`]).
const MOST_ANSWER_CHANNELS: usize = 256;
use support::{attributes, backtrace, limits};

/// How many descriptors above the count before the flood the peak may be: the message that the
/// gate has in hand and its way back, the one that the thread that sends is making, and the ones
/// that counting uses: 24. And, since the gate replaces the senders of a message with ones that the
/// first process answers into (F31), **three for each such sender** that the first process still
/// holds, for as many as [`MOST_ANSWER_CHANNELS`] (see `font_descriptors.rs`). A flood kept by a
/// router is `FLOOD` more, which is what this test is for. On Windows also the handles of the messages
/// that wait ([`UNREAD`]; none on Linux).
const MOST_ABOVE: usize = 3 * MOST_ANSWER_CHANNELS + 24 + UNREAD;

/// The number of descriptors once it has stood still for 100 milliseconds.
fn settled_descriptors() -> usize {
    let start = Instant::now();
    let mut last = open_handles::count();
    let mut since = Instant::now();
    while since.elapsed() < Duration::from_millis(100) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the descriptors did not settle for 20 seconds"
        );
        thread::sleep(Duration::from_millis(10));
        let now = open_handles::count();
        if now != last {
            last = now;
            since = Instant::now();
        }
    }
    last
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

/// Wait for the thread that sends a flood, but not for ever: a gate that does not read, or a
/// refusal that is not made, would leave it waiting in a full channel, and the test would hang
/// where it should fail.
fn join_flood(flood: JoinHandle<()>) {
    let start = Instant::now();
    while !flood.is_finished() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the flood was not all sent after 20 seconds: the gate stopped reading it"
        );
        thread::sleep(Duration::from_millis(5));
    }
    flood.join().expect("the flood");
}

/// A thread that counts the descriptors all the while, for the peak.
struct Peak {
    peak: Arc<AtomicUsize>,
    counting: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Peak {
    fn start(before: usize) -> Peak {
        let peak = Arc::new(AtomicUsize::new(before));
        let counting = Arc::new(AtomicBool::new(true));
        let thread = {
            let (peak, counting) = (Arc::clone(&peak), Arc::clone(&counting));
            thread::spawn(move || {
                while counting.load(Ordering::Relaxed) {
                    peak.fetch_max(open_handles::count(), Ordering::Relaxed);
                    thread::sleep(Duration::from_micros(100));
                }
            })
        };
        Peak {
            peak,
            counting,
            thread,
        }
    }

    fn stop(self) -> usize {
        self.counting.store(false, Ordering::Relaxed);
        self.thread.join().expect("the thread that counts");
        self.peak.load(Ordering::Relaxed)
    }
}

/// What the flood does to the first process while a thread is stopped. The flood is sent by a
/// thread of its own (a send waits when the channel is full, as it should).
fn flood_peak(
    before: usize,
    send_flood: impl FnOnce() + Send + 'static,
) -> (usize, JoinHandle<()>) {
    let peak = Peak::start(before);
    let flood = thread::spawn(send_flood);
    // Long enough for a router to read the whole flood (it took a third of a second to read
    // 5,000), and for the gate to be stopped by what it cannot send.
    thread::sleep(Duration::from_millis(2000));
    (peak.stop(), flood)
}

/// A content process that holds one page.
fn process() -> (Arc<ProcessRecord>, PainterId, WebViewId, PipelineId) {
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let record = ProcessRecord::quiet_with_answer_bounds(
        "test",
        AnswerBounds::with_channels(MOST_ANSWER_CHANNELS),
    );
    // The floods here are longer than what ends a process, and are to be read to their end.
    record.never_end_for_testing();
    let painter = PainterId::from(IdNamespace(3));
    let webview = WebViewId::new(painter);
    let pipeline = PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: servo_base::id::Index::new(1).expect("an index"),
    };
    record.hold_url(&own);
    record.hold_pipeline(pipeline, webview, &own);
    (record, painter, webview, pipeline)
}

/// A stand-in for a thread of the first process that reads its channel only when `go` is set.
fn stalled<T: for<'de> serde::Deserialize<'de> + serde::Serialize + Send + 'static>(
    go: Arc<AtomicBool>,
    reached: Arc<AtomicUsize>,
    mut each: impl FnMut(T) + Send + 'static,
) -> GenericSender<T> {
    let (sender, port) = channel::<T>().expect("a channel");
    thread::spawn(move || {
        while !go.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(5));
        }
        while let Ok(message) = port.recv() {
            reached.fetch_add(1, Ordering::SeqCst);
            each(message);
        }
    });
    sender
}

#[test]
fn check_33_and_34_a_stopped_thread_keeps_at_most_a_few_descriptors_of_the_first_process() {
    // The limit on descriptors that the engine runs under.
    descriptor_limit::raise();
    // Channels between processes, as in the engine with several processes: a message in such a
    // channel is a descriptor of the process that holds it.
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    assert!(use_ipc(), "the channels are between processes");
    // The namespace of ids is one for each thread: this thread makes the numbers of the page.
    PipelineNamespace::install(PipelineNamespaceId(9));

    a_receiver_that_is_read_with_a_bound();
    a_canvas_thread_that_does_not_read();
    a_webgl_thread_that_does_not_read();
    webgl_refusals_that_are_never_read();
}

/// `route_bounded`: the receiver is not read by anyone while a flood of messages that carry a
/// sender is sent; the queue holds a few, and the rest wait in the kernel's buffer of the channel.
fn a_receiver_that_is_read_with_a_bound() {
    let (sender, receiver) = channel::<GenericSender<u32>>().expect("a channel");
    let before = settled_descriptors();
    let routed = receiver.route_bounded(4);
    let (peak, flood) = flood_peak(before, move || {
        for index in 0..FLOOD as u32 {
            let (reply, _answers) = channel::<u32>().expect("a channel");
            sender.send(reply).expect("the channel is there");
            let _ = index;
        }
    });
    open_handles::report("route_bounded, nobody reads", before, peak, MOST_ABOVE);
    assert!(
        peak <= before + MOST_ABOVE,
        "the flood held {} descriptors of this process at its peak ({before} before): a queue \
         with no end",
        peak - before
    );
    // Nothing is lost: when the queue is read, every message is in it.
    let mut read = 0;
    while read < FLOOD {
        routed
            .recv_timeout(Duration::from_secs(20))
            .expect("a message")
            .expect("a message that reads");
        read += 1;
    }
    join_flood(flood);
}

/// The canvas gate, with a canvas thread that has fallen behind: each message carries the sender
/// of an answer (`GetImageData`).
fn a_canvas_thread_that_does_not_read() {
    let (record, _, webview, pipeline) = process();
    let go = Arc::new(AtomicBool::new(false));
    let reached = Arc::new(AtomicUsize::new(0));
    let thread_sender = stalled::<CanvasMsg>(Arc::clone(&go), Arc::clone(&reached), |_| {});
    // The process asks for a canvas; the constellation (here) answers, as for any process.
    let (reply, answers) = channel().expect("a channel");
    let message = (
        webview,
        pipeline,
        ScriptToConstellationMessage::CreateCanvasPaintThread(Size2D::new(300, 150), reply),
    );
    let (_, _, passed) = rule(&record, message).expect("a request");
    let ScriptToConstellationMessage::CreateCanvasPaintThread(_, interposed) = passed else {
        panic!("the same message");
    };
    interposed
        .send(Some((thread_sender, CanvasId(1))))
        .expect("the first process's reply");
    let (gate, id) = answers
        .recv()
        .expect("an answer")
        .expect("a canvas for the process");
    assert_eq!(id, CanvasId(1));

    let before = settled_descriptors();
    let gate_for_flood = gate.clone();
    let (peak, flood) = flood_peak(before, move || {
        for _ in 0..FLOOD {
            let (reply, _answers) = channel().expect("a channel");
            let _ =
                gate_for_flood.send((CanvasId(1), vec![CanvasCommand::GetImageData(None, reply)]));
        }
    });
    open_handles::report(
        "canvas gate, a thread that does not read",
        before,
        peak,
        MOST_ABOVE,
    );
    assert!(
        peak <= before + MOST_ABOVE,
        "{} descriptors of the first process were held at the peak of a flood to a canvas thread \
         that does not read ({before} before)",
        peak - before
    );
    // The thread reads again: the flood is passed on, to the last message (a message that came
    // while the process had `MOST_ANSWER_CHANNELS` waiting is refused: F31).
    go.store(true, Ordering::Relaxed);
    join_flood(flood);
    wait_until("the canvas thread to read the flood", || {
        reached.load(Ordering::SeqCst) + record.refused() >= FLOOD
    });
    assert!(reached.load(Ordering::SeqCst) > 0, "nothing was passed on");
    drop(gate);
}

/// A WebGL thread that reads `allowed` messages and then waits until `release` is set, and
/// makes a context (number 1) for a `CreateContext` that it reads.
fn webgl_thread(
    allowed: Arc<AtomicUsize>,
    release: Arc<AtomicBool>,
    reached: Arc<AtomicUsize>,
) -> GenericSender<WebGLMsg> {
    let (sender, port) = channel::<WebGLMsg>().expect("a channel");
    let chan = sender.clone();
    thread::spawn(move || {
        loop {
            if allowed.load(Ordering::SeqCst) == 0 && !release.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            let Ok(message) = port.recv() else {
                break;
            };
            // This thread is the only one that reads `allowed`, so a load and a subtraction do.
            if allowed.load(Ordering::SeqCst) > 0 {
                allowed.fetch_sub(1, Ordering::SeqCst);
            }
            reached.fetch_add(1, Ordering::SeqCst);
            if let WebGLMsg::CreateContext(_, _, size, _, reply) = message {
                let _ = reply.send(Ok(WebGLCreateContextResult {
                    sender: WebGLMsgSender::new(WebGLContextId(1), WebGLChan(chan.clone())),
                    limits: limits(),
                    glsl_version: WebGLSLVersion { major: 1, minor: 0 },
                    api_type: GlType::Gl,
                    size,
                }));
            }
        }
    });
    sender
}

fn create(
    webview: WebViewId,
    reply: GenericSender<Result<WebGLCreateContextResult, String>>,
) -> WebGLMsg {
    WebGLMsg::CreateContext(
        webview,
        WebGLVersion::WebGL1,
        Size2D::new(1, 1),
        attributes(),
        reply,
    )
}

/// The WebGL gate, with a WebGL thread that has fallen behind: each command carries the sender of
/// an answer.
fn a_webgl_thread_that_does_not_read() {
    let (record, _, webview, _) = process();
    let (allowed, release) = (
        Arc::new(AtomicUsize::new(1)),
        Arc::new(AtomicBool::new(false)),
    );
    let reached = Arc::new(AtomicUsize::new(0));
    let thread_sender = webgl_thread(
        Arc::clone(&allowed),
        Arc::clone(&release),
        Arc::clone(&reached),
    );
    let gate = admit_webgl(&record, &WebGLPipeline(WebGLChan(thread_sender)))
        .0
        .0;
    // A context for the process, so that its commands are allowed; the thread then stops reading.
    let (reply, answers) = channel().expect("a channel");
    gate.send(create(webview, reply)).expect("the gate");
    let context = answers
        .recv()
        .expect("an answer")
        .expect("a context")
        .sender;
    assert_eq!(context.context_id(), WebGLContextId(1));
    wait_until("the thread to have read the request", || {
        reached.load(Ordering::SeqCst) == 1
    });

    let before = settled_descriptors();
    let sender_of_context = context.clone();
    let (peak, flood) = flood_peak(before, move || {
        for _ in 0..FLOOD {
            let (reply, _answers) = channel().expect("a channel");
            let _ = sender_of_context.send(WebGLCommand::GetContextAttributes(reply), backtrace());
        }
    });
    open_handles::report(
        "WebGL gate, a thread that does not read",
        before,
        peak,
        MOST_ABOVE,
    );
    assert!(
        peak <= before + MOST_ABOVE,
        "{} descriptors of the first process were held at the peak of a flood to a WebGL thread \
         that does not read ({before} before)",
        peak - before
    );
    // The thread reads again: the flood is passed on, to the last command (one that came while the
    // process had `MOST_ANSWER_CHANNELS` waiting is refused: F31).
    release.store(true, Ordering::SeqCst);
    join_flood(flood);
    wait_until("the WebGL thread to read the flood", || {
        reached.load(Ordering::SeqCst) + record.refused() > FLOOD
    });
    drop(context);
    drop(gate);
}

/// The WebGL gate while it answers refusals: the process asks for contexts of a window that it holds
/// no page of, with a way back that it never reads. Each refusal is answered into it, and once
/// the socket is full the answer waits.
fn webgl_refusals_that_are_never_read() {
    let (record, ..) = process();
    let foreign = WebViewId::new(PainterId::from(IdNamespace(4)));
    let (allowed, release) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(true)),
    );
    let reached = Arc::new(AtomicUsize::new(0));
    let thread_sender = webgl_thread(allowed, release, Arc::clone(&reached));
    let gate = admit_webgl(&record, &WebGLPipeline(WebGLChan(thread_sender)))
        .0
        .0;

    let before = settled_descriptors();
    // The way back is made once and kept, and never read: a refusal is answered into it.
    let (to_unread, unread) =
        channel::<Result<WebGLCreateContextResult, String>>().expect("a channel");
    let gate_for_flood = gate;
    let (peak, flood) = flood_peak(before, move || {
        for _ in 0..FLOOD {
            let _ = gate_for_flood.send(create(foreign, to_unread.clone()));
        }
    });
    open_handles::report("WebGL gate, refusals never read", before, peak, MOST_ABOVE);
    assert!(
        peak <= before + MOST_ABOVE,
        "{} descriptors of the first process were held at the peak of a flood of refusals that \
         the process does not read ({before} before)",
        peak - before
    );
    // The gate is not stopped: it has read, and refused, all of the flood while the process still
    // holds the way back that it never reads, and passed on nothing.
    join_flood(flood);
    wait_until("the flood is refused", || record.refused() == FLOOD);
    assert_eq!(
        reached.load(Ordering::SeqCst),
        0,
        "a refused request was passed on"
    );
    // What is owed to the process is bounded: it reads what waited for it, in order, each one the
    // refusal, and the rest was dropped, which it can tell from the senders it has (F31).
    let mut read = 0;
    let deadline = Instant::now() + Duration::from_secs(20);
    // A request that comes while the process has `MOST_ANSWER_CHANNELS` senders that the first
    // process answers into is not read at all (it is a refusal of the gate, with nothing owed): it
    // depends on how fast the router lets go of the senders how many that is.
    let owed_by_now =
        |read: usize| read + record.answers().dropped() + record.answers().turned_away();
    while owed_by_now(read) < FLOOD && Instant::now() < deadline {
        if let Ok(answer) = unread.try_recv_timeout(Duration::from_millis(50)) {
            assert!(
                answer.is_err(),
                "a context was made for a window that the process holds no page of"
            );
            read += 1;
        }
    }
    assert!(read > 0, "the process was given none of its answers");
    assert_eq!(
        owed_by_now(read),
        FLOOD,
        "every request was either not read (too many senders), or its answer was given to the \
         process or dropped"
    );
}
