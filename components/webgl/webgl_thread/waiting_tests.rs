// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A context waits for the translation of its shader, and the WebGL thread does not (check 34,
//! #1579). These hand messages to the thread's own functions, with GL contexts of Mesa's software
//! renderer, and decide themselves when a translation ends.

use servo_base::generic_channel::{GenericReceiver, channel};
use servo_base::id::{PipelineNamespace, PipelineNamespaceId};
use surfman::Connection;
use surfman::chains::SwapChainAPI;
use webrender_api::IdNamespace;

use super::*;
use crate::waiting::{LIMITS, Limits, Load};

const LONG: Duration = Duration::from_secs(60);
const VERTEX: &str = "attribute vec4 p; void main() { gl_Position = p; }";
const FRAGMENT: &str = "void main() { gl_FragColor = vec4(1.0); }";

/// A new tab, drawn by this painter: each window has one for all its tabs.
fn tab(painter: u32) -> WebViewId {
    WebViewId::new(PainterId::from(IdNamespace(painter)))
}

struct Fixture {
    /// Each message lets one translation end. It is dropped before the thread, which waits for
    /// the translation that is going on.
    gate: crossbeam_channel::Sender<()>,
    thread: WebGLThread,
    chan: WebGLChan,
}

impl Fixture {
    fn new(limits: Limits) -> Fixture {
        // For the numbers of the tabs. Each test has one fixture and a thread of its own.
        PipelineNamespace::install(PipelineNamespaceId(9));
        let painter_surfman_details_map = PainterSurfmanDetailsMap::default();
        for painter in [1, 2] {
            let connection = Connection::new().expect("a connection");
            let adapter = connection
                .create_software_adapter()
                .expect("a software adapter");
            painter_surfman_details_map.insert(
                PainterId::from(IdNamespace(painter)),
                paint_api::PainterSurfmanDetails {
                    connection,
                    adapter,
                },
            );
        }
        let (sender, receiver) = channel().expect("a channel");
        let mut thread = WebGLThread::new(WebGLThreadInit {
            paint_api: CrossProcessPaintApi::dummy(),
            external_image_id_manager: Default::default(),
            sender: sender.clone(),
            receiver,
            webrender_swap_chains: SwapChains::new(),
            painter_surfman_details_map,
            busy_webgl_context_map: Default::default(),
            no_more_contexts: Default::default(),
            tell_of_lost: Box::new(|_| {}),
            #[cfg(feature = "webxr")]
            webxr_init: WebXRBridgeInit::new(sender.clone()),
        });
        let (gate, opened) = crossbeam_channel::unbounded();
        thread.waiting = Waiting::with(limits, STACK_SIZE, move |source| {
            let _ = opened.recv();
            source.translate()
        });
        Fixture {
            gate,
            thread,
            chan: WebGLChan(sender),
        }
    }

    fn take(&mut self, message: WebGLMsg) {
        assert!(!self.thread.take_msg(message, &self.chan));
    }

    fn command(&mut self, context: WebGLContextId, command: WebGLCommand) {
        self.take(WebGLMsg::WebGLCommand(
            context,
            command,
            WebGLCommandBacktrace {},
        ));
    }

    fn context(&mut self, tab: WebViewId) -> WebGLContextId {
        let (sender, receiver) = channel().expect("a channel");
        self.take(WebGLMsg::CreateContext(
            tab,
            WebGLVersion::WebGL1,
            Size2D::new(16, 16),
            GLContextAttributes {
                alpha: true,
                depth: true,
                stencil: false,
                antialias: false,
                premultiplied_alpha: true,
                preserve_drawing_buffer: false,
            },
            sender,
        ));
        let created = receiver.recv().expect("an answer").expect("a context");
        created.sender.context_id()
    }

    fn shader(&mut self, context: WebGLContextId, kind: u32) -> WebGLShaderId {
        let (sender, receiver) = channel().expect("a channel");
        self.command(context, WebGLCommand::CreateShader(kind, sender));
        receiver.recv().expect("an answer").expect("a shader")
    }

