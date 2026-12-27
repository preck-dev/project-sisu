// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! F39 (b) (issue #779): a content process that sends the WebGL commands that carry data
//! (`BufferData`, `BufferSubData`) and keeps the data back delays only itself.
//!
//! The data used to come on a channel that the command carried, and the WebGL thread, which every
//! page shares, waited up to 5 seconds for it, for each command. Now it comes with the command. The
//! hostile process here writes the old form, with a channel whose sending end it keeps, and a
//! second process draws all the while.
//!
//! The stand-in for the WebGL thread takes the data in either form ([`Data`]), and waits for the
//! old one as the thread did. So this file also builds with the old form put back into
//! `WebGLCommand`, and its test then fails.
//!
//! The channels are real ones between processes, which is switched on for the whole program, so
//! this test has a program of its own.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use euclid::default::Size2D;
use ipc_channel::ipc;
use preck_broker::{ProcessRecord, admit_webgl};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{
    GenericReceiver, GenericSender, GenericSharedMemory, channel, use_ipc,
};
use servo_base::id::{PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId};
use servo_canvas_traits::webgl::{
    GlType, TruncatedDebug, WebGLChan, WebGLCommand, WebGLContextId, WebGLCreateContextResult,
    WebGLMsg, WebGLMsgSender, WebGLPipeline, WebGLSLVersion, WebGLVersion,
};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::IdNamespace;

mod support;

use support::{attributes, backtrace, limits};

/// How many commands without data the hostile process sends.
const COMMANDS: usize = 20;

/// The longest that one answer to the second process may take. The old wait was 5 seconds for
/// each command.
const SHORT: Duration = Duration::from_secs(1);

const ARRAY_BUFFER: u32 = 0x8892;
const STATIC_DRAW: u32 = 0x88E4;

/// The data of a command, in the form that `WebGLCommand` has and in the one that it had.
trait Data {
    fn holding(bytes: &[u8]) -> Self;
    /// What the WebGL thread does to have the data.
    fn read(&self) -> Option<Vec<u8>>;
}

impl Data for TruncatedDebug<GenericSharedMemory> {
    fn holding(bytes: &[u8]) -> Self {
        GenericSharedMemory::from_bytes(bytes).into()
    }

    fn read(&self) -> Option<Vec<u8>> {
        Some(self.to_vec())
    }
}

impl Data for GenericReceiver<GenericSharedMemory> {
    fn holding(bytes: &[u8]) -> Self {
        let (sender, receiver) = channel().expect("a channel");
        sender
            .send(GenericSharedMemory::from_bytes(bytes))
            .expect("the data");
        receiver
    }

    fn read(&self) -> Option<Vec<u8>> {
        let data = self.try_recv_timeout(Duration::from_secs(5)).ok()?;
        Some(data.to_vec())
    }
}

/// How a `WebGLMsg::WebGLCommand` begins. A message is its fields one after the other, and an enum
/// is the number of its variant and then the fields of that.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
struct Head {
    message: u32,
    context: u64,
    command: u32,
}

/// A `BufferData` as a process that has been taken over may write it: in the old form.
#[derive(Deserialize, Serialize)]
struct OldBufferData {
    head: Head,
    target: u32,
    data: GenericReceiver<GenericSharedMemory>,
    usage: u32,
}

/// The same for a `BufferSubData`.
#[derive(Deserialize, Serialize)]
struct OldBufferSubData {
    head: Head,
    target: u32,
    offset: isize,
    data: GenericReceiver<GenericSharedMemory>,
}

/// The beginning of `message` as it travels.
fn head_of(message: WebGLMsg) -> Head {
    let (sender, receiver) = ipc::channel::<WebGLMsg>().expect("a channel");
    sender.send(message).expect("sent");
    receiver
        .to_opaque()
        .to::<Head>()
        .recv()
        .expect("the beginning of a message")
}

/// `gate`, for messages of another type: a sending end has no type while it travels.
fn retyped<T>(gate: &GenericSender<WebGLMsg>) -> GenericSender<T>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
{
    let (sender, receiver) = ipc::channel::<GenericSender<WebGLMsg>>().expect("a channel");
    sender.send(gate.clone()).expect("sent");
    receiver
        .to_opaque()
        .to::<GenericSender<T>>()
        .recv()
        .expect("the same sending end")
}

