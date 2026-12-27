// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 32 and the first process's descriptors (issue #400, the second review of slice 2).
//!
//! A request to the font service carries the sender for its answer, which is a descriptor of the
//! first process once the request has been read off the channel. The gate of a content process
//! can stop in two places: while it answers a refusal into a sender that the process never reads
//! (the answers pile up in the socket and a send waits), and while it passes a request on to a
//! service that has fallen behind. While it is stopped, nothing in front of it may keep the
//! requests that come after: the IPC router, which reads every request at once into a queue with
//! no end, did, and 3,000 requests held 2,700 descriptors (12 to 4,736 in a third of a second
//! with 5,000 more), which is what the engine's limit of 8,192 is made of. Before the gate there
//! was, the font service read its own port, and the socket bounded it.
//!
//! So each test counts the descriptors **at their peak, while the flood goes through**, for both
//! of the places, and then shows that the gate is not left stopped for good: when the process
//! reads its answers, or the service reads its port, the requests that follow are answered.
//!
//! The channels are real ones between processes (`multiprocess`): with crossbeam channels a
//! request holds no descriptor, and the count could not fail. This file has one test that runs
//! the two floods in turn, because it counts the descriptors of the whole program, and so must
//! be the only test that runs in it; and because it switches IPC on for the whole program.

