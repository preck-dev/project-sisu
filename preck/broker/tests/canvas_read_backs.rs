// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Checks 39 and 59: the shared memory of an answer that waits in a process's queue is in that
//! process's share of the descriptor budget (#532). Here the answers are the pixels that the
//! canvas gate's `GetImageData` asks for: each is a region of its own, however small the canvas.
//! The first of them are in the process's own allowance, so a process that reads is answered also
//! when others have filled the budget. The canvas thread is a stand-in that answers as the real one does.
//!
//! It counts the regions that the whole program holds, so it is the only test that runs in it.

#![cfg(target_os = "linux")]

use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use euclid::default::Size2D;
use ipc_channel::ipc;
use pixels::SharedSnapshot;
use preck_broker::constellation::rule;
use preck_broker::{
    AnswerBounds, DESCRIPTORS_OF_A_SENDER, DescriptorBudget, ProcessRecord,
    QUEUED_REGIONS_OF_A_PROCESS,
};
use servo_base::generic_channel::{
    GenericReceiver, GenericSender, ReceiveError, TryReceiveError, channel, proxy_ipc_sender,
    use_ipc,
};
use servo_base::id::{PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId};
use servo_canvas_traits::canvas::{CanvasCommand, CanvasId, CanvasMsg};
use servo_config::opts::{self, Opts};
use servo_constellation_traits::ScriptToConstellationMessage;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::IdNamespace;

/// How many read-backs the process that does not read asks for: more than its share holds.
const ASKED: usize = 28;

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

/// The regions of shared memory that this program holds a descriptor of.
fn regions_held() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .expect("the descriptors")
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .filter(|target| target.to_string_lossy().contains("memfd:"))
        .count()
}

/// A content process with one page, and its gate to the canvas thread.
fn process(
    namespace: u32,
    budget: &Arc<DescriptorBudget>,
    thread: &GenericSender<CanvasMsg>,
) -> (Arc<ProcessRecord>, GenericSender<CanvasMsg>) {
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let record = ProcessRecord::quiet_with_budget(
        format!("test {namespace}"),
        AnswerBounds::default(),
        Arc::clone(budget),
    );
    let webview = WebViewId::new(PainterId::from(IdNamespace(namespace)));
    let pipeline = PipelineId {
        namespace_id: PipelineNamespaceId(namespace),
        index: servo_base::id::Index::new(1).expect("an index"),
    };
    record.hold_url(&own);
    record.hold_pipeline(pipeline, webview, &own);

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
        .send(Some((thread.clone(), CanvasId(u64::from(namespace)))))
        .expect("the first process's reply");
    let (gate, _) = answers
        .recv()
        .expect("an answer")
        .expect("a canvas for the process");
    drop(interposed);
    wait_until("the request for a canvas to be done with", || {
        record.answers().descriptors() == 0
    });
    (record, gate)
}

/// Ask for the pixels of the canvas `id`, and return where they arrive.
fn read_back(gate: &GenericSender<CanvasMsg>, id: u64) -> GenericReceiver<SharedSnapshot> {
    let (reply, pixels) = channel::<SharedSnapshot>().expect("a channel");
    gate.send((CanvasId(id), vec![CanvasCommand::GetImageData(None, reply)]))
        .expect("the gate is there");
    pixels
}

