// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 34, the WebGL thread (issue #400, F6 of `docs/design/process-broker.md`).
//!
//! The stand-in for the WebGL thread is as unforgiving as the real one: it counts (`bogus`) a
//! message for a context that is not live, where the real thread panics, and a test that sends such
//! a message must find the count at zero. A context is made the way the engine makes one: the
//! process sends `CreateContext` through its gate, the stand-in makes the context and answers into
//! the reply that the gate put in, and the process reads its own reply.

use std::cell::Cell;
use std::collections::HashSet;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use euclid::default::Size2D;
use paint_api::{ImageUpdate, PaintMessage};
use pixels::PixelFormat;
use preck_broker::webgl::check;
use preck_broker::{
    MOST_PENDING_REPLIES, MOST_WEBGL_AREA, MOST_WEBGL_CONTEXTS, MOST_WEBGL_PIXELS, ProcessRecord,
    admit_webgl,
};
use servo_base::generic_channel::{GenericSender, GenericSharedMemory, channel};
use servo_base::id::{PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId};
use servo_canvas_traits::webgl::{
    GlType, TexDataType, TexFormat, WebGLChan, WebGLCommand, WebGLContextId,
    WebGLCreateContextResult, WebGLMsg, WebGLMsgSender, WebGLPipeline, WebGLSLVersion,
    WebGLSamplerId, WebGLVersion, WebXRCommand, WebXRLayerManagerId, YAxisTreatment,
};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::{IdNamespace, ImageKey};
use webxr_api::{ContextId, Error as WebXRError, LayerId, LayerInit};

mod support;

use support::{attributes, backtrace, limits};

type Created = GenericSender<Result<WebGLCreateContextResult, String>>;

fn own() -> ServoUrl {
    ServoUrl::parse("http://www.own.example/page.html").expect("an address")
}

/// What the WebGL thread has seen: the number of the context (0 for what has none) and the name of
/// the message.
type Seen = Vec<(u64, &'static str)>;

/// The WebGL thread, as a stand-in.
struct Gl {
    sender: GenericSender<WebGLMsg>,
    live: Arc<Mutex<HashSet<u64>>>,
    bogus: Arc<AtomicUsize>,
    seen: Arc<Mutex<Seen>>,
}

impl Gl {
    fn new() -> Gl {
        let (sender, port) = channel::<WebGLMsg>().expect("a channel");
        let gl = Gl {
            sender,
            live: Arc::default(),
            bogus: Arc::default(),
            seen: Arc::default(),
        };
        {
            let thread_sender = gl.sender.clone();
            let (live, bogus, seen) = (
                Arc::clone(&gl.live),
                Arc::clone(&gl.bogus),
                Arc::clone(&gl.seen),
            );
            let next = AtomicU64::new(1);
            thread::spawn(move || {
                while let Ok(message) = port.recv() {
                    let note = |id: u64, name: &'static str| {
                        seen.lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push((id, name));
                    };
                    let known = |id: &WebGLContextId| -> bool {
                        let known = live
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .contains(&id.0);
                        if !known {
                            bogus.fetch_add(1, Ordering::SeqCst);
                        }
                        known
                    };
                    match message {
                        WebGLMsg::CreateContext(_, _, size, _, reply) => {
                            let id = next.fetch_add(1, Ordering::SeqCst);
                            live.lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .insert(id);
                            note(id, "CreateContext");
                            let _ = reply.send(Ok(WebGLCreateContextResult {
                                sender: WebGLMsgSender::new(
                                    WebGLContextId(id),
                                    WebGLChan(thread_sender.clone()),
                                ),
                                limits: limits(),
                                glsl_version: WebGLSLVersion { major: 1, minor: 0 },
                                api_type: GlType::Gl,
                                size,
                            }));
                        },
                        WebGLMsg::SetImageKey(id, _) => {
                            if known(&id) {
                                note(id.0, "SetImageKey");
                            }
                        },
                        WebGLMsg::ResizeContext(id, size, reply, size_returner) => {
                            if known(&id) {
                                note(id.0, "ResizeContext");
                            }
                            let _ = reply.send(Ok(()));
                            let _ = size_returner.send(size);
                        },
                        WebGLMsg::RestoreContext(id, reply) => {
                            if known(&id) {
                                note(id.0, "RestoreContext");
                            }
                            let _ = reply.send(Ok(()));
                        },
                        WebGLMsg::RemoveContext(id) => {
                            if known(&id) {
                                live.lock()
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .remove(&id.0);
                                note(id.0, "RemoveContext");
                            }
                        },
                        WebGLMsg::WebGLCommand(id, ..) => {
                            if known(&id) {
                                note(id.0, "WebGLCommand");
                            }
                        },
                        WebGLMsg::SwapBuffers(ids, ..) => {
                            for id in ids {
                                if known(&id) {
                                    note(id.0, "SwapBuffers");
                                }
                            }
                        },
                        WebGLMsg::FinishedRenderingToContext(_) => {
                            note(0, "FinishedRenderingToContext")
                        },
                        WebGLMsg::ClearPainterResources(_, _, reply) => {
                            note(0, "ClearPainterResources");
                            let _ = reply.send(Vec::new());
                        },
                        WebGLMsg::Exit => note(0, "Exit"),
                        WebGLMsg::WebXRCommand(_) => note(0, "WebXRCommand"),
                    }
                }
            });
        }
        gl
    }

    fn pipeline(&self) -> WebGLPipeline {
        WebGLPipeline(WebGLChan(self.sender.clone()))
    }

    fn count(&self, id: u64, name: &str) -> usize {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|seen| seen.0 == id && seen.1 == name)
            .count()
    }

    fn total(&self, name: &str) -> usize {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|seen| seen.1 == name)
            .count()
    }

    fn live(&self, id: u64) -> bool {
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&id)
    }

    fn bogus(&self) -> usize {
        self.bogus.load(Ordering::SeqCst)
    }
}

