// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The WebGL thread does not wait for ANGLE (#1579,
//! `docs/design/process-broker/1579-bounds-for-the-translation.md`).
//!
//! A second thread translates the shaders, one at a time. Until a shader is translated, the
//! messages for its context are kept here, in order, and the WebGL thread serves the others.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::thread::{self, JoinHandle};

use crossbeam_channel::{Receiver, Sender, unbounded};
use log::{error, warn};
use rustc_hash::FxHashMap;
use servo_base::id::{PainterId, WebViewId};
use servo_canvas_traits::webgl::{WebGLCommand, WebGLContextId, WebGLMsg, WebGLShaderId};

use crate::shaders::ShaderSource;

/// What waiting messages cost this process.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Load {
    pub messages: usize,
    /// Messages with a sender or with shared memory: each is a descriptor of this process.
    pub descriptors: usize,
    /// The data that they carry.
    pub bytes: usize,
}

impl Load {
    fn add(&mut self, other: Load) {
        self.messages += other.messages;
        self.descriptors += other.descriptors;
        self.bytes = self.bytes.saturating_add(other.bytes);
    }

    fn remove(&mut self, other: Load) {
        self.messages = self.messages.saturating_sub(other.messages);
        self.descriptors = self.descriptors.saturating_sub(other.descriptors);
        self.bytes = self.bytes.saturating_sub(other.bytes);
    }

    pub(crate) fn of(message: &WebGLMsg) -> Load {
        let (descriptors, bytes) = match message {
            WebGLMsg::WebGLCommand(_, command, _) => descriptors_and_bytes(command),
            WebGLMsg::SwapBuffers(..) => (0, 0),
            WebGLMsg::ResizeContext(..) => (2, 0),
            _ => (1, 0),
        };
        Load {
            messages: 1,
            descriptors,
            bytes,
        }
    }
}

/// The most that may wait.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub one_context: Load,
    pub all: Load,
}

pub(crate) const LIMITS: Limits = Limits {
    one_context: Load {
        messages: 1 << 16,
        descriptors: 1 << 10,
        bytes: 512 << 20,
    },
    all: Load {
        messages: 1 << 18,
        descriptors: 1 << 12,
        bytes: 1 << 30,
    },
};

/// The messages of one context that waits.
#[derive(Debug, Default)]
pub(crate) struct Queue {
    messages: VecDeque<WebGLMsg>,
    load: Load,
}

impl Queue {
    fn push(&mut self, message: WebGLMsg) {
        self.load.add(Load::of(&message));
        self.messages.push_back(message);
    }

    pub(crate) fn pop(&mut self) -> Option<WebGLMsg> {
        let message = self.messages.pop_front()?;
        self.load.remove(Load::of(&message));
        Some(message)
    }

    fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }
}

/// A context that waits for the translation of one shader.
#[derive(Debug)]
struct WaitingContext {
    webview: WebViewId,
    translation: u64,
    shader: WebGLShaderId,
    /// The length of the source, which waits too.
    source: Load,
    queue: Queue,
}

/// A context goes on: its shader, and what came for it meanwhile.
#[derive(Debug)]
pub(crate) struct GoesOn {
    pub context: WebGLContextId,
    pub shader: WebGLShaderId,
    pub queue: Queue,
}

struct Job {
    translation: u64,
    source: ShaderSource,
}

struct WaitingJob {
    context: WebGLContextId,
    webview: WebViewId,
    job: Job,
}

/// What the second thread made of a shader: nothing if it is not valid.
pub(crate) struct Translated {
    translation: u64,
    pub source: Option<String>,
}

/// The contexts that wait for a translation, and the thread that makes the translations.
pub(crate) struct Waiting {
    contexts: FxHashMap<WebGLContextId, WaitingContext>,
    load: Load,
    limits: Limits,
    /// The translations that have not begun: at most one for each context.
    jobs: Vec<WaitingJob>,
    /// Whether the second thread has one. It is given the next one only when it has finished.
    is_translating: bool,
    /// The last translation that was asked for. No number is used twice.
    last_translation: u64,
    /// When each tab had its last turn.
    turns: FxHashMap<WebViewId, u64>,
    last_turn: u64,
    to_thread: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
    translated: Receiver<Translated>,
    /// So that `translated` never says that it is disconnected.
    _keeps_translated_open: Sender<Translated>,
}

impl Waiting {
    pub(crate) fn new(stack_size: usize) -> Waiting {
        Waiting::with(LIMITS, stack_size, ShaderSource::translate)
    }