#[test]
fn check_59_queued_read_backs_of_a_canvas_are_within_the_share() {
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    assert!(use_ipc(), "the channels are between processes");
    PipelineNamespace::install(PipelineNamespaceId(9));

    // The canvas thread: what it is asked is answered by this test, in its own time.
    let (thread_sender, port) = channel::<CanvasMsg>().expect("a channel");
    let (asked_sender, asked) = mpsc::channel();
    thread::spawn(move || {
        while let Ok((_, commands)) = port.recv() {
            for command in commands {
                if let CanvasCommand::GetImageData(_, reply) = command {
                    let _ = asked_sender.send(reply);
                }
            }
        }
    });
    let take = || -> GenericSender<SharedSnapshot> {
        asked
            .recv_timeout(Duration::from_secs(20))
            .expect("the canvas thread is asked")
    };
    let answer = |reply: &GenericSender<SharedSnapshot>| {
        reply
            .send(SharedSnapshot::cleared(Size2D::new(1, 1)))
            .expect("the first process reads the answer");
    };

    let budget = DescriptorBudget::for_limit(400);
    let (record, gate) = process(3, &budget, &thread_sender);
    let answers = record.answers();

    // The process does not read, and the writer stands in one large answer.
    let (theirs, unread) = ipc::channel::<Vec<u8>>().expect("a channel");
    let stopper = proxy_ipc_sender(&answers.scope_of("test"), theirs).expect("admitted");
    stopper.send(vec![0; 4 << 20]).expect("sent");
    wait_until("the large answer to be queued", || answers.unsent() == 1);
    assert_eq!(regions_held(), 0);

    let pixels: Vec<_> = (0..ASKED).map(|_| read_back(&gate, 3)).collect();
    // Every request is read before the first is answered, so that none of the answers that are
    // dropped makes room for a later one.
    let replies: Vec<_> = (0..ASKED).map(|_| take()).collect();
    replies.iter().for_each(answer);
    wait_until("each answer to be queued or dropped", || {
        answers.unsent() - 1 + answers.dropped() == ASKED
    });
    let queued = answers.unsent() - 1;
    let dropped = answers.dropped();
    assert!(
        dropped > 0,
        "all {ASKED} are queued: nothing is over the share"
    );
    assert!(
        queued > QUEUED_REGIONS_OF_A_PROCESS,
        "only {queued} are queued: none is in the budget"
    );
    assert_eq!(record.refused(), 0, "each request was passed on");
    drop(replies);
    drop(stopper);
    // The regions over the allowance are in the budget.
    wait_until("the dropped answers to let go of their senders", || {
        answers.descriptors() ==
            DESCRIPTORS_OF_A_SENDER * (1 + queued) + queued - QUEUED_REGIONS_OF_A_PROCESS
    });
    assert!(
        answers.descriptors() <= budget.most() / 2,
        "{} descriptors are held",
        answers.descriptors()
    );
    wait_until(
        "the first process to hold a region for each queued answer only",
        || regions_held() == queued,
    );

    // The canvas thread still answers another process.
    let (other, other_gate) = process(4, &budget, &thread_sender);
    let others = read_back(&other_gate, 4);
    answer(&take());
    assert!(
        others
            .try_recv_timeout(Duration::from_secs(20))
            .ok()
            .expect("the other process is answered")
            .is_whole()
    );
    assert_eq!(other.answers().dropped(), 0);

    // The process reads: what was queued arrives, and the dropped answers' senders are closed.
    assert_eq!(unread.recv().expect("the large answer").len(), 4 << 20);
    let mut arrived = 0;
    let mut closed = 0;
    for pixels in pixels {
        match pixels.try_recv_timeout(Duration::from_secs(20)) {
            Ok(snapshot) => {
                assert!(snapshot.is_whole());
                arrived += 1;
            },
            Err(TryReceiveError::ReceiveError(ReceiveError::Disconnected)) => closed += 1,
            Err(_) => panic!("neither answered nor closed"),
        }
    }
    assert_eq!((arrived, closed), (queued, dropped));
    wait_until("everything to be given back", || {
        answers.descriptors() == 0 && regions_held() == 0
    });

    // Others fill the whole budget while a read-back of a process that reads is being made: the
    // answer is in the process's own allowance, and arrives.
    let pixels = read_back(&gate, 3);
    let reply = take();
    let others = fill(&budget);
    assert!(budget.used() >= budget.most(), "{}", budget.used());
    let dropped = answers.dropped();
    answer(&reply);
    assert!(
        pixels
            .try_recv_timeout(Duration::from_secs(20))
            .ok()
            .expect("the process is answered")
            .is_whole()
    );
    assert_eq!(answers.dropped(), dropped);
    drop(others);
}

/// Processes that have senders answered into until the budget has no room for one more.
fn fill(budget: &Arc<DescriptorBudget>) -> Vec<(Arc<ProcessRecord>, Vec<ipc::IpcSender<u8>>)> {
    let mut others = Vec::new();
    while budget.used() < budget.most() {
        let record =
            ProcessRecord::quiet_with_budget("filler", AnswerBounds::default(), Arc::clone(budget));
        let scope = record.answers().scope_of("test");
        let senders = std::iter::from_fn(|| {
            let (theirs, _) = ipc::channel::<u8>().expect("a channel");
            proxy_ipc_sender(&scope, theirs).ok()
        })
        .collect();
        others.push((record, senders));
    }
    others
}