    fn compile(&mut self, context: WebGLContextId, shader: WebGLShaderId, source: &str) {
        self.command(
            context,
            WebGLCommand::CompileShader(shader, source.to_owned(), ShaderExtensions::default()),
        );
    }

    /// A new shader of this context is on its way to ANGLE, so the context waits.
    fn wait(&mut self, context: WebGLContextId) {
        let shader = self.shader(context, gl::VERTEX_SHADER);
        self.compile(context, shader, VERTEX);
        assert!(self.thread.waiting.is_waiting(context));
    }

    /// Ask the context something. The answer comes when the thread gets to it.
    fn ask(&mut self, context: WebGLContextId) -> GenericReceiver<GLContextAttributes> {
        let (sender, receiver) = channel().expect("a channel");
        self.command(context, WebGLCommand::GetContextAttributes(sender));
        receiver
    }

    /// Let one translation end, and do what the thread does then.
    fn translated(&mut self) {
        self.gate.send(()).expect("the thread that translates");
        let translated = self
            .thread
            .waiting
            .translated()
            .recv_timeout(LONG)
            .expect("a translation");
        self.thread.handle_translated(translated, &self.chan);
    }

    /// Whether the context has a new picture for WebRender.
    fn has_a_picture(&self, context: WebGLContextId) -> bool {
        let chain = self.thread.webrender_swap_chains.get(context);
        let chain = chain.expect("a swap chain");
        let Some(surface) = chain.take_surface() else {
            return false;
        };
        chain.recycle_surface(surface);
        true
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // This destroys the contexts, which surfman asks for.
        self.thread.take_msg(WebGLMsg::Exit, &self.chan);
    }
}

fn is_answered(receiver: &GenericReceiver<GLContextAttributes>) -> bool {
    receiver.try_recv().is_ok()
}

/// The limits of the thread, but with so many messages.
fn messages(one_context: usize, all: usize) -> Limits {
    let mut limits = LIMITS;
    limits.one_context.messages = one_context;
    limits.all.messages = all;
    limits
}

/// Compile and link a program, all without an answer in between. The answer is whether it linked.
fn program(
    fixture: &mut Fixture,
    context: WebGLContextId,
) -> GenericReceiver<servo_canvas_traits::webgl::ProgramLinkInfo> {
    let vertex = fixture.shader(context, gl::VERTEX_SHADER);
    let fragment = fixture.shader(context, gl::FRAGMENT_SHADER);
    let (sender, receiver) = channel().expect("a channel");
    fixture.command(context, WebGLCommand::CreateProgram(sender));
    let program = receiver.recv().expect("an answer").expect("a program");
    fixture.command(context, WebGLCommand::AttachShader(program, vertex));
    fixture.command(context, WebGLCommand::AttachShader(program, fragment));
    fixture.compile(context, vertex, VERTEX);
    fixture.compile(context, fragment, FRAGMENT);
    let (sender, receiver) = channel().expect("a channel");
    fixture.command(context, WebGLCommand::LinkProgram(program, sender));
    receiver
}

/// Another context is served while one waits, and what comes for the one that waits is done
/// afterwards, in its order: a program that was linked too early would not link.
#[test]
fn check_34_a_context_that_waits_for_a_shader_does_not_stop_another() {
    let mut fixture = Fixture::new(LIMITS);
    let (slow, other) = (fixture.context(tab(1)), fixture.context(tab(1)));
    let linked = program(&mut fixture, slow);
    let last = fixture.ask(slow);

    let asked = fixture.ask(other);
    assert!(is_answered(&asked), "the other context waits too");
    assert!(!is_answered(&last));

    fixture.translated();
    assert!(fixture.thread.waiting.is_waiting(slow), "the second shader");
    assert!(!is_answered(&last));
    fixture.translated();
    assert!(!fixture.thread.waiting.is_waiting(slow));
    assert!(linked.try_recv().is_ok_and(|info| info.linked));
    assert!(is_answered(&last));
}