    pub(crate) fn with(
        limits: Limits,
        stack_size: usize,
        translate: impl Fn(ShaderSource) -> Option<String> + Send + 'static,
    ) -> Waiting {
        let (to_thread, jobs) = unbounded::<Job>();
        let (sender, translated) = unbounded();
        let keeps_translated_open = sender.clone();
        let thread = thread::Builder::new()
            .name("WebGLShaders".to_owned())
            .stack_size(stack_size)
            .spawn(move || {
                for Job {
                    translation,
                    source,
                } in jobs
                {
                    // Without an answer the context would wait for ever.
                    let source = catch_unwind(AssertUnwindSafe(|| translate(source)))
                        .unwrap_or_else(|_| {
                            error!("The translation of a shader panicked");
                            None
                        });
                    let _ = sender.send(Translated {
                        translation,
                        source,
                    });
                }
            })
            .expect("Thread spawning failed");
        Waiting {
            contexts: FxHashMap::default(),
            load: Load::default(),
            limits,
            jobs: Vec::new(),
            is_translating: false,
            last_translation: 0,
            turns: FxHashMap::default(),
            last_turn: 0,
            to_thread: Some(to_thread),
            thread: Some(thread),
            translated,
            _keeps_translated_open: keeps_translated_open,
        }
    }

    /// Where the translations arrive. Each goes to [`Waiting::finish`].
    pub(crate) fn translated(&self) -> &Receiver<Translated> {
        &self.translated
    }

    pub(crate) fn is_waiting(&self, context: WebGLContextId) -> bool {
        self.contexts.contains_key(&context)
    }

    /// Have a shader translated. The context, which must not be waiting, waits from now on.
    pub(crate) fn translate(
        &mut self,
        context: WebGLContextId,
        webview: WebViewId,
        shader: WebGLShaderId,
        source: ShaderSource,
    ) {
        debug_assert!(!self.is_waiting(context));
        self.last_translation += 1;
        let translation = self.last_translation;
        let load = Load {
            bytes: source.len(),
            ..Default::default()
        };
        self.load.add(load);
        self.contexts.insert(
            context,
            WaitingContext {
                webview,
                translation,
                shader,
                source: load,
                queue: Queue::default(),
            },
        );
        self.jobs.push(WaitingJob {
            context,
            webview,
            job: Job {
                translation,
                source,
            },
        });
        self.begin_the_next();
    }

    /// Keep a message for a context that waits.
    pub(crate) fn hold(&mut self, context: WebGLContextId, message: WebGLMsg) {
        let Some(waiting) = self.contexts.get_mut(&context) else {
            debug_assert!(false, "{context:?} does not wait");
            return;
        };
        let load = Load::of(&message);
        waiting.queue.push(message);
        self.load.add(load);
    }

    /// Put the rest of a queue back: its context waits for another shader now.
    pub(crate) fn put_back(&mut self, context: WebGLContextId, queue: Queue) {
        if queue.is_empty() {
            return;
        }
        let Some(waiting) = self.contexts.get_mut(&context) else {
            debug_assert!(false, "{context:?} does not wait");
            return;
        };
        debug_assert!(waiting.queue.is_empty());
        self.load.add(queue.load);
        waiting.queue = queue;
    }

    /// A translation has ended. `None` if nobody waits for it any more.
    pub(crate) fn finish(&mut self, translated: &Translated) -> Option<GoesOn> {
        self.is_translating = false;
        self.begin_the_next();
        let context = self
            .contexts
            .iter()
            .find(|(_, waiting)| waiting.translation == translated.translation)
            .map(|(context, _)| *context)?;
        self.stop_waiting(context)
    }

    /// The context waits no longer: it is gone, or it gives its shader up.
    pub(crate) fn stop_waiting(&mut self, context: WebGLContextId) -> Option<GoesOn> {
        let waiting = self.contexts.remove(&context)?;
        self.load.remove(waiting.source);
        self.load.remove(waiting.queue.load);
        self.jobs.retain(|waiting| waiting.context != context);
        Some(GoesOn {
            context,
            shader: waiting.shader,
            queue: waiting.queue,
        })
    }