#![cfg(any(target_os = "linux", windows))]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use fonts_traits::{ProcessFontRequest, SystemFontServiceMessage, SystemFontServiceProxySender};
use preck_broker::{AnswerBounds, ProcessRecord, admit_font_service};
use servo_base::generic_channel::{GenericSender, channel, use_ipc};
use servo_base::id::{PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use style::values::computed::font::{GenericFontFamily, SingleFontFamily};
use webrender_api::{FontKey, IdNamespace};

#[path = "support/descriptor_limit.rs"]
mod descriptor_limit;

#[path = "support/open_handles.rs"]
mod open_handles;

use open_handles::{FLOOD, UNREAD};

/// How many senders that the first process answers into one of the process's gates may hold in
/// these tests: a bound that is small enough for a flood to pass it without filling the
/// descriptors of a test program (the engine's is [`preck_broker::MOST_ANSWER_CHANNELS`]).
const MOST_ANSWER_CHANNELS: usize = 256;

/// How many descriptors above the count before the flood the peak may be. The request that the
/// gate has in hand and its way back, the one that the thread that sends is making, and the ones
/// that counting uses: 16. And, since the gate replaces the senders of a message with ones that the
/// first process answers into (F31), **three for each such sender** that the first process still
/// holds, the process's own, the way in and the way out, **for as many as
/// [`MOST_ANSWER_CHANNELS`]**: a flood that is passed on to a service that does not read leaves the
/// requests in the service's socket, each with its sender open in the first process. A flood kept
/// by the router is `FLOOD` more, which is what this test is for. On Windows also the handles of the
/// requests that wait ([`UNREAD`]; none on Linux).
const MOST_ABOVE: usize = 3 * MOST_ANSWER_CHANNELS + 16 + UNREAD;

/// The number of descriptors once it has stood still for 100 milliseconds (it settles at most 20
/// seconds after the last answer).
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

/// A thread that counts the descriptors all the while, for the peak: the router that reads every
/// request at once, and a gate that keeps what it reads, each use up a descriptor for every
/// request at some moment, and the count after the flood would not show it.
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

/// A content process that holds one page: its window's painter, and the painter of a window of
/// another process.
fn process() -> (Arc<ProcessRecord>, PainterId, PainterId) {
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let record = ProcessRecord::quiet_with_answer_bounds(
        "test",
        AnswerBounds::with_channels(MOST_ANSWER_CHANNELS),
    );
    // The floods here are longer than what ends a process, and are to be read to their end.
    record.never_end_for_testing();
    let own_painter = PainterId::from(IdNamespace(3));
    record.hold_url(&own);
    record.hold_pipeline(
        PipelineId {
            namespace_id: PipelineNamespaceId(1),
            index: servo_base::id::Index::new(1).expect("an index"),
        },
        WebViewId::new(own_painter),
        &own,
    );
    (record, own_painter, PainterId::from(IdNamespace(4)))
}

/// What the flood does to the first process while the gate is stopped. The flood is sent by a
/// thread of its own (a send waits when the gate's channel is full, as it should), and ends with
/// `last`, the one request that is allowed and has an answer of its own.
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

#[test]
fn check_32_a_stopped_font_gate_keeps_at_most_a_few_descriptors_of_the_first_process() {
    // The limit on descriptors that the engine runs under.
    descriptor_limit::raise();
    // Channels between processes, as in the engine with several processes: a request in such a
    // channel is a descriptor of the process that holds it.
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    assert!(use_ipc(), "the channels are between processes");
    // The namespace of ids is one for each thread: this thread makes the numbers of the page.
    PipelineNamespace::install(PipelineNamespaceId(9));

    unread_refusals();
    stalled_service();
}

/// Refused requests, sent with `ask`, until the answers no longer fit into the way back that is
/// never read, and the thread that writes them is stopped. The flood alone need not get there: on
/// a machine where the gate is faster than that thread, most of the flood is turned away at the
/// bound with no answer, and a pipe of Windows takes thousands of the answers that are left.
fn fill_the_way_back(record: &ProcessRecord, ask: impl Fn()) {
    // Fewer at once than the gate may hold, so that none of them is turned away.
    const AT_ONCE: usize = MOST_ANSWER_CHANNELS / 4;
    let start = Instant::now();
    loop {
        // Until the answers are all written, or none has been written for half a second.
        let mut written = record.answers().written();
        let mut since = Instant::now();
        while record.answers().open_channels() > 0 {
            if since.elapsed() > Duration::from_millis(500) {
                return;
            }
            thread::sleep(Duration::from_millis(1));
            let now = record.answers().written();
            if now != written {
                written = now;
                since = Instant::now();
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the way back that is never read is not full after {written} answers"
        );
        let refused = record.refused();
        for _ in 0..AT_ONCE {
            ask();
        }
        wait_until("the requests are refused", || {
            record.refused() == refused + AT_ONCE
        });
    }
}

/// The gate stops in `answer_refusal`: the process asks for the keys of a window that it holds no
/// page of, again and again, with a way back that it never reads. Each refusal is answered into
/// it, and once the socket is full the answer waits.
fn unread_refusals() {
    let (record, own_painter, foreign_painter) = process();
    // The service, a stand-in that answers each key.
    let (service, port) = channel::<SystemFontServiceMessage>().expect("a channel");
    let reached = Arc::new(Mutex::new(0usize));
    {
        let reached = Arc::clone(&reached);
        thread::spawn(move || {
            while let Ok(message) = port.recv() {
                if let SystemFontServiceMessage::GetFontKey(_, reply) = message {
                    *reached.lock().unwrap_or_else(PoisonError::into_inner) += 1;
                    let _ = reply.send(FontKey::new(IdNamespace(77), 1));
                }
            }
        });
    }
    let gated = admit_font_service(&record, &SystemFontServiceProxySender(service)).0;

    // The gate, the stand-in and the router have all started: a request that is allowed, answered.
    let (reply, answers) = channel::<FontKey>().expect("a channel");
    gated
        .send(SystemFontServiceMessage::GetFontKey(own_painter, reply))
        .expect("the gate takes it");
    answers
        .try_recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| panic!("an answer"));
    let before = settled_descriptors();

    // The way back that the process never reads: the one sender, sent again and again.
    let (never_read, unread) = channel::<FontKey>().expect("a channel");
    let (last_reply, last_answer) = channel::<FontKey>().expect("a channel");
    let to_unread = never_read.clone();
    let (peak, flood) = flood_peak(before, {
        let gated = gated.clone();
        move || {
            for _ in 0..FLOOD {
                if gated
                    .send(SystemFontServiceMessage::GetFontKey(
                        foreign_painter,
                        never_read.clone(),
                    ))
                    .is_err()
                {
                    return;
                }
            }
        }
    });
    open_handles::report("font gate, refusals never read", before, peak, MOST_ABOVE);
    assert!(
        peak <= before + MOST_ABOVE,
        "{FLOOD} refused requests with a way back that is never read: the first process had \
         {before} descriptors, and at most {peak} while they went through"
    );

    // The gate is not stopped: all of the flood is refused while the process still holds the way
    // back that it never reads (a request that comes while the process has `MOST_ANSWER_CHANNELS`
    // senders is refused as unreadable, with nothing owed: this counts it as refused too).
    let waiting_since = Instant::now();
    while record.refused() != FLOOD {
        assert!(
            waiting_since.elapsed() < Duration::from_secs(20),
            "the flood is not refused after 20 seconds: {} refused, {} turned away at the bound, \
             {} answers dropped, {} written, {} senders open, {} unsent",
            record.refused(),
            record.answers().turned_away(),
            record.answers().dropped(),
            record.answers().written(),
            record.answers().open_channels(),
            record.answers().unsent()
        );
        thread::sleep(Duration::from_millis(5));
    }
    flood.join().expect("the thread that sends");
    println!(
        "font gate, refusals never read: {} answers written, {} requests turned away at the bound, \
         {} senders open after the flood",
        record.answers().written(),
        record.answers().turned_away(),
        record.answers().open_channels()
    );
    // While the process holds the way back and never reads it, the answers wait in the first
    // process's queue and each holds the count of its sender: the process stays at its bound
    // (review of #511, round 2), and a request that comes then is turned away.
    fill_the_way_back(&record, || {
        gated
            .send(SystemFontServiceMessage::GetFontKey(
                foreign_painter,
                to_unread.clone(),
            ))
            .expect("the gate takes it");
    });
    assert!(
        record.answers().open_channels() > 0,
        "the answers that wait hold the count of their senders"
    );
    // The process lets go of the way back: the answers that wait fail, and what the first
    // process held for it is let go of.
    drop(unread);
    wait_until("the answers that waited are done with", || {
        record.answers().unsent() == 0 && record.answers().open_channels() == 0
    });
    // And the request after the flood reaches the service, and is answered.
    gated
        .send(SystemFontServiceMessage::GetFontKey(
            own_painter,
            last_reply,
        ))
        .expect("the gate takes it");
    wait_until("the request after the flood reaches the service", || {
        *reached.lock().unwrap_or_else(PoisonError::into_inner) == 2
    });
    drop(last_answer);
    let (reply, answers) = channel::<FontKey>().expect("a channel");
    gated
        .send(SystemFontServiceMessage::GetFontKey(own_painter, reply))
        .expect("the gate takes it");
    assert_eq!(
        answers
            .try_recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| panic!("a request after the flood is answered")),
        FontKey::new(IdNamespace(77), 1)
    );
    assert_eq!(
        *reached.lock().unwrap_or_else(PoisonError::into_inner),
        3,
        "only the three allowed requests reached the service"
    );
}