/// Above the limit for one context its shader is not compiled, and all that waited is done.
#[test]
fn check_34_a_context_with_too_much_waiting_gives_its_shader_up() {
    // The second shader, the link, and one more.
    let mut fixture = Fixture::new(messages(3, usize::MAX));
    let context = fixture.context(tab(1));
    let linked = program(&mut fixture, context);
    let first = fixture.ask(context);
    assert!(!is_answered(&first), "the limit itself may wait");

    // The first shader is given up. The second one waits again, with three messages.
    let second = fixture.ask(context);
    assert!(fixture.thread.waiting.is_waiting(context));
    assert!(!is_answered(&first));
    // Now the second one is given up too.
    let third = fixture.ask(context);
    assert!(!fixture.thread.waiting.is_waiting(context));
    assert!(linked.try_recv().is_ok_and(|info| !info.linked));
    for asked in [first, second, third] {
        assert!(is_answered(&asked), "nothing is dropped");
    }

    // The translation that nobody waits for any more changes nothing, and the next one is made.
    let linked = program(&mut fixture, context);
    fixture.translated();
    assert!(linked.try_recv().is_err());
    fixture.translated();
    fixture.translated();
    assert!(linked.try_recv().is_ok_and(|info| info.linked));
}

/// Above the limit for all contexts together, the one with the most gives its shader up.
#[test]
fn check_34_with_too_much_waiting_in_all_the_largest_gives_up() {
    let mut fixture = Fixture::new(messages(usize::MAX, 4));
    let (large, small) = (fixture.context(tab(1)), fixture.context(tab(2)));
    fixture.wait(large);
    fixture.wait(small);
    let of_large = [(); 3].map(|_| fixture.ask(large));
    let first = fixture.ask(small);
    assert!(
        !of_large.iter().any(is_answered),
        "the limit itself may wait"
    );

    let second = fixture.ask(small);
    assert!(of_large.iter().all(is_answered));
    assert!(!is_answered(&first) && !is_answered(&second));
    assert!(fixture.thread.waiting.is_waiting(small));
}

/// It is the tab with the most that gives a shader up, not the tab with the largest context: many
/// small contexts of one page do not break the program of another. Of equal contexts it is the
/// newest.
#[test]
fn check_34_with_too_much_waiting_in_all_the_largest_tab_gives_up() {
    let mut fixture = Fixture::new(messages(usize::MAX, 4));
    let one = fixture.context(tab(1));
    let page = tab(1);
    let many = [(); 3].map(|_| fixture.context(page));
    // Two messages wait here: the second shader and the link.
    let linked = program(&mut fixture, one);
    for context in many {
        fixture.wait(context);
    }
    let first = fixture.ask(many[0]);
    let second = fixture.ask(many[1]);
    assert!(
        many.iter()
            .all(|context| fixture.thread.waiting.is_waiting(*context)),
        "the limit itself may wait"
    );

    let third = fixture.ask(many[2]);
    assert!(is_answered(&third), "the newest of three equal ones");
    assert!(!fixture.thread.waiting.is_waiting(many[2]));
    assert!(!is_answered(&first) && !is_answered(&second));

    // One of the page comes between the two shaders of the other tab.
    for _ in 0..3 {
        assert!(linked.try_recv().is_err());
        fixture.translated();
    }
    assert!(linked.try_recv().is_ok_and(|info| info.linked));
    assert!(is_answered(&first) && !is_answered(&second));
}

/// Nobody waits for a context that is gone, and its translation keeps nobody else.
#[test]
fn check_34_a_context_can_go_while_it_waits() {
    let mut fixture = Fixture::new(LIMITS);
    let (gone, stays) = (fixture.context(tab(1)), fixture.context(tab(1)));
    fixture.wait(gone);
    fixture.wait(stays);
    let asked = fixture.ask(stays);
    fixture.take(WebGLMsg::RemoveContext(gone));
    assert!(!fixture.thread.waiting.is_waiting(gone));
    assert!(!fixture.thread.contexts.contains_key(&gone));

    fixture.translated();
    assert!(!is_answered(&asked));
    fixture.translated();
    assert!(is_answered(&asked));
}