/// One content process that holds one page, with the gate that the first process gives it.
struct Process {
    record: Arc<ProcessRecord>,
    gate: GenericSender<WebGLMsg>,
    webview: WebViewId,
}

thread_local! {
    static NAMESPACE_INSTALLED: Cell<bool> = const { Cell::new(false) };
}

fn process(gl: &Gl, namespace: u32) -> Process {
    process_in(gl, namespace, namespace)
}

/// A process that holds a page of the window `window` (the namespace of its painter), whose pages
/// are numbered in `namespace`: two processes of one window are two of these with one `window`.
fn process_in(gl: &Gl, window: u32, namespace: u32) -> Process {
    // The namespace of ids is one for each thread, and each test runs on a thread of its own.
    if !NAMESPACE_INSTALLED.replace(true) {
        PipelineNamespace::install(PipelineNamespaceId(9));
    }
    let record = ProcessRecord::quiet(format!("test {namespace}"));
    let webview = WebViewId::new(PainterId::from(IdNamespace(window)));
    record.hold_url(&own());
    record.hold_pipeline(
        PipelineId {
            namespace_id: PipelineNamespaceId(namespace),
            index: servo_base::id::Index::new(1).expect("an index"),
        },
        webview,
        &own(),
    );
    let gate = admit_webgl(&record, &gl.pipeline()).0.0;
    Process {
        record,
        gate,
        webview,
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "waited for {what} for 20 seconds"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

impl Process {
    /// The process asks for a context of `width` by `height` for `webview`.
    fn ask(
        &self,
        webview: WebViewId,
        width: u32,
        height: u32,
    ) -> Result<WebGLCreateContextResult, String> {
        let (reply, answers) = channel().expect("a channel");
        self.gate
            .send(WebGLMsg::CreateContext(
                webview,
                WebGLVersion::WebGL1,
                Size2D::new(width, height),
                attributes(),
                reply,
            ))
            .expect("the gate is there");
        answers.recv().expect("an answer")
    }

    fn context(&self) -> WebGLCreateContextResult {
        self.ask(self.webview, 300, 150).expect("a context")
    }

    /// Send `messages`, then a marker that the process may send for `marker`, and wait until the
    /// thread has seen it: what the gate passed on has reached the thread by then.
    fn send_all(&self, gl: &Gl, marker: WebGLContextId, messages: Vec<WebGLMsg>) {
        let before = gl.count(marker.0, "WebGLCommand");
        for message in messages {
            self.gate.send(message).expect("the gate is there");
        }
        self.gate
            .send(WebGLMsg::WebGLCommand(
                marker,
                WebGLCommand::ActiveTexture(0),
                backtrace(),
            ))
            .expect("the gate is there");
        wait_until("the marker", || gl.count(marker.0, "WebGLCommand") > before);
    }
}

fn resize(id: WebGLContextId, width: u32, height: u32) -> WebGLMsg {
    let (reply, _) = channel().expect("a channel");
    let (size_returner, _) = channel().expect("a channel");
    WebGLMsg::ResizeContext(id, Size2D::new(width, height), reply, size_returner)
}

fn restore(id: WebGLContextId) -> WebGLMsg {
    let (reply, _) = channel().expect("a channel");
    WebGLMsg::RestoreContext(id, reply)
}

/// One message of each kind that names a context, for `id`.
fn messages_for(id: WebGLContextId, key: ImageKey) -> Vec<WebGLMsg> {
    vec![
        WebGLMsg::SetImageKey(id, key),
        resize(id, 10, 10),
        restore(id),
        WebGLMsg::WebGLCommand(id, WebGLCommand::SetViewport(0, 0, 1, 1), backtrace()),
        WebGLMsg::SwapBuffers(vec![id], None, 0),
    ]
}

fn name_of(message: &WebGLMsg) -> &'static str {
    match message {
        WebGLMsg::SetImageKey(..) => "SetImageKey",
        WebGLMsg::ResizeContext(..) => "ResizeContext",
        WebGLMsg::RestoreContext(..) => "RestoreContext",
        WebGLMsg::WebGLCommand(..) => "WebGLCommand",
        WebGLMsg::SwapBuffers(..) => "SwapBuffers",
        _ => unreachable!("not a message of this table"),
    }
}

#[test]
fn check_34_every_message_is_for_a_context_that_the_first_process_made_for_the_process() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let theirs = process(&gl, 4);
    let own_context = mine.context().sender.context_id();
    let marker = mine.context().sender.context_id();
    let their_context = theirs.context().sender.context_id();
    assert_ne!(own_context, their_context);
    let key = ImageKey::new(IdNamespace(3), 1);
    // The key is one that the first process gave the process (the answer to its request for one).
    mine.record.hold_image_keys([key]);

    for index in 0..messages_for(own_context, key).len() {
        let name = name_of(&messages_for(own_context, key)[index]);
        // Another process's context, and a number that was never made.
        for named in [their_context, WebGLContextId(9_999)] {
            let before = gl.count(named.0, name);
            mine.send_all(
                &gl,
                marker,
                vec![messages_for(named, key).swap_remove(index)],
            );
            assert_eq!(
                gl.count(named.0, name),
                before,
                "{name} for {named:?} reached the thread"
            );
        }
        // The process's own.
        let before = gl.count(own_context.0, name);
        mine.send_all(
            &gl,
            marker,
            vec![messages_for(own_context, key).swap_remove(index)],
        );
        assert_eq!(
            gl.count(own_context.0, name),
            before + 1,
            "{name} for its own context did not arrive"
        );
    }
    assert_eq!(gl.bogus(), 0, "the WebGL thread would have panicked");
    // A swap of several contexts passes the process's own and refuses the others (the page's
    // script may still list a context that it has removed).
    let before = gl.count(own_context.0, "SwapBuffers");
    mine.send_all(
        &gl,
        marker,
        vec![WebGLMsg::SwapBuffers(
            vec![their_context, own_context, WebGLContextId(9_999)],
            None,
            0,
        )],
    );
    assert_eq!(gl.count(own_context.0, "SwapBuffers"), before + 1);
    assert_eq!(gl.count(their_context.0, "SwapBuffers"), 0);
    assert_eq!(gl.bogus(), 0);
    assert_eq!(
        theirs.record.refused(),
        0,
        "the other process was refused something"
    );
    // `check` itself refuses the swap that names a context that is not the process's.
    assert!(
        check(
            &mine.record,
            &WebGLMsg::SwapBuffers(vec![own_context, their_context], None, 0)
        )
        .is_err()
    );
}