/// What the stand-in read as the data of a buffer command: the number of the context, and the data
/// if it came.
type Buffer = (u64, Option<Vec<u8>>);

/// The WebGL thread, as a stand-in: it makes contexts, reads the data of the buffer commands, and
/// answers `Finish`.
fn webgl_thread(buffers: crossbeam_channel::Sender<Buffer>) -> WebGLPipeline {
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
                WebGLMsg::WebGLCommand(id, WebGLCommand::BufferData(_, data, _), _) => {
                    let _ = buffers.send((id.0, data.read()));
                },
                WebGLMsg::WebGLCommand(id, WebGLCommand::BufferSubData(_, _, data), _) => {
                    let _ = buffers.send((id.0, data.read()));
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
        WebGLVersion::WebGL1,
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

fn buffer_data(bytes: &[u8]) -> WebGLCommand {
    WebGLCommand::BufferData(ARRAY_BUFFER, Data::holding(bytes), STATIC_DRAW)
}

fn buffer_sub_data(bytes: &[u8]) -> WebGLCommand {
    WebGLCommand::BufferSubData(ARRAY_BUFFER, 0, Data::holding(bytes))
}

#[test]
fn check_36_a_process_that_keeps_the_data_of_its_commands_back_delays_only_itself() {
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    assert!(use_ipc(), "the channels are between processes");
    PipelineNamespace::install(PipelineNamespaceId(9));

    let (to_buffers, buffers) = crossbeam_channel::unbounded();
    let thread = webgl_thread(to_buffers);
    let hostile = process(&thread, 1);
    let honest = process(&thread, 2);

    let id = hostile.context.context_id();
    let data_head = head_of(WebGLMsg::WebGLCommand(id, buffer_data(&[1]), backtrace()));
    let sub_data_head = head_of(WebGLMsg::WebGLCommand(
        id,
        buffer_sub_data(&[1]),
        backtrace(),
    ));
    assert_eq!((data_head.context, sub_data_head.context), (id.0, id.0));
    assert_ne!(data_head.command, sub_data_head.command);

    // Half of the commands of each kind. The process holds on to the ends that the data would
    // come from.
    let to_gate = retyped::<OldBufferData>(&hostile.gate);
    let to_gate_sub = retyped::<OldBufferSubData>(&hostile.gate);
    let mut kept = Vec::new();
    for _ in 0..COMMANDS / 2 {
        let (sender, data) = channel().expect("a channel");
        kept.push(sender);
        to_gate
            .send(OldBufferData {
                head: data_head,
                target: ARRAY_BUFFER,
                data,
                usage: STATIC_DRAW,
            })
            .expect("the gate");
        let (sender, data) = channel().expect("a channel");
        kept.push(sender);
        to_gate_sub
            .send(OldBufferSubData {
                head: sub_data_head,
                target: ARRAY_BUFFER,
                offset: 0,
                data,
            })
            .expect("the gate");
    }

    // The second process draws all the while.
    let mut slowest = Duration::ZERO;
    for _ in 0..50 {
        let (reply, answer) = channel().expect("a channel");
        let asked = Instant::now();
        honest
            .context
            .send(WebGLCommand::Finish(reply), backtrace())
            .expect("the gate");
        assert!(
            answer.try_recv_timeout(SHORT).is_ok(),
            "the second process waited more than {SHORT:?} for the WebGL thread, while another \
             process kept the data of its commands back"
        );
        slowest = slowest.max(asked.elapsed());
        thread::sleep(Duration::from_millis(5));
    }
    println!("the slowest answer to the second process took {slowest:?}");

    // Commands that have their data still arrive from the hostile process, and are the first that do.
    for command in [buffer_data(&[1, 2, 3]), buffer_sub_data(&[4, 5])] {
        hostile
            .context
            .send(command, backtrace())
            .expect("the gate");
    }
    for expected in [vec![1, 2, 3], vec![4, 5]] {
        assert_eq!(
            buffers.recv_timeout(Duration::from_secs(20)),
            Ok((id.0, Some(expected)))
        );
    }
    assert_eq!(hostile.record.refused(), COMMANDS, "each was refused");
    assert_eq!(honest.record.refused(), 0);
    drop(kept);
}
