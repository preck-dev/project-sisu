/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;
use std::rc::Rc;

use dom_struct::dom_struct;
use js::context::JSContext;
use rustc_hash::FxHashMap;
use script_bindings::cell::DomRefCell;
use script_bindings::reflector::reflect_dom_object;
use servo_canvas_traits::webgl::{WebGLBufferId, WebGLCommand, webgl_channel};

use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{DomRoot, MutNullableDom};
use crate::dom::webgl::webglobject::WebGLObject;
use crate::dom::webgl::webglobjectsender::WebGLObjectSender;
use crate::dom::webgl::webglprogram::WebGLProgram;
use crate::dom::webgl::webglrenderingcontext::{Operation, WebGLRenderingContext};

#[derive(JSTraceable, MallocSizeOf)]
struct DroppableWebGLTransformFeedback {
    #[no_trace]
    #[ignore_malloc_size_of = "Shared by the objects of the context"]
    sender: Rc<WebGLObjectSender>,
    id: u32,
    marked_for_deletion: Cell<bool>,
}

impl DroppableWebGLTransformFeedback {
    fn delete(&self, operation_fallibility: Operation) {
        if self.is_valid() && self.id() != 0 {
            self.marked_for_deletion.set(true);
            self.sender.send(
                WebGLCommand::DeleteTransformFeedback(self.id()),
                operation_fallibility,
            );
        }
    }

    fn id(&self) -> u32 {
        self.id
    }

    fn is_valid(&self) -> bool {
        !self.marked_for_deletion.get()
    }
}

impl Drop for DroppableWebGLTransformFeedback {
    fn drop(&mut self) {
        self.delete(Operation::Fallible);
    }
}

#[dom_struct]
pub(crate) struct WebGLTransformFeedback {
    webgl_object: WebGLObject,
    has_been_bound: Cell<bool>,
    is_active: Cell<bool>,
    is_paused: Cell<bool>,
    /// The program that it was begun with, while it is active.
    program: MutNullableDom<WebGLProgram>,
    /// The buffers at the indexed bindings of this object.
    #[no_trace]
    buffers: DomRefCell<FxHashMap<u32, WebGLBufferId>>,
    droppable: DroppableWebGLTransformFeedback,
}

impl WebGLTransformFeedback {
    fn new_inherited(context: &WebGLRenderingContext, id: u32) -> Self {
        Self {
            webgl_object: WebGLObject::new_inherited(context),
            has_been_bound: Cell::new(false),
            is_active: Cell::new(false),
            is_paused: Cell::new(false),
            program: Default::default(),
            buffers: Default::default(),
            droppable: DroppableWebGLTransformFeedback {
                sender: context.object_sender(),
                id,
                marked_for_deletion: Cell::new(false),
            },
        }
    }

    /// The object that is bound when the page has bound none. GL has it already, as 0.
    pub(crate) fn new_default(
        cx: &mut JSContext,
        context: &WebGLRenderingContext,
    ) -> DomRoot<Self> {
        let default = Box::new(WebGLTransformFeedback::new_inherited(context, 0));
        default.has_been_bound.set(true);
        reflect_dom_object(cx, default, &*context.global())
    }

    pub(crate) fn new(
        cx: &mut JSContext,
        context: &WebGLRenderingContext,
    ) -> Option<DomRoot<Self>> {
        let (sender, receiver) = webgl_channel().unwrap();
        context.send_command(WebGLCommand::CreateTransformFeedback(sender));
        let id = context.answer(receiver)?;

        Some(reflect_dom_object(
            cx,
            Box::new(WebGLTransformFeedback::new_inherited(context, id)),
            &*context.global(),
        ))
    }
}

impl WebGLTransformFeedback {
    /// For the default object of a context that is restored.
    pub(crate) fn reset(&self) {
        self.is_active.set(false);
        self.is_paused.set(false);
        self.program.set(None);
        self.buffers.borrow_mut().clear();
    }

    pub(crate) fn bind(&self, context: &WebGLRenderingContext, target: u32) {
        context.send_command(WebGLCommand::BindTransformFeedback(target, self.id()));
        self.has_been_bound.set(true);
    }

    /// `bindBufferBase` or `bindBufferRange` has set the indexed binding `index`.
    pub(crate) fn set_buffer(&self, index: u32, buffer: Option<WebGLBufferId>) {
        let mut buffers = self.buffers.borrow_mut();
        match buffer {
            Some(buffer) => buffers.insert(index, buffer),
            None => buffers.remove(&index),
        };
    }

    pub(crate) fn unbind_buffer(&self, buffer: WebGLBufferId) {
        self.buffers
            .borrow_mut()
            .retain(|_, bound| *bound != buffer);
    }

    /// Whether one buffer is at two indexed bindings. WebGL does not begin with that.
    pub(crate) fn has_a_buffer_twice(&self) -> bool {
        let mut seen = Vec::new();
        self.buffers.borrow().values().any(|buffer| {
            let twice = seen.contains(buffer);
            seen.push(*buffer);
            twice
        })
    }

    pub(crate) fn begin(
        &self,
        context: &WebGLRenderingContext,
        primitive_mode: u32,
        program: &WebGLProgram,
    ) {
        if self.has_been_bound.get() && !self.is_active() {
            context.send_command(WebGLCommand::BeginTransformFeedback(primitive_mode));
            self.set_active(true);
            self.program.set(Some(program));
        }
    }

    pub(crate) fn end(&self, context: &WebGLRenderingContext) {
        if self.has_been_bound.get() && self.is_active() {
            // Also while it is paused: GL would not resume it with another program.
            context.send_command(WebGLCommand::EndTransformFeedback());
            self.set_pause(false);
            self.set_active(false);
            self.program.set(None);
        }
    }

    /// Whether it was begun with `program`. It is resumed with no other.
    pub(crate) fn was_begun_with(&self, program: Option<&WebGLProgram>) -> bool {
        self.program.get().as_deref() == program
    }

    pub(crate) fn resume(&self, context: &WebGLRenderingContext) {
        if self.is_active() && self.is_paused() {
            context.send_command(WebGLCommand::ResumeTransformFeedback());
            self.set_pause(false);
        }
    }

    pub(crate) fn pause(&self, context: &WebGLRenderingContext) {
        if self.is_active() && !self.is_paused() {
            context.send_command(WebGLCommand::PauseTransformFeedback());
            self.set_pause(true);
        }
    }

    pub(crate) fn id(&self) -> u32 {
        self.droppable.id()
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.droppable.is_valid()
    }

    pub(crate) fn is_active(&self) -> bool {
        self.is_active.get()
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.is_paused.get()
    }

    pub(crate) fn delete(&self, operation_fallibility: Operation) {
        self.droppable.delete(operation_fallibility);
    }

    pub(crate) fn set_active(&self, value: bool) {
        if self.is_valid() && self.has_been_bound.get() {
            self.is_active.set(value);
        }
    }

    pub(crate) fn set_pause(&self, value: bool) {
        if self.is_valid() && self.is_active() {
            self.is_paused.set(value);
        }
    }
}