#[test]
fn check_34_what_only_the_first_process_sends_is_refused() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let id = mine.context().sender.context_id();
    let (clear_reply, cleared) = channel().expect("a channel");
    mine.send_all(
        &gl,
        id,
        vec![
            WebGLMsg::Exit,
            WebGLMsg::FinishedRenderingToContext(id),
            WebGLMsg::ClearPainterResources(mine.webview.into(), true, clear_reply),
        ],
    );
    assert_eq!(
        gl.total("Exit"),
        0,
        "a content process ended the WebGL thread"
    );
    assert_eq!(gl.total("FinishedRenderingToContext"), 0);
    assert_eq!(gl.total("ClearPainterResources"), 0);
    assert!(
        cleared.recv().is_err(),
        "nothing answers a refused ClearPainterResources"
    );
    assert_eq!(mine.record.refused(), 3);
    assert!(gl.live(id.0));
}

#[test]
fn check_34_a_context_is_for_a_window_that_the_process_holds_a_page_of() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let other_window = WebViewId::new(PainterId::from(IdNamespace(4)));
    // Another tab that the same painter draws.
    let other_tab = WebViewId::new(mine.webview.into());
    for other in [other_window, other_tab] {
        let answer = mine.ask(other, 300, 150);
        assert!(answer.is_err(), "a context was made for {other}");
    }
    assert_eq!(gl.total("CreateContext"), 0);
    assert_eq!(mine.record.contexts_held(), 0);
    assert!(mine.ask(mine.webview, 300, 150).is_ok());
}

#[test]
fn check_34_an_image_key_is_one_that_the_first_process_gave_the_process() {
    let gl = Gl::new();
    // Two processes that hold pages of one window (a frame of another site is another process):
    // they share a painter, and so the namespace of every key of the window.
    let mine = process_in(&gl, 3, 3);
    let theirs = process_in(&gl, 3, 5);
    let id = mine.context().sender.context_id();
    let marker = mine.context().sender.context_id();
    let their_id = theirs.context().sender.context_id();
    let their_marker = theirs.context().sender.context_id();
    let own_key = ImageKey::new(IdNamespace(3), 7);
    let their_key = ImageKey::new(IdNamespace(3), 8);
    let never_given = ImageKey::new(IdNamespace(3), 9);
    let other_window = ImageKey::new(IdNamespace(4), 7);
    mine.record.hold_image_keys([own_key]);
    theirs.record.hold_image_keys([their_key]);

    // On a context that the process holds, a key of the same window that is another process's,
    // one that nobody was given and one of another window are refused.
    for key in [their_key, never_given, other_window] {
        mine.send_all(&gl, marker, vec![WebGLMsg::SetImageKey(id, key)]);
        assert!(check(&mine.record, &WebGLMsg::SetImageKey(id, key)).is_err());
    }
    assert_eq!(
        gl.count(id.0, "SetImageKey"),
        0,
        "a key that is not the process's own was passed on"
    );
    // Its own passes, and the other process's own passes for the other process.
    mine.send_all(&gl, marker, vec![WebGLMsg::SetImageKey(id, own_key)]);
    assert_eq!(gl.count(id.0, "SetImageKey"), 1);
    theirs.send_all(
        &gl,
        their_marker,
        vec![WebGLMsg::SetImageKey(their_id, their_key)],
    );
    assert_eq!(gl.count(their_id.0, "SetImageKey"), 1);
    theirs.send_all(
        &gl,
        their_marker,
        vec![WebGLMsg::SetImageKey(their_id, own_key)],
    );
    assert_eq!(gl.count(their_id.0, "SetImageKey"), 1);
    assert_eq!(gl.bogus(), 0);
}