    /// The context that has to give its shader up, because more waits than may: the `last` one
    /// that a message was kept for. If it is all of them together, it is the one with the most in
    /// the tab with the most, so that many small contexts of one tab do not make another give up.
    /// Of equal ones it is the newest.
    pub(crate) fn above_a_limit(&self, last: WebGLContextId) -> Option<WebGLContextId> {
        let parts: [fn(&Load) -> usize; 3] = [
            |load| load.messages,
            |load| load.descriptors,
            |load| load.bytes,
        ];
        let load_of = |waiting: &WaitingContext| {
            let mut load = waiting.queue.load;
            load.add(waiting.source);
            load
        };
        if let Some(waiting) = self.contexts.get(&last) {
            let load = load_of(waiting);
            if parts
                .iter()
                .any(|part| part(&load) > part(&self.limits.one_context))
            {
                return Some(last);
            }
        }
        let part = parts
            .iter()
            .find(|part| part(&self.load) > part(&self.limits.all))?;
        // How much waits for each tab, and its newest translation.
        let mut tabs: FxHashMap<WebViewId, (usize, u64)> = FxHashMap::default();
        for waiting in self.contexts.values() {
            let (load, newest) = tabs.entry(waiting.webview).or_default();
            *load = load.saturating_add(part(&load_of(waiting)));
            *newest = waiting.translation.max(*newest);
        }
        let (tab, _) = tabs.into_iter().max_by_key(|(_, most)| *most)?;
        self.contexts
            .iter()
            .filter(|(_, waiting)| waiting.webview == tab)
            .max_by_key(|(_, waiting)| (part(&load_of(waiting)), waiting.translation))
            .map(|(context, _)| *context)
    }

    /// Nothing of this painter is drawn any more.
    pub(crate) fn forget_painter(&mut self, painter: PainterId) {
        self.turns
            .retain(|webview, _| PainterId::from(*webview) != painter);
    }

    /// Tabs take turns, and the contexts of one tab too: a context has one translation at a time,
    /// and its next one is put at the end. It is not the painter that has a turn: all tabs of a
    /// window can share one.
    fn begin_the_next(&mut self) {
        if self.is_translating {
            return;
        }
        let next = (0..self.jobs.len()).min_by_key(|index| {
            self.turns
                .get(&self.jobs[*index].webview)
                .copied()
                .unwrap_or_default()
        });
        let Some(next) = next else {
            return;
        };
        let next = self.jobs.remove(next);
        self.last_turn += 1;
        self.turns.insert(next.webview, self.last_turn);
        self.is_translating = true;
        if let Some(to_thread) = &self.to_thread &&
            to_thread.send(next.job).is_err()
        {
            warn!("The thread that translates shaders is gone");
        }
    }
}

impl Drop for Waiting {
    /// Wait for the translation that is going on: ANGLE must not run while the process ends.
    fn drop(&mut self) {
        self.to_thread = None;
        if let Some(thread) = self.thread.take() &&
            thread.join().is_err()
        {
            error!("The thread that translates shaders panicked");
        }
    }
}