/// The tabs take turns, also those of one window, which share a painter: one with many contexts
/// does not keep another waiting for all of them.
#[test]
fn check_34_tabs_take_turns_with_their_shaders() {
    let mut fixture = Fixture::new(LIMITS);
    let page = tab(1);
    let many = [(); 3].map(|_| fixture.context(page));
    let one = fixture.context(tab(1));
    for context in many {
        fixture.wait(context);
    }
    fixture.wait(one);
    let asked = many.map(|context| fixture.ask(context));
    let other = fixture.ask(one);

    fixture.translated();
    assert!(is_answered(&asked[0]) && !is_answered(&other));
    fixture.translated();
    assert!(is_answered(&other), "it comes after one, not after three");
    assert!(!is_answered(&asked[1]) && !is_answered(&asked[2]));
    fixture.translated();
    fixture.translated();
    assert!(is_answered(&asked[1]) && is_answered(&asked[2]));
}

/// A swap of buffers comes after the draws before it, but only for the context that waits.
#[test]
fn check_34_a_swap_of_buffers_waits_with_its_context() {
    let mut fixture = Fixture::new(LIMITS);
    let (slow, other) = (fixture.context(tab(1)), fixture.context(tab(1)));
    fixture.wait(slow);
    fixture.take(WebGLMsg::SwapBuffers(vec![slow, other], None, 0));
    assert!(fixture.has_a_picture(other));
    assert!(!fixture.has_a_picture(slow));
    fixture.translated();
    assert!(fixture.has_a_picture(slow));
}

/// A context whose swap failed does not come to wait for a shader, also while WebRender holds
/// its picture and it is not freed yet: what would be queued behind the shader would be
/// dropped with it.
#[test]
fn a_context_whose_swap_failed_does_not_wait_for_a_shader() {
    let mut fixture = Fixture::new(LIMITS);
    let context = fixture.context(tab(1));
    let shader = fixture.shader(context, gl::VERTEX_SHADER);
    fixture
        .thread
        .busy_webgl_context_map
        .write()
        .insert(context, 1);
    fixture.thread.failing_swap = Some(SwapStep::Swap);
    fixture.take(WebGLMsg::SwapBuffers(vec![context], None, 0));
    assert!(
        fixture.thread.held_contexts.contains_key(&context),
        "it is held"
    );

    fixture.compile(context, shader, VERTEX);
    assert!(!fixture.thread.waiting.is_waiting(context));

    fixture
        .thread
        .busy_webgl_context_map
        .write()
        .insert(context, 0);
    fixture.take(WebGLMsg::FinishedRenderingToContext(context));
    assert!(!fixture.thread.held_contexts.contains_key(&context));
}

/// A translation that panics is a shader that is not valid, and the next one is made.
#[test]
fn check_34_a_translation_that_panics_keeps_no_context_waiting() {
    let mut fixture = Fixture::new(LIMITS);
    let context = fixture.context(tab(1));
    fixture.thread.waiting = Waiting::with(LIMITS, STACK_SIZE, |_| panic!("a test"));
    for _ in 0..2 {
        fixture.wait(context);
        let asked = fixture.ask(context);
        let translated = fixture.thread.waiting.translated().recv_timeout(LONG);
        let translated = translated.expect("an answer");
        assert!(translated.source.is_none());
        fixture.thread.handle_translated(translated, &fixture.chan);
        assert!(is_answered(&asked));
    }
}

/// What a message is counted as.
#[test]
fn check_34_what_waits_is_counted() {
    let load = |command| {
        let context = WebGLContextId(1);
        let message = WebGLMsg::WebGLCommand(context, command, WebGLCommandBacktrace {});
        let Load {
            messages,
            descriptors,
            bytes,
        } = Load::of(&message);
        assert_eq!(messages, 1);
        (descriptors, bytes)
    };
    let (sender, _receiver) = channel().expect("a channel");
    assert_eq!(load(WebGLCommand::Finish(sender)), (1, 0));
    assert_eq!(load(WebGLCommand::Flush), (0, 0));
    let data = GenericSharedMemory::from_byte(0, 1000);
    assert_eq!(
        load(WebGLCommand::BufferData(
            gl::ARRAY_BUFFER,
            data.into(),
            gl::STATIC_DRAW
        )),
        (1, 1000)
    );
    assert_eq!(load(WebGLCommand::Uniform4fv(0, vec![0.0; 8])), (0, 32));
}
