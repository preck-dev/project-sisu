/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://www.khronos.org/registry/webgl/specs/latest/1.0/webgl.idl
use dom_struct::dom_struct;
use script_bindings::cell::DomRefCell;
use script_bindings::reflector::{AssociatedMemory, Reflector};
use script_bindings::root::DomRoot;
use script_bindings::weakref::WeakRef;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::GenericReceiver;
use servo_canvas_traits::webgl::{WebGLCommand, WebGLContextId, WebGLMsgSender};

use crate::dom::bindings::codegen::Bindings::WebGLObjectBinding::WebGLObjectMethods;
use crate::dom::bindings::str::USVString;
use crate::dom::send_to_drawing_thread;
use crate::dom::webgl::webglrenderingcontext::WebGLRenderingContext;
use crate::dom::webglrenderingcontext::{Operation, capture_webgl_backtrace};

#[dom_struct]
pub(crate) struct WebGLObject {
    reflector_: Reflector<AssociatedMemory>,
    #[no_trace]
    webgl_sender: WebGLMsgSender,
    context: WeakRef<WebGLRenderingContext>,
    /// How often the context had been restored when the object was made.
    generation: u32,
    label: DomRefCell<USVString>,
}

impl WebGLObject {
    pub(crate) fn new_inherited(context: &WebGLRenderingContext) -> WebGLObject {
        WebGLObject {
            reflector_: Reflector::new(),
            webgl_sender: context.sender().clone(),
            context: WeakRef::new(context),
            generation: context.generation(),
            label: DomRefCell::new(USVString::default()),
        }
    }

    /// Get the [`WebGLRenderingContext`] that created this object.
    ///
    /// If `None` is returned the [`WebGLRenderingContext`] has already been garbage collected.
    pub(crate) fn context(&self) -> Option<DomRoot<WebGLRenderingContext>> {
        self.context.root()
    }

    pub(crate) fn generation(&self) -> u32 {
        self.generation
    }

    #[inline]
    pub(crate) fn context_id(&self) -> WebGLContextId {
        self.webgl_sender.context_id()
    }

    /// What the WebGL thread answers about this object, or nothing: see
    /// [`WebGLRenderingContext::answer`].
    pub(crate) fn answer<T>(&self, receiver: GenericReceiver<T>) -> Option<T>
    where
        T: for<'de> Deserialize<'de> + Serialize,
    {
        match self.context() {
            Some(context) => context.answer(receiver),
            None => receiver.recv().ok(),
        }
    }

    #[inline]
    pub(crate) fn send_with_fallibility(&self, command: WebGLCommand, fallibility: Operation) {
        let result =
            send_to_drawing_thread(|| self.webgl_sender.send(command, capture_webgl_backtrace()));
        if result.is_err() &&
            matches!(fallibility, Operation::Infallible) &&
            let Some(context) = self.context()
        {
            context.lose();
        }
    }

    #[inline]
    pub(crate) fn send_command(&self, command: WebGLCommand) {
        self.send_with_fallibility(command, Operation::Infallible);
    }
}

impl WebGLObjectMethods<crate::DomTypeHolder> for WebGLObject {
    /// <https://registry.khronos.org/webgl/specs/latest/1.0/#5.3>
    fn Label(&self) -> USVString {
        self.label.borrow().clone()
    }

    /// <https://registry.khronos.org/webgl/specs/latest/1.0/#5.3>
    fn SetLabel(&self, value: USVString) {
        *self.label.borrow_mut() = value;
    }
}
