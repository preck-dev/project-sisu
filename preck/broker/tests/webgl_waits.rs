// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! F39 (h) (issue #858): two messages with which a content process could stop the WebGL thread,
//! which every page shares: `CreateLayerManager`, for which the thread waited for something that
//! only the first process makes, and a `ClientWaitSync` whose time limit has no end. In each test
//! a hostile process sends them, and a second process draws all the while.
//!
//! The stand-in for the WebGL thread waits where the real one did: for the layer manager, and for
//! a fence that is never signalled as long as the driver would have been told to. So what is
//! tested here is the gate. The thread's own half is tested in `components/webgl` (`webxr.rs` and
//! `webgl_thread.rs`).
//!
//! The channels are real ones between processes, which is switched on for the whole program, so
//! these tests have a program of their own.

use std::num::NonZeroU32;
use std::sync::{Arc, Once};
use std::thread;
use std::time::{Duration, Instant};

use euclid::default::Size2D;
use preck_broker::{ProcessRecord, admit_webgl};
use servo_base::generic_channel::{GenericReceiver, GenericSender, channel, use_ipc};
use servo_base::id::{PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId};
use servo_canvas_traits::webgl::{
    GlType, MAX_CLIENT_WAIT_TIMEOUT_WEBGL, WebGLChan, WebGLCommand, WebGLContextId,
    WebGLCreateContextResult, WebGLMsg, WebGLMsgSender, WebGLPipeline, WebGLSLVersion, WebGLSyncId,
    WebGLVersion, WebXRCommand, WebXRLayerManagerId,
};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::IdNamespace;

mod support;

use support::{attributes, backtrace, limits};

/// The longest that one answer to the second process may take.
const SHORT: Duration = Duration::from_secs(1);

/// What stands for a wait without end: far longer than [`SHORT`], and the test still ends.
const WITHOUT_END: Duration = Duration::from_secs(10);

/// How long the hostile process's own answers may take.
const LONG: Duration = Duration::from_secs(20);

const TIMEOUT_EXPIRED: u32 = 0x911B;

/// The WebGL thread, as a stand-in. It notes the time limit of each `ClientWaitSync`.
fn webgl_thread(waits: crossbeam_channel::Sender<u64>) -> WebGLPipeline {
    let (sender, port) = channel::<WebGLMsg>().expect("a channel");
    let chan = WebGLChan(sender);
    let pipeline = WebGLPipeline(chan.clone());
    thread::spawn(move || {
        let mut contexts = 0;
        while let Ok(message) = port.recv() {
            match message {
                WebGLMsg::CreateContext(_, _, size, _, reply) => {
                    contexts += 1;
                    let _ = reply.send(Ok(WebGLCreateContextResult {
                        sender: WebGLMsgSender::new(WebGLContextId(contexts), chan.clone()),
                        limits: limits(),
                        glsl_version: WebGLSLVersion { major: 1, minor: 0 },
                        api_type: GlType::Gl,
                        size,
                    }));
                },
                WebGLMsg::WebXRCommand(WebXRCommand::CreateLayerManager(reply)) => {
                    // The thread's `factory_receiver.recv()`.
                    thread::sleep(WITHOUT_END);
                    let _ = reply.send(Ok(WebXRLayerManagerId::new(NonZeroU32::MIN)));
                },
                WebGLMsg::WebGLCommand(_, WebGLCommand::ClientWaitSync(_, _, limit, reply), _) => {
                    let _ = waits.send(limit);
                    // What the thread did with the number, and `glow` after it.
                    let told = limit as i32 as u64;
                    thread::sleep(Duration::from_nanos(told).min(WITHOUT_END));
                    let _ = reply.send(TIMEOUT_EXPIRED);
                },
                WebGLMsg::WebGLCommand(_, WebGLCommand::Finish(reply), _) => {
                    let _ = reply.send(());
                },
                _ => {},
            }
        }
    });
    pipeline
}

/// A content process that holds one page and one context.
struct Process {
    record: Arc<ProcessRecord>,
    gate: GenericSender<WebGLMsg>,
    context: WebGLMsgSender,
}