/// Issue #953: the thread adds, changes and deletes the image of a context's key, so nothing else
/// may use that key.
#[test]
fn check_34_an_image_key_is_for_one_context_and_for_nothing_else() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let id = mine.context().sender.context_id();
    let marker = mine.context().sender.context_id();
    let [first, second] = [1, 2].map(|key| ImageKey::new(IdNamespace(3), key));
    mine.record.hold_image_keys([first, second]);

    mine.send_all(&gl, marker, vec![WebGLMsg::SetImageKey(id, first)]);
    assert_eq!(mine.record.refused(), 0, "{:?}", mine.record.refusals());
    for context in [id, marker] {
        mine.send_all(&gl, marker, vec![WebGLMsg::SetImageKey(context, first)]);
    }
    let delete = PaintMessage::UpdateImages(
        PainterId::from(first.0),
        vec![ImageUpdate::DeleteImage(first)].into(),
    );
    assert!(preck_broker::paint::rule(&mine.record, delete).is_none());
    assert_eq!(mine.record.refused(), 3);
    assert_eq!(gl.count(id.0, "SetImageKey"), 1);
    assert_eq!(gl.count(marker.0, "SetImageKey"), 0);

    // The thread deletes the image when the context gets another key, and when it is removed.
    assert!(mine.record.holds_image_key(first));
    mine.send_all(&gl, marker, vec![WebGLMsg::SetImageKey(id, second)]);
    assert!(!mine.record.holds_image_key(first));
    assert!(mine.record.holds_image_key(second));
    mine.send_all(&gl, marker, vec![WebGLMsg::RemoveContext(id)]);
    assert!(!mine.record.holds_image_key(second));
    assert_eq!(mine.record.refused(), 3, "{:?}", mine.record.refusals());
}

/// Issue #780: the WebGL thread's `SetImageKey`, read after the process was collected.
#[test]
fn check_34_a_late_image_key_is_dropped_and_not_counted() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let id = mine.context().sender.context_id();
    let marker = mine.context().sender.context_id();
    let own_key = ImageKey::new(IdNamespace(3), 7);
    mine.record.hold_image_keys([own_key]);
    mine.record.close();

    mine.send_all(&gl, marker, vec![WebGLMsg::SetImageKey(id, own_key)]);
    assert_eq!(gl.count(id.0, "SetImageKey"), 0, "passed on");
    assert_eq!(mine.record.refused(), 0, "{:?}", mine.record.refusals());

    let never_given = ImageKey::new(IdNamespace(3), 9);
    mine.send_all(&gl, marker, vec![WebGLMsg::SetImageKey(id, never_given)]);
    assert_eq!(mine.record.refused(), 1, "{:?}", mine.record.refusals());
}

#[test]
fn check_34_only_the_pack_state_may_be_set_with_pixel_storei() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let id = mine.context().sender.context_id();
    let marker = mine.context().sender.context_id();
    let store = |name: u32| WebGLCommand::PixelStorei(name, 1);
    // PACK_ALIGNMENT, PACK_ROW_LENGTH, PACK_SKIP_ROWS and PACK_SKIP_PIXELS: the script's own.
    for name in [0x0D05u32, 0x0D02, 0x0D03, 0x0D04] {
        let before = gl.count(id.0, "WebGLCommand");
        mine.send_all(
            &gl,
            marker,
            vec![WebGLMsg::WebGLCommand(id, store(name), backtrace())],
        );
        assert_eq!(
            gl.count(id.0, "WebGLCommand"),
            before + 1,
            "{name:#x} did not arrive"
        );
    }
    // UNPACK_ROW_LENGTH, UNPACK_ALIGNMENT, UNPACK_SKIP_ROWS, UNPACK_SKIP_PIXELS,
    // UNPACK_IMAGE_HEIGHT, UNPACK_SKIP_IMAGES and a name that is none: refused.
    for name in [0x0CF2u32, 0x0CF5, 0x0CF3, 0x0CF4, 0x806E, 0x806D, 0x1234] {
        let before = gl.count(id.0, "WebGLCommand");
        mine.send_all(
            &gl,
            marker,
            vec![WebGLMsg::WebGLCommand(id, store(name), backtrace())],
        );
        assert_eq!(
            gl.count(id.0, "WebGLCommand"),
            before,
            "{name:#x} reached the thread"
        );
        assert!(
            check(
                &mine.record,
                &WebGLMsg::WebGLCommand(id, store(name), backtrace())
            )
            .is_err()
        );
    }
    assert_eq!(gl.bogus(), 0);
}

/// A `TexImage2D` of `width` by `height` texels of `format` and `effective` (the type that GL is
/// called with), with `bytes` bytes of data.
fn tex_image_2d(
    format: TexFormat,
    effective: u32,
    alignment: u32,
    (width, height): (u32, u32),
    pixel_format: Option<PixelFormat>,
    bytes: usize,
) -> WebGLCommand {
    WebGLCommand::TexImage2D {
        target: 0x0DE1,
        level: 0,
        internal_format: format,
        size: Size2D::new(width, height),
        format,
        data_type: TexDataType::UnsignedByte,
        effective_data_type: effective,
        unpacking_alignment: alignment,
        alpha_treatment: None,
        y_axis_treatment: YAxisTreatment::AsIs,
        pixel_format,
        data: GenericSharedMemory::from_vec(vec![0; bytes]).into(),
    }
}

