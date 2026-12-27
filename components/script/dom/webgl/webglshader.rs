/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://www.khronos.org/registry/webgl/specs/latest/1.0/webgl.idl
use std::cell::Cell;
use std::rc::Rc;

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::cell::DomRefCell;
use script_bindings::domstring::TracedDOMString;
use script_bindings::reflector::reflect_weak_referenceable_dom_object;
use servo_canvas_traits::shader_translation::{LONGEST_TRANSLATION, ShaderTarget};
use servo_canvas_traits::webgl::{
    GLLimits, GlType, ShaderExtensions, WebGLCommand, WebGLError, WebGLResult, WebGLSLVersion,
    WebGLShaderId, WebGLVersion, webgl_channel,
};
#[cfg(feature = "webgl")]
use {
    crate::dom::webgl::extensions::WebGLExtensions,
    crate::dom::webgl::extensions::extfragdepth::EXTFragDepth,
    crate::dom::webgl::extensions::extshadertexturelod::EXTShaderTextureLod,
    crate::dom::webgl::extensions::oesstandardderivatives::OESStandardDerivatives,
    crate::dom::webgl::webglobject::WebGLObject,
    crate::dom::webgl::webglobjectsender::WebGLObjectSender,
    crate::dom::webgl::webglrenderingcontext::{Operation, WebGLRenderingContext},
};

use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::DOMString;

#[derive(Clone, Copy, Debug, JSTraceable, MallocSizeOf, PartialEq)]
pub(crate) enum ShaderCompilationStatus {
    NotCompiled,
    Succeeded,
    Failed,
}

#[derive(JSTraceable, MallocSizeOf)]
struct DroppableWebGLShader {
    #[no_trace]
    #[ignore_malloc_size_of = "Shared by the objects of the context"]
    sender: Rc<WebGLObjectSender>,
    #[no_trace]
    id: WebGLShaderId,
    marked_for_deletion: Cell<bool>,
}

impl DroppableWebGLShader {
    fn mark_for_deletion(&self, operation_fallibility: Operation) {
        if !self.marked_for_deletion.get() {
            self.marked_for_deletion.set(true);
            self.sender
                .send(WebGLCommand::DeleteShader(self.id), operation_fallibility);
        }
    }
}

impl Drop for DroppableWebGLShader {
    fn drop(&mut self) {
        self.mark_for_deletion(Operation::Fallible);
    }
}

#[dom_struct]
pub(crate) struct WebGLShader {
    webgl_object: WebGLObject,
    gl_type: u32,
    source: DomRefCell<TracedDOMString>,
    info_log: DomRefCell<TracedDOMString>,
    attached_counter: Cell<u32>,
    compilation_status: Cell<ShaderCompilationStatus>,
    droppable: DroppableWebGLShader,
}

impl WebGLShader {
    fn new_inherited(context: &WebGLRenderingContext, id: WebGLShaderId, shader_type: u32) -> Self {
        Self {
            webgl_object: WebGLObject::new_inherited(context),
            gl_type: shader_type,
            source: Default::default(),
            info_log: Default::default(),
            attached_counter: Cell::new(0),
            compilation_status: Cell::new(ShaderCompilationStatus::NotCompiled),
            droppable: DroppableWebGLShader {
                sender: context.object_sender(),
                id,
                marked_for_deletion: Cell::new(false),
            },
        }
    }

    pub(crate) fn maybe_new(
        cx: &mut JSContext,
        context: &WebGLRenderingContext,
        shader_type: u32,
    ) -> Option<DomRoot<Self>> {
        let (sender, receiver) = webgl_channel().unwrap();
        context.send_command(WebGLCommand::CreateShader(shader_type, sender));
        context
            .answer(receiver)
            .flatten()
            .map(|id| WebGLShader::new(cx, context, id, shader_type))
    }

    pub(crate) fn new(
        cx: &mut JSContext,
        context: &WebGLRenderingContext,
        id: WebGLShaderId,
        shader_type: u32,
    ) -> DomRoot<Self> {
        reflect_weak_referenceable_dom_object(
            cx,
            Rc::new(WebGLShader::new_inherited(context, id, shader_type)),
            &*context.global(),
        )
    }
}

impl WebGLShader {
    pub(crate) fn id(&self) -> WebGLShaderId {
        self.droppable.id
    }

    pub(crate) fn gl_type(&self) -> u32 {
        self.gl_type
    }

    /// glCompileShader
    pub(crate) fn compile(
        &self,
        api_type: GlType,
        webgl_version: WebGLVersion,
        glsl_version: WebGLSLVersion,
        limits: &GLLimits,
        ext: &WebGLExtensions,
    ) -> WebGLResult<()> {
        if self.droppable.marked_for_deletion.get() && !self.is_attached() {
            return Err(WebGLError::InvalidValue);
        }
        if self.compilation_status.get() != ShaderCompilationStatus::NotCompiled {
            debug!("Compiling already compiled shader {}", self.id());
        }

        let source = String::from(self.source.borrow().str());
        let extensions = ShaderExtensions {
            standard_derivatives: ext.is_enabled::<OESStandardDerivatives>(),
            shader_texture_lod: ext.is_enabled::<EXTShaderTextureLod>(),
            frag_depth: ext.is_enabled::<EXTFragDepth>(),
        };
        let target = ShaderTarget {
            webgl_version,
            api_type,
            glsl_version,
            limits,
        };
        let compilation = target.compile(
            self.id(),
            self.gl_type,
            source,
            extensions,
            LONGEST_TRANSLATION,
        );
        if let Some(command) = compilation.command {
            self.upcast().send_command(command);
            self.compilation_status
                .set(ShaderCompilationStatus::Succeeded);
        } else {
            self.compilation_status.set(ShaderCompilationStatus::Failed);
            debug!(
                "Shader {} compilation failed: {}",
                self.id(),
                compilation.info_log
            );
        }

        *self.info_log.borrow_mut() = compilation.info_log.into();

        Ok(())
    }

    /// Mark this shader as deleted (if it wasn't previously)
    /// and delete it as if calling glDeleteShader.
    /// Currently does not check if shader is attached
    pub(crate) fn mark_for_deletion(&self, operation_fallibility: Operation) {
        self.droppable.mark_for_deletion(operation_fallibility);
    }

    pub(crate) fn is_marked_for_deletion(&self) -> bool {
        self.droppable.marked_for_deletion.get()
    }

    pub(crate) fn is_deleted(&self) -> bool {
        self.droppable.marked_for_deletion.get() && !self.is_attached()
    }

    pub(crate) fn is_attached(&self) -> bool {
        self.attached_counter.get() > 0
    }

    pub(crate) fn increment_attached_counter(&self) {
        self.attached_counter.set(self.attached_counter.get() + 1);
    }

    pub(crate) fn decrement_attached_counter(&self) {
        assert!(self.attached_counter.get() > 0);
        self.attached_counter.set(self.attached_counter.get() - 1);
    }

    /// glGetShaderInfoLog
    pub(crate) fn info_log(&self) -> DOMString {
        self.info_log.borrow().clone().root()
    }

    /// Get the shader source
    pub(crate) fn source(&self) -> DOMString {
        self.source.borrow().clone().root()
    }

    /// glShaderSource
    pub(crate) fn set_source(&self, source: DOMString) {
        *self.source.borrow_mut() = source.traced();
    }

    pub(crate) fn successfully_compiled(&self) -> bool {
        self.compilation_status.get() == ShaderCompilationStatus::Succeeded
    }
}