fn process(thread: &WebGLPipeline, namespace: u32) -> Process {
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    let record = ProcessRecord::quiet(format!("test {namespace}"));
    let webview = WebViewId::new(PainterId::from(IdNamespace(namespace)));
    record.hold_url(&own);
    record.hold_pipeline(
        PipelineId {
            namespace_id: PipelineNamespaceId(namespace),
            index: servo_base::id::Index::new(1).expect("an index"),
        },
        webview,
        &own,
    );
    let gate = admit_webgl(&record, thread).0.0;
    let (reply, answer) = channel().expect("a channel");
    gate.send(WebGLMsg::CreateContext(
        webview,
        WebGLVersion::WebGL2,
        Size2D::new(1, 1),
        attributes(),
        reply,
    ))
    .expect("the gate");
    let context = answer.recv().expect("an answer").expect("a context").sender;
    Process {
        record,
        gate,
        context,
    }
}

/// The hostile process, the one that draws, and the time limits that reach the thread.
fn two_processes() -> (Process, Process, crossbeam_channel::Receiver<u64>) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        })
    });
    assert!(use_ipc(), "the channels are between processes");
    // The namespace of ids is one for each thread, and each test runs on a thread of its own.
    PipelineNamespace::install(PipelineNamespaceId(9));
    let (to_waits, waits) = crossbeam_channel::unbounded();
    let thread = webgl_thread(to_waits);
    (process(&thread, 1), process(&thread, 2), waits)
}

impl Process {
    /// Ask the WebGL thread for 50 answers, and require each within [`SHORT`].
    fn draw(&self) {
        let mut slowest = Duration::ZERO;
        for _ in 0..50 {
            let (reply, answer) = channel().expect("a channel");
            let asked = Instant::now();
            self.context
                .send(WebGLCommand::Finish(reply), backtrace())
                .expect("the gate");
            assert!(
                answer.try_recv_timeout(SHORT).is_ok(),
                "the second process waited more than {SHORT:?} for the WebGL thread"
            );
            slowest = slowest.max(asked.elapsed());
            thread::sleep(Duration::from_millis(5));
        }
        println!("the slowest answer to the second process took {slowest:?}");
        assert_eq!(self.record.refused(), 0);
    }

    fn wait_for_a_fence(&self, limit: u64) -> GenericReceiver<u32> {
        let (reply, answer) = channel().expect("a channel");
        let sync = WebGLSyncId::maybe_new(1).expect("not zero");
        self.context
            .send(
                WebGLCommand::ClientWaitSync(sync, 0, limit, reply),
                backtrace(),
            )
            .expect("the gate");
        answer
    }
}

#[test]
fn check_34_a_process_that_asks_for_a_layer_manager_does_not_stop_the_webgl_thread() {
    let (hostile, honest, _waits) = two_processes();
    let (reply, answer) = channel().expect("a channel");
    hostile
        .gate
        .send(WebGLMsg::WebXRCommand(WebXRCommand::CreateLayerManager(
            reply,
        )))
        .expect("the gate");
    honest.draw();
    let answer = answer
        .try_recv_timeout(LONG)
        .ok()
        .expect("a refusal is answered");
    assert!(answer.is_err(), "it was given a layer manager");
    assert_eq!(hostile.record.refused(), 1);
}

#[test]
fn check_34_a_process_that_waits_for_a_fence_without_end_does_not_stop_the_webgl_thread() {
    let (hostile, honest, waits) = two_processes();
    let longest = u64::try_from(MAX_CLIENT_WAIT_TIMEOUT_WEBGL.as_nanos()).expect("it fits");
    // One more than the limit, the limit that there was (many of them are a long wait too), the
    // largest number of an `i32`, two that became a wait without end, and two that were cut down
    // to 0 and to -1.
    let too_long = [
        longest + 1,
        1_000_000_000,
        0x7FFF_FFFF,
        0x8000_0000,
        0xFFFF_FFFF,
        0x1_0000_0000,
        u64::MAX,
    ];
    let answers = too_long.map(|limit| hostile.wait_for_a_fence(limit));
    honest.draw();
    for (limit, answer) in too_long.iter().zip(answers) {
        assert!(
            answer.try_recv_timeout(LONG).is_err(),
            "a wait of {limit} ns was made"
        );
    }
    assert_eq!(hostile.record.refused(), too_long.len());

    // The control: what the page is told that it may ask for reaches the thread as it is.
    let answer = hostile.wait_for_a_fence(longest);
    assert_eq!(
        answer.try_recv_timeout(LONG).ok(),
        Some(TIMEOUT_EXPIRED),
        "a wait of {longest} ns"
    );
    assert_eq!(waits.try_iter().collect::<Vec<_>>(), [longest]);
    assert_eq!(hostile.record.refused(), too_long.len());
}