#[test]
fn check_34_an_upload_whose_data_is_shorter_than_it_names_is_refused() {
    const UNSIGNED_BYTE: u32 = 0x1401;
    const FLOAT: u32 = 0x1406;
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let id = mine.context().sender.context_id();
    let marker = mine.context().sender.context_id();
    let message = |command| WebGLMsg::WebGLCommand(id, command, backtrace());
    let rgba = |bytes| tex_image_2d(TexFormat::RGBA, UNSIGNED_BYTE, 4, (64, 64), None, bytes);

    // 64 by 64 RGBA, UNSIGNED_BYTE: 16,384 bytes pass and 16,383 do not (through the gate, and by
    // `check`).
    let before = gl.count(id.0, "WebGLCommand");
    mine.send_all(&gl, marker, vec![message(rgba(16_384))]);
    assert_eq!(gl.count(id.0, "WebGLCommand"), before + 1, "16,384 bytes");
    mine.send_all(&gl, marker, vec![message(rgba(16_383))]);
    assert_eq!(gl.count(id.0, "WebGLCommand"), before + 1, "16,383 bytes");
    assert!(check(&mine.record, &message(rgba(16_384))).is_ok());
    assert!(check(&mine.record, &message(rgba(16_383))).is_err());
    assert!(check(&mine.record, &message(rgba(0))).is_err());
    // More data than it names is the process's own business.
    assert!(check(&mine.record, &message(rgba(16_385))).is_ok());

    // The type that GL is called with is what it reads by: FLOAT is four times as much.
    let float = |bytes| tex_image_2d(TexFormat::RGBA, FLOAT, 4, (64, 64), None, bytes);
    assert!(check(&mine.record, &message(float(16_384))).is_err());
    assert!(check(&mine.record, &message(float(65_536))).is_ok());
    // A type that is none of GL's, and an alignment that GL does not take.
    let unknown = tex_image_2d(TexFormat::RGBA, 0x1234, 4, (64, 64), None, 1 << 20);
    assert!(check(&mine.record, &message(unknown)).is_err());
    for alignment in [0, 3, 16] {
        let odd = tex_image_2d(
            TexFormat::RGBA,
            UNSIGNED_BYTE,
            alignment,
            (64, 64),
            None,
            1 << 20,
        );
        assert!(
            check(&mine.record, &message(odd)).is_err(),
            "alignment {alignment}"
        );
    }
    // The last row has no padding: 3 by 3 RGB with an alignment of 4 is 2 * 12 + 9 bytes; of 8, 2 *
    // 16 + 9.
    let rgb = |alignment, bytes| {
        tex_image_2d(
            TexFormat::RGB,
            UNSIGNED_BYTE,
            alignment,
            (3, 3),
            None,
            bytes,
        )
    };
    assert!(check(&mine.record, &message(rgb(4, 33))).is_ok());
    assert!(check(&mine.record, &message(rgb(4, 32))).is_err());
    assert!(check(&mine.record, &message(rgb(8, 41))).is_ok());
    assert!(check(&mine.record, &message(rgb(8, 40))).is_err());
    assert!(check(&mine.record, &message(rgb(1, 27))).is_ok());
    assert!(check(&mine.record, &message(rgb(1, 26))).is_err());
    // Nothing to read, nothing to hold; and sizes that cannot be real are not small.
    let empty = tex_image_2d(TexFormat::RGBA, UNSIGNED_BYTE, 4, (0, 64), None, 0);
    assert!(check(&mine.record, &message(empty)).is_ok());
    let huge = tex_image_2d(
        TexFormat::RGBA,
        UNSIGNED_BYTE,
        4,
        (u32::MAX, u32::MAX),
        None,
        16_384,
    );
    assert!(check(&mine.record, &message(huge)).is_err());
    // An image (the thread makes its pixels what the upload names): its own four bytes a pixel,
    // and only the formats that the thread can convert.
    let image = |pixel_format, bytes| {
        tex_image_2d(
            TexFormat::RGB,
            UNSIGNED_BYTE,
            1,
            (4, 4),
            Some(pixel_format),
            bytes,
        )
    };
    assert!(check(&mine.record, &message(image(PixelFormat::RGBA8, 64))).is_ok());
    assert!(check(&mine.record, &message(image(PixelFormat::BGRA8, 64))).is_ok());
    assert!(check(&mine.record, &message(image(PixelFormat::RGBA8, 63))).is_err());
    assert!(check(&mine.record, &message(image(PixelFormat::RGB8, 1 << 10))).is_err());
    assert!(check(&mine.record, &message(image(PixelFormat::K8, 1 << 10))).is_err());

    // The same for a sub-image and for a 3D image (one plane short).
    let sub = |bytes| WebGLCommand::TexSubImage2D {
        target: 0x0DE1,
        level: 0,
        xoffset: 0,
        yoffset: 0,
        size: Size2D::new(64, 64),
        format: TexFormat::RGBA,
        data_type: TexDataType::UnsignedByte,
        effective_data_type: UNSIGNED_BYTE,
        unpacking_alignment: 4,
        alpha_treatment: None,
        y_axis_treatment: YAxisTreatment::AsIs,
        pixel_format: None,
        data: GenericSharedMemory::from_vec(vec![0; bytes]).into(),
    };
    assert!(check(&mine.record, &message(sub(16_384))).is_ok());
    assert!(check(&mine.record, &message(sub(16_383))).is_err());
    let volume = |bytes| WebGLCommand::TexImage3D {
        target: 0x806F,
        level: 0,
        internal_format: TexFormat::RGBA,
        size: Size2D::new(8, 8),
        depth: 4,
        format: TexFormat::RGBA,
        data_type: TexDataType::UnsignedByte,
        effective_data_type: UNSIGNED_BYTE,
        unpacking_alignment: 4,
        alpha_treatment: None,
        y_axis_treatment: YAxisTreatment::AsIs,
        pixel_format: None,
        data: GenericSharedMemory::from_vec(vec![0; bytes]).into(),
    };
    assert!(check(&mine.record, &message(volume(1_024))).is_ok());
    assert!(
        check(&mine.record, &message(volume(768))).is_err(),
        "a plane short"
    );
    assert_eq!(gl.bogus(), 0);
}