/// How many descriptors a command has, and how many bytes of data. What is not named here is
/// taken for a command with a sender.
fn descriptors_and_bytes(command: &WebGLCommand) -> (usize, usize) {
    use WebGLCommand::*;
    let strings = |strings: &[String]| {
        strings
            .iter()
            .map(|string| string.len() + size_of::<String>())
            .sum::<usize>()
    };
    match command {
        BufferData(_, data, _) | BufferSubData(_, _, data) => (1, data.len()),
        TexImage3D { data, .. } |
        TexImage2D { data, .. } |
        TexSubImage2D { data, .. } |
        CompressedTexImage2D { data, .. } |
        CompressedTexSubImage2D { data, .. } => (1, data.len()),

        CompileShader(_, source, _) => (0, source.len()),
        BindAttribLocation(_, _, name) => (0, name.len()),
        TransformFeedbackVaryings(_, names, _) => (0, strings(names)),
        GetFragDataLocation(_, name, _) => (1, name.len()),
        GetUniformLocation(_, name, _) => (1, name.len()),
        GetUniformBlockIndex(_, name, _) => (1, name.len()),
        GetUniformIndices(_, names, _) => (1, strings(names)),
        GetActiveUniforms(_, indices, ..) => (1, size_of_val(&**indices)),
        InitializeFramebuffer { colors, .. } => (1, size_of_val(&**colors)),

        Uniform1fv(_, values) |
        Uniform2fv(_, values) |
        Uniform3fv(_, values) |
        Uniform4fv(_, values) |
        UniformMatrix2fv(_, values) |
        UniformMatrix3fv(_, values) |
        UniformMatrix4fv(_, values) |
        UniformMatrix3x2fv(_, values) |
        UniformMatrix4x2fv(_, values) |
        UniformMatrix2x3fv(_, values) |
        UniformMatrix4x3fv(_, values) |
        UniformMatrix2x4fv(_, values) |
        UniformMatrix3x4fv(_, values) |
        ClearBufferfv(_, _, values) => (0, size_of_val(&**values)),
        Uniform1iv(_, values) |
        Uniform2iv(_, values) |
        Uniform3iv(_, values) |
        Uniform4iv(_, values) |
        ClearBufferiv(_, _, values) => (0, size_of_val(&**values)),
        Uniform1uiv(_, values) |
        Uniform2uiv(_, values) |
        Uniform3uiv(_, values) |
        Uniform4uiv(_, values) |
        ClearBufferuiv(_, _, values) |
        InvalidateFramebuffer(_, values) |
        InvalidateSubFramebuffer(_, values, ..) |
        DrawBuffers(values) => (0, size_of_val(&**values)),

        ActiveTexture(..) |
        BlendColor(..) |
        BlendEquation(..) |
        BlendEquationSeparate(..) |
        BlendFunc(..) |
        BlendFuncSeparate(..) |
        AttachShader(..) |
        DetachShader(..) |
        CopyBufferSubData(..) |
        Clear(..) |
        ClearColor(..) |
        ClearDepth(..) |
        ClearStencil(..) |
        ColorMask(..) |
        CullFace(..) |
        FrontFace(..) |
        DepthFunc(..) |
        DepthMask(..) |
        DepthRange(..) |
        Enable(..) |
        Disable(..) |
        CopyTexImage2D(..) |
        CopyTexSubImage2D(..) |
        DeleteBuffer(..) |
        DeleteFramebuffer(..) |
        DeleteRenderbuffer(..) |
        DeleteTexture(..) |
        DeleteProgram(..) |
        DeleteShader(..) |
        BindBuffer(..) |
        BindFramebuffer(..) |
        BindRenderbuffer(..) |
        BindTexture(..) |
        BlitFrameBuffer(..) |
        DisableVertexAttribArray(..) |
        EnableVertexAttribArray(..) |
        FramebufferRenderbuffer(..) |
        FramebufferTexture2D(..) |
        DeleteTransformFeedback(..) |
        BindTransformFeedback(..) |
        BeginTransformFeedback(..) |
        EndTransformFeedback() |
        PauseTransformFeedback() |
        ResumeTransformFeedback() |
        PolygonOffset(..) |
        RenderbufferStorage(..) |
        RenderbufferStorageMultisample(..) |
        ReadPixelsPP(..) |
        SampleCoverage(..) |
        Scissor(..) |
        StencilFunc(..) |
        StencilFuncSeparate(..) |
        StencilMask(..) |
        StencilMaskSeparate(..) |
        StencilOp(..) |
        StencilOpSeparate(..) |
        WaitSync(..) |
        DeleteSync(..) |
        Hint(..) |
        LineWidth(..) |
        PixelStorei(..) |
        Uniform1f(..) |
        Uniform1i(..) |
        Uniform1ui(..) |
        Uniform2f(..) |
        Uniform2i(..) |
        Uniform2ui(..) |
        Uniform3f(..) |
        Uniform3i(..) |
        Uniform3ui(..) |
        Uniform4f(..) |
        Uniform4i(..) |
        Uniform4ui(..) |
        UseProgram(..) |
        ValidateProgram(..) |
        VertexAttrib(..) |
        VertexAttribI(..) |
        VertexAttribU(..) |
        VertexAttribPointer(..) |
        VertexAttribIPointer(..) |
        VertexAttribPointer2f(..) |
        SetViewport(..) |
        TexImage2DPBO { .. } |
        Flush |
        GenerateMipmap(..) |
        DeleteVertexArray(..) |
        BindVertexArray(..) |
        TexParameteri(..) |
        TexParameterf(..) |
        TexStorage2D(..) |
        TexStorage3D(..) |
        DrawArrays { .. } |
        DrawArraysInstanced { .. } |
        DrawElements { .. } |
        DrawElementsInstanced { .. } |
        VertexAttribDivisor { .. } |
        UniformBlockBinding(..) |
        BeginQuery(..) |
        DeleteQuery(..) |
        EndQuery(..) |
        DeleteSampler(..) |
        BindSampler(..) |
        SetSamplerParameterFloat(..) |
        SetSamplerParameterInt(..) |
        BindBufferBase(..) |
        BindBufferRange(..) |
        ClearBufferfi(..) |
        FramebufferTextureLayer(..) |
        ReadBuffer(..) => (0, 0),

        _ => (1, 0),
    }
}