/// The gate stops in `target.send`: the service has fallen behind (it does not read its port),
/// and the requests that are allowed wait to be passed on.
fn stalled_service() {
    let (record, _, _) = process();
    let (service, port) = channel::<SystemFontServiceMessage>().expect("a channel");
    let gated = admit_font_service(&record, &SystemFontServiceProxySender(service)).0;

    // The gate and the router have started: one message reaches the service.
    gated
        .send(SystemFontServiceMessage::Ping)
        .expect("the gate takes it");
    assert!(matches!(
        port.try_recv_timeout(Duration::from_secs(5)),
        Ok(SystemFontServiceMessage::Ping)
    ));
    let before = settled_descriptors();

    // What the process asks for all the time, with a way back that it reads (it does not matter:
    // the request is not answered, the service is behind).
    let (reply, answers) = channel().expect("a channel");
    let (peak, flood) = flood_peak(before, {
        let gated: GenericSender<SystemFontServiceMessage> = gated;
        move || {
            for _ in 0..FLOOD {
                if gated
                    .send(SystemFontServiceMessage::GetFontTemplates(
                        None,
                        SingleFontFamily::Generic(GenericFontFamily::Serif),
                        reply.clone(),
                    ))
                    .is_err()
                {
                    return;
                }
            }
            let _ = gated.send(SystemFontServiceMessage::Ping);
        }
    });
    open_handles::report(
        "font gate, a service that does not read",
        before,
        peak,
        MOST_ABOVE,
    );
    assert!(
        peak <= before + MOST_ABOVE,
        "{FLOOD} requests for a service that does not read: the first process had {before} \
         descriptors, and at most {peak} while they went through"
    );

    // The gate is not left stopped for good: when the service reads again, every request that was
    // allowed is passed on, and the one after them as well. A process has at most
    // `MOST_ANSWER_CHANNELS` requests with a sender waiting for the first process's threads (F31);
    // a request that comes while it has that many is refused, with its sender dropped.
    let mut passed = 0;
    loop {
        match port.try_recv_timeout(Duration::from_secs(20)) {
            // The gate sends it on with the number of its process.
            Ok(SystemFontServiceMessage::ForProcess(
                _,
                ProcessFontRequest::GetFontTemplates(..),
            )) => passed += 1,
            Ok(SystemFontServiceMessage::Ping) => break,
            Ok(_) => panic!("a message that nothing sent"),
            Err(_) => panic!("the service was passed {passed} requests and then none"),
        }
    }
    flood.join().expect("the thread that sends");
    assert!(passed > 0, "no request was passed on");
    assert_eq!(
        passed + record.refused(),
        FLOOD,
        "every request was either passed on or refused"
    );
    drop(answers);
}