/// Issue #910: a command that says too little or the wrong thing about memory by itself does not
/// reach the thread. Each is sent as another process would, through the gate; the control beside
/// it arrives.
#[test]
fn check_34_a_command_that_says_too_little_about_memory_is_refused() {
    const COLOR: u32 = 0x1800;
    const DEPTH: u32 = 0x1801;
    const STENCIL: u32 = 0x1802;
    const DEPTH_STENCIL: u32 = 0x84F9;
    const TEXTURE_2D: u32 = 0x0DE1;
    const TEXTURE_3D: u32 = 0x806F;
    const TEXTURE_2D_ARRAY: u32 = 0x8C1A;
    const TEXTURE_CUBE_MAP: u32 = 0x8513;
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let id = mine.context().sender.context_id();
    let marker = mine.context().sender.context_id();
    let sampler = WebGLSamplerId::new(NonZeroU32::MIN);
    let int = |name| {
        let (reply, _) = channel().expect("a channel");
        WebGLCommand::GetSamplerParameterInt(sampler, name, reply)
    };
    let float = |name| {
        let (reply, _) = channel().expect("a channel");
        WebGLCommand::GetSamplerParameterFloat(sampler, name, reply)
    };
    let flat = |target, levels, width, height| {
        WebGLCommand::TexStorage2D(target, levels, TexFormat::RGBA8, width, height)
    };
    let deep = |target, levels, width, height, depth| {
        WebGLCommand::TexStorage3D(target, levels, TexFormat::RGBA8, width, height, depth)
    };

    let passed = vec![
        WebGLCommand::ClearBufferfv(COLOR, 0, vec![0.; 4]),
        WebGLCommand::ClearBufferfv(DEPTH, 0, vec![0.]),
        WebGLCommand::ClearBufferiv(COLOR, 0, vec![0; 4]),
        WebGLCommand::ClearBufferiv(STENCIL, 0, vec![0]),
        WebGLCommand::ClearBufferuiv(COLOR, 0, vec![0; 4]),
        // MIN_FILTER, MAG_FILTER, WRAP_S, WRAP_T, WRAP_R, COMPARE_MODE, COMPARE_FUNC; MIN_LOD,
        // MAX_LOD: what the script asks for.
        int(0x2801),
        int(0x2800),
        int(0x2802),
        int(0x2803),
        int(0x8072),
        int(0x884C),
        int(0x884D),
        float(0x813A),
        float(0x813B),
        // The eight targets of WebGL.
        WebGLCommand::BindBuffer(0x8892, None),
        WebGLCommand::BindBuffer(0x8893, None),
        WebGLCommand::BindBuffer(0x8F36, None),
        WebGLCommand::BindBuffer(0x8F37, None),
        WebGLCommand::BindBuffer(0x88EB, None),
        WebGLCommand::BindBuffer(0x88EC, None),
        WebGLCommand::BindBuffer(0x8C8E, None),
        WebGLCommand::BindBuffer(0x8A11, None),
        // As many levels as a texture has: 4 by 1 has three. The layers of an array do not count,
        // the depth of a 3D texture does.
        flat(TEXTURE_2D, 1, 1, 1),
        flat(TEXTURE_2D, 3, 4, 1),
        flat(TEXTURE_2D, 15, 16_384, 16_384),
        flat(TEXTURE_CUBE_MAP, 3, 4, 4),
        deep(TEXTURE_3D, 4, 1, 1, 8),
        deep(TEXTURE_2D_ARRAY, 1, 1, 1, 8),
    ];
    let refused = vec![
        WebGLCommand::ClearBufferfv(COLOR, 0, vec![0.; 3]),
        WebGLCommand::ClearBufferfv(DEPTH, 0, Vec::new()),
        WebGLCommand::ClearBufferfv(DEPTH_STENCIL, 0, vec![0.; 4]),
        WebGLCommand::ClearBufferiv(COLOR, 0, vec![0; 3]),
        WebGLCommand::ClearBufferiv(STENCIL, 0, Vec::new()),
        WebGLCommand::ClearBufferuiv(COLOR, 0, vec![0; 3]),
        // BORDER_COLOR, and a name that is none.
        int(0x1004),
        float(0x1004),
        int(0x1234),
        // QUERY_BUFFER, TEXTURE_BUFFER, and a target that is none.
        WebGLCommand::BindBuffer(0x9192, None),
        WebGLCommand::BindBuffer(0x8C2A, None),
        WebGLCommand::BindBuffer(0x1234, None),
        flat(TEXTURE_2D, 0, 4, 4),
        flat(TEXTURE_2D, 4, 4, 4),
        flat(TEXTURE_2D, u32::MAX, 4, 4),
        flat(TEXTURE_2D, 1, 0, 4),
        flat(TEXTURE_2D, 1, 4, 0),
        flat(TEXTURE_2D, 1, 1 << 31, 1),
        flat(TEXTURE_CUBE_MAP, 1, 4, 8),
        flat(TEXTURE_3D, 1, 4, 4),
        deep(TEXTURE_2D, 1, 4, 4, 1),
        deep(TEXTURE_3D, 1, 4, 4, 0),
        deep(TEXTURE_3D, 1, 4, 4, u32::MAX),
        deep(TEXTURE_2D_ARRAY, 2, 1, 1, 8),
    ];
    for (commands, arrives) in [(passed, 1), (refused, 0)] {
        for command in commands {
            let name = format!("{command:?}");
            let message = WebGLMsg::WebGLCommand(id, command, backtrace());
            let (before, counted) = (gl.count(id.0, "WebGLCommand"), mine.record.refused());
            assert_eq!(
                check(&mine.record, &message).is_ok(),
                arrives == 1,
                "{name}"
            );
            mine.send_all(&gl, marker, vec![message]);
            assert_eq!(gl.count(id.0, "WebGLCommand"), before + arrives, "{name}");
            assert_eq!(mine.record.refused(), counted + 1 - arrives, "{name}");
        }
    }
    assert_eq!(gl.bogus(), 0);
}

#[test]
fn check_34_a_removed_context_is_not_named_again() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let id = mine.context().sender.context_id();
    let marker = mine.context().sender.context_id();
    mine.send_all(&gl, marker, vec![WebGLMsg::RemoveContext(id)]);
    assert!(!gl.live(id.0));
    assert!(!mine.record.holds_context(id.0));
    mine.record
        .hold_image_keys([ImageKey::new(IdNamespace(3), 1)]);
    mine.send_all(
        &gl,
        marker,
        vec![
            WebGLMsg::RemoveContext(id),
            WebGLMsg::SetImageKey(id, ImageKey::new(IdNamespace(3), 1)),
            WebGLMsg::WebGLCommand(id, WebGLCommand::ActiveTexture(0), backtrace()),
            WebGLMsg::SwapBuffers(vec![id, marker], None, 0),
        ],
    );
    assert_eq!(gl.count(id.0, "WebGLCommand"), 0);
    assert_eq!(
        gl.count(marker.0, "SwapBuffers"),
        1,
        "the context that is held is swapped"
    );
    assert_eq!(gl.bogus(), 0);
}

#[test]
fn check_34_the_answer_carries_the_gate_of_the_process_and_not_the_threads_sender() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let first = mine.context();
    let id = first.sender.context_id();
    let marker = mine.context().sender.context_id();
    mine.send_all(&gl, marker, vec![WebGLMsg::RemoveContext(id)]);
    // The sender in the answer sends `RemoveContext` for a context that the process removed:
    // the thread's own sender would reach the thread and panic it, the gate refuses.
    first.sender.send_remove().expect("the sender is there");
    mine.send_all(&gl, marker, Vec::new());
    assert_eq!(gl.bogus(), 0, "the answer carried the thread's own sender");
    assert!(mine.record.refused() >= 1);
}

#[path = "support/never_ends.rs"]
mod never_ends;

#[test]
fn check_50_a_page_that_asks_for_too_many_contexts_does_not_end_its_process() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    never_ends::never_ends(&mine.record, || {
        assert!(mine.ask(mine.webview, 8193, 8192).is_err());
    });
    let area = process(&gl, 5);
    let contexts = MOST_WEBGL_PIXELS / (8192 * 8192);
    for _ in 0..contexts {
        area.ask(area.webview, 8192, 8192)
            .expect("a context within the bound");
    }
    never_ends::never_ends(&area.record, || {
        assert!(area.ask(area.webview, 1, 1).is_err());
    });
    let number = process(&gl, 7);
    for _ in 0..MOST_WEBGL_CONTEXTS {
        number
            .ask(number.webview, 1, 1)
            .expect("a context within the bound");
    }
    never_ends::never_ends(&number.record, || {
        assert!(number.ask(number.webview, 1, 1).is_err());
    });
}

#[test]
fn check_34_the_size_and_the_number_of_contexts_are_bounded() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    // One context may not be larger than 8192 by 8192.
    const { assert!(MOST_WEBGL_AREA == 8192 * 8192) };
    assert!(mine.ask(mine.webview, 8193, 8192).is_err());
    assert!(mine.ask(mine.webview, u32::MAX, u32::MAX).is_err());
    assert_eq!(gl.total("CreateContext"), 0);
    // The pixels of all of them together.
    let each = 8192u32;
    let contexts = (MOST_WEBGL_PIXELS / (u64::from(each) * u64::from(each))) as usize;
    let mut made = Vec::new();
    for _ in 0..contexts {
        made.push(
            mine.ask(mine.webview, each, each)
                .expect("a context within the bound"),
        );
    }
    assert!(
        mine.ask(mine.webview, 1, 1).is_err(),
        "past the pixels that a process may hold"
    );
    assert_eq!(
        gl.total("CreateContext"),
        contexts,
        "the first process asked the thread for too many"
    );
    // A resize past it, and one that gives room back.
    let id = made[0].sender.context_id();
    let marker = made[1].sender.context_id();
    mine.send_all(&gl, marker, vec![resize(id, 8192, 8193)]);
    assert_eq!(gl.count(id.0, "ResizeContext"), 0);
    mine.send_all(&gl, marker, vec![resize(id, 100, 100)]);
    assert_eq!(gl.count(id.0, "ResizeContext"), 1);
    // A restore leaves the record at the size of the resize.
    mine.send_all(&gl, marker, vec![restore(id)]);
    assert_eq!(gl.count(id.0, "RestoreContext"), 1);
    assert!(mine.ask(mine.webview, each, each - 2).is_ok());
    assert!(mine.ask(mine.webview, 100, 100).is_err());
    assert!(
        mine.ask(mine.webview, 1, 1).is_ok(),
        "room that a resize gave back"
    );

    // The number of contexts.
    let other = process(&gl, 5);
    for _ in 0..MOST_WEBGL_CONTEXTS {
        other
            .ask(other.webview, 1, 1)
            .expect("a context within the bound");
    }
    assert_eq!(other.record.contexts_held(), MOST_WEBGL_CONTEXTS);
    assert!(
        other.ask(other.webview, 1, 1).is_err(),
        "more contexts than a process may have"
    );
}

#[test]
fn check_34_a_process_waits_for_a_bounded_number_of_answers_and_a_late_one_is_removed() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    // The WebGL thread of this test is not asked: the replies that the gate put in are kept here.
    let mut replies: Vec<(Created, _)> = Vec::new();
    let (to_nowhere, never_read) = channel::<WebGLMsg>().expect("a channel");
    let nowhere = WebGLPipeline(WebGLChan(to_nowhere));
    let record = ProcessRecord::quiet("unanswered");
    record.hold_url(&own());
    record.hold_pipeline(
        PipelineId {
            namespace_id: PipelineNamespaceId(7),
            index: servo_base::id::Index::new(1).expect("an index"),
        },
        mine.webview,
        &own(),
    );
    let gate = admit_webgl(&record, &nowhere).0.0;
    for _ in 0..MOST_PENDING_REPLIES {
        let (reply, answers) = channel().expect("a channel");
        gate.send(WebGLMsg::CreateContext(
            mine.webview,
            WebGLVersion::WebGL1,
            Size2D::new(1, 1),
            attributes(),
            reply,
        ))
        .expect("the gate");
        let WebGLMsg::CreateContext(.., interposed) = never_read.recv().expect("the message")
        else {
            panic!("the same message");
        };
        replies.push((interposed, answers));
    }
    assert_eq!(record.pending_replies(), MOST_PENDING_REPLIES);
    let (reply, answers) =
        channel::<Result<WebGLCreateContextResult, String>>().expect("a channel");
    gate.send(WebGLMsg::CreateContext(
        mine.webview,
        WebGLVersion::WebGL1,
        Size2D::new(1, 1),
        attributes(),
        reply,
    ))
    .expect("the gate");
    // Refused at the gate, answered with an error, and never passed on.
    assert!(answers.recv().expect("an answer").is_err());
    assert!(
        never_read.try_recv().is_err(),
        "a request past the bound was passed on"
    );
    assert_eq!(record.pending_replies(), MOST_PENDING_REPLIES);

    // The process is collected while the thread makes its contexts: each is removed at once.
    record.close();
    for (index, (interposed, answers)) in replies.into_iter().enumerate() {
        let id = 1_000 + index as u64;
        gl.live.lock().unwrap().insert(id);
        let _ = interposed.send(Ok(WebGLCreateContextResult {
            sender: WebGLMsgSender::new(WebGLContextId(id), gl.pipeline().0),
            limits: limits(),
            glsl_version: WebGLSLVersion { major: 1, minor: 0 },
            api_type: GlType::Gl,
            size: Size2D::new(1, 1),
        }));
        assert!(
            answers.recv().expect("an answer").is_err(),
            "a gone process was given a context"
        );
        wait_until("the context to be removed", || !gl.live(id));
    }
    assert_eq!(record.contexts_held(), 0);
    wait_until("the threads to end", || record.pending_replies() == 0);
    assert_eq!(gl.bogus(), 0);
}

#[test]
fn check_34_what_the_process_held_is_removed_when_the_process_ends() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let theirs = process(&gl, 4);
    let first = mine.context().sender.context_id();
    let second = mine.context().sender.context_id();
    let their_context = theirs.context().sender.context_id();

    mine.record.close();
    let Process { gate, .. } = mine;
    drop(gate);
    wait_until("the contexts of the process to be removed", || {
        !gl.live(first.0) && !gl.live(second.0)
    });
    assert!(
        gl.live(their_context.0),
        "another process's context was removed"
    );
    assert_eq!(gl.bogus(), 0, "something was removed twice");
}

/// The WebXR threads of the first process make and use layer managers with the WebGL thread's own
/// sender, so a content process has none and sends none of these commands (#858). It gets an answer
/// where one is waited for.
#[test]
fn check_34_the_webxr_commands_are_the_first_processs_own() {
    let gl = Gl::new();
    let mine = process(&gl, 3);
    let context = mine.context().sender.context_id();
    let manager = WebXRLayerManagerId::new(NonZeroU32::MIN);
    let layers = || vec![(ContextId(context.0), LayerId::default())];
    let init = LayerInit::WebGLLayer {
        antialias: false,
        depth: false,
        stencil: false,
        alpha: true,
        ignore_depth_values: false,
        framebuffer_scale_factor: 1.0,
    };
    let (make, made) = channel().expect("a channel");
    let (create, created) = channel().expect("a channel");
    let (begin, begun) = channel().expect("a channel");
    let (end, ended) = channel().expect("a channel");
    let commands = [
        WebXRCommand::CreateLayerManager(make),
        WebXRCommand::CreateLayer(manager, ContextId(context.0), init, create),
        WebXRCommand::BeginFrame(manager, layers(), begin),
        WebXRCommand::EndFrame(manager, layers(), end),
        WebXRCommand::DestroyLayer(manager, ContextId(context.0), LayerId::default()),
        WebXRCommand::DestroyLayerManager(manager),
    ];
    let sent = commands.len();
    mine.send_all(
        &gl,
        context,
        commands.into_iter().map(WebGLMsg::WebXRCommand).collect(),
    );
    assert_eq!(gl.total("WebXRCommand"), 0, "one reached the thread");
    assert_eq!(mine.record.refused(), sent);
    let refused = |error| matches!(error, WebXRError::CommunicationError);
    assert!(made.recv().expect("an answer").is_err_and(refused));
    assert!(created.recv().expect("an answer").is_err_and(refused));
    assert!(begun.recv().expect("an answer").is_err_and(refused));
    assert!(ended.recv().expect("an answer").is_err_and(refused));
}
