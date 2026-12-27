/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://www.khronos.org/registry/webgl/specs/latest/1.0/webgl.idl
use std::cell::Cell;
use std::rc::Rc;

use dom_struct::dom_struct;
#[cfg(feature = "webxr")]
use euclid::Size2D;
use js::context::JSContext;
use script_bindings::cell::DomRefCell;
use script_bindings::reflector::reflect_dom_object;
use servo_canvas_traits::webgl::{
    TexComponentType, TexFormat, WebGLCommand, WebGLError, WebGLFramebufferBindingRequest,
    WebGLFramebufferId, WebGLResult, WebGLVersion, webgl_channel,
};
#[cfg(feature = "webxr")]
use webxr_api::Viewport;

use crate::dom::bindings::codegen::Bindings::WebGL2RenderingContextBinding::WebGL2RenderingContextConstants as constants;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
#[cfg(feature = "webxr")]
use crate::dom::bindings::root::MutNullableDom;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::webgl::validations::types::TexImageTarget;
use crate::dom::webgl::webglobject::WebGLObject;
use crate::dom::webgl::webglobjectsender::WebGLObjectSender;
use crate::dom::webgl::webglrenderbuffer::WebGLRenderbuffer;
use crate::dom::webgl::webglrenderingcontext::{Operation, WebGLRenderingContext};
use crate::dom::webgl::webgltexture::{ImageInfo, WebGLTexture};
#[cfg(feature = "webxr")]
use crate::dom::xrsession::XRSession;

pub(crate) enum CompleteForRendering {
    Complete,
    Incomplete,
}

#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
#[derive(Clone, JSTraceable, MallocSizeOf)]
enum WebGLFramebufferAttachment {
    Renderbuffer(Dom<WebGLRenderbuffer>),
    Texture {
        texture: Dom<WebGLTexture>,
        level: i32,
        /// Cube face or texture target, so faces count as distinct images.
        target: u32,
        /// Array or 3D slice; `None` for a 2D or cube face image.
        layer: Option<i32>,
    },
}

impl WebGLFramebufferAttachment {
    /// Whether one of these parts of the image, which are bits of `clear`, was never written.
    fn needs_initialization(&self, parts: u32) -> bool {
        match *self {
            WebGLFramebufferAttachment::Renderbuffer(ref r) => !r.is_initialized(parts),
            WebGLFramebufferAttachment::Texture { .. } => false,
        }
    }

    fn mark_initialized(&self, parts: u32) {
        match *self {
            WebGLFramebufferAttachment::Renderbuffer(ref r) => r.mark_initialized(parts),
            WebGLFramebufferAttachment::Texture { .. } => (),
        }
    }

    /// Whether both hold one image: a renderbuffer, or one level, face and layer of a texture.
    /// The objects are compared and not their ids: GL gives the name of a deleted object to a new
    /// one, also while a framebuffer still holds the deleted one.
    fn is_same_image(&self, other: &Self) -> bool {
        use WebGLFramebufferAttachment::{Renderbuffer, Texture};
        match (self, other) {
            (Renderbuffer(a), Renderbuffer(b)) => a == b,
            (
                Texture {
                    texture: a,
                    level: level_a,
                    target: target_a,
                    layer: layer_a,
                },
                Texture {
                    texture: b,
                    level: level_b,
                    target: target_b,
                    layer: layer_b,
                },
            ) => a == b && level_a == level_b && target_a == target_b && layer_a == layer_b,
            _ => false,
        }
    }

    fn root(&self) -> WebGLFramebufferAttachmentRoot {
        match self {
            WebGLFramebufferAttachment::Renderbuffer(rb) => {
                WebGLFramebufferAttachmentRoot::Renderbuffer(DomRoot::from_ref(rb))
            },
            WebGLFramebufferAttachment::Texture { texture, .. } => {
                WebGLFramebufferAttachmentRoot::Texture(DomRoot::from_ref(texture))
            },
        }
    }

    fn is_deleted(&self) -> bool {
        match self {
            WebGLFramebufferAttachment::Renderbuffer(rb) => rb.is_deleted(),
            WebGLFramebufferAttachment::Texture { texture, .. } => texture.is_deleted(),
        }
    }

    fn detach(&self) {
        match self {
            WebGLFramebufferAttachment::Renderbuffer(rb) => rb.detach_from_framebuffer(),
            WebGLFramebufferAttachment::Texture { texture, .. } => {
                texture.detach_from_framebuffer()
            },
        }
    }
}

#[derive(Clone, JSTraceable, MallocSizeOf)]
pub(crate) enum WebGLFramebufferAttachmentRoot {
    Renderbuffer(DomRoot<WebGLRenderbuffer>),
    Texture(DomRoot<WebGLTexture>),
}

#[derive(JSTraceable, MallocSizeOf)]
struct DroppableWebGLFramebuffer {
    #[no_trace]
    id: WebGLFramebufferId,
    is_deleted: Cell<bool>,
    #[no_trace]
    #[ignore_malloc_size_of = "Shared by the objects of the context"]
    sender: Rc<WebGLObjectSender>,
}

impl DroppableWebGLFramebuffer {
    fn new(id: WebGLFramebufferId, is_deleted: Cell<bool>, sender: Rc<WebGLObjectSender>) -> Self {
        Self {
            id,
            is_deleted,
            sender,
        }
    }
}

impl DroppableWebGLFramebuffer {
    pub(crate) fn id(&self) -> WebGLFramebufferId {
        self.id
    }
    pub(crate) fn is_deleted(&self) -> bool {
        self.is_deleted.get()
    }

    pub(crate) fn set_deleted(&self, deleted: bool) {
        self.is_deleted.set(deleted);
    }

    pub(crate) fn delete(&self, operation_fallibility: Operation) {
        if !self.is_deleted() {
            self.set_deleted(true);
            self.sender.send(
                WebGLCommand::DeleteFramebuffer(self.id()),
                operation_fallibility,
            );
        }
    }
}

impl Drop for DroppableWebGLFramebuffer {
    fn drop(&mut self) {
        self.delete(Operation::Fallible);
    }
}

#[dom_struct]
pub(crate) struct WebGLFramebuffer {
    webgl_object: WebGLObject,
    #[no_trace]
    webgl_version: WebGLVersion,
    target: Cell<Option<u32>>,
    size: Cell<Option<(i32, i32)>>,
    status: Cell<u32>,
    // The attachment points for textures and renderbuffers on this
    // FBO.
    colors: Vec<DomRefCell<Option<WebGLFramebufferAttachment>>>,
    depth: DomRefCell<Option<WebGLFramebufferAttachment>>,
    stencil: DomRefCell<Option<WebGLFramebufferAttachment>>,
    depthstencil: DomRefCell<Option<WebGLFramebufferAttachment>>,
    color_read_buffer: Cell<u32>,
    color_draw_buffers: DomRefCell<Vec<u32>>,
    // Framebuffers for XR keep a reference to the XR session.
    // https://github.com/immersive-web/webxr/issues/856
    #[cfg(feature = "webxr")]
    xr_session: MutNullableDom<XRSession>,
    droppable: DroppableWebGLFramebuffer,
}

impl WebGLFramebuffer {
    fn new_inherited(context: &WebGLRenderingContext, id: WebGLFramebufferId) -> Self {
        Self {
            webgl_object: WebGLObject::new_inherited(context),
            webgl_version: context.webgl_version(),
            target: Cell::new(None),
            size: Cell::new(None),
            status: Cell::new(constants::FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT),
            colors: vec![DomRefCell::new(None); context.limits().max_color_attachments as usize],
            depth: DomRefCell::new(None),
            stencil: DomRefCell::new(None),
            depthstencil: DomRefCell::new(None),
            color_read_buffer: Cell::new(constants::COLOR_ATTACHMENT0),
            color_draw_buffers: DomRefCell::new(vec![constants::COLOR_ATTACHMENT0]),
            #[cfg(feature = "webxr")]
            xr_session: Default::default(),
            droppable: DroppableWebGLFramebuffer::new(
                id,
                Cell::new(false),
                context.object_sender(),
            ),
        }
    }

    pub(crate) fn maybe_new(
        cx: &mut JSContext,
        context: &WebGLRenderingContext,
    ) -> Option<DomRoot<Self>> {
        let (sender, receiver) = webgl_channel().unwrap();
        context.send_command(WebGLCommand::CreateFramebuffer(sender));
        let id = context.answer(receiver).flatten()?;
        let framebuffer = WebGLFramebuffer::new(cx, context, id);
        Some(framebuffer)
    }

    // TODO: depth, stencil and alpha
    // https://github.com/servo/servo/issues/24498
    #[cfg(feature = "webxr")]
    pub(crate) fn maybe_new_webxr(
        cx: &mut JSContext,
        session: &XRSession,
        context: &WebGLRenderingContext,
        size: Size2D<i32, Viewport>,
    ) -> Option<DomRoot<Self>> {
        let framebuffer = Self::maybe_new(cx, context)?;
        framebuffer.size.set(Some((size.width, size.height)));
        framebuffer.status.set(constants::FRAMEBUFFER_COMPLETE);
        framebuffer.xr_session.set(Some(session));
        Some(framebuffer)
    }

    pub(crate) fn new(
        cx: &mut JSContext,
        context: &WebGLRenderingContext,
        id: WebGLFramebufferId,
    ) -> DomRoot<Self> {
        reflect_dom_object(
            cx,
            Box::new(WebGLFramebuffer::new_inherited(context, id)),
            &*context.global(),
        )
    }
}

impl WebGLFramebuffer {
    pub(crate) fn id(&self) -> WebGLFramebufferId {
        self.droppable.id()
    }

    #[cfg(feature = "webxr")]
    fn is_in_xr_session(&self) -> bool {
        self.xr_session.get().is_some()
    }

    #[cfg(not(feature = "webxr"))]
    fn is_in_xr_session(&self) -> bool {
        false
    }

    pub(crate) fn validate_transparent(&self) -> WebGLResult<()> {
        if self.is_in_xr_session() {
            Err(WebGLError::InvalidOperation)
        } else {
            Ok(())
        }
    }

    pub(crate) fn bind(&self, target: u32) {
        // Update the framebuffer status on binding.  It may have
        // changed if its attachments were resized or deleted while
        // we've been unbound.
        self.refresh_status();

        self.target.set(Some(target));
        self.upcast().send_command(WebGLCommand::BindFramebuffer(
            target,
            WebGLFramebufferBindingRequest::Explicit(self.id()),
        ));
    }

    pub(crate) fn delete(&self, operation_fallibility: Operation) {
        self.droppable.delete(operation_fallibility);
    }

    pub(crate) fn is_deleted(&self) -> bool {
        // TODO: if a framebuffer has an attachment which is invalid due to
        // being outside a webxr rAF, should this make the framebuffer invalid?
        // https://github.com/immersive-web/layers/issues/196
        self.droppable.is_deleted()
    }

    pub(crate) fn size(&self) -> Option<(i32, i32)> {
        self.size.get()
    }

    /// Look at the attachments as they are now. A texture and a renderbuffer tell only one of the
    /// framebuffers that hold them when their image changes, so the status and the size can be
    /// out of date.
    pub(crate) fn refresh_status(&self) {
        // The script does not know the attachments of an XR session's framebuffer.
        if !self.is_in_xr_session() {
            self.update_status();
        }
    }

    /// The attachment points for depth and stencil, each with its bits of `clear`.
    fn depth_stencil_slots(&self) -> [(&DomRefCell<Option<WebGLFramebufferAttachment>>, u32); 3] {
        [
            (&self.depth, constants::DEPTH_BUFFER_BIT),
            (&self.stencil, constants::STENCIL_BUFFER_BIT),
            (
                &self.depthstencil,
                constants::DEPTH_BUFFER_BIT | constants::STENCIL_BUFFER_BIT,
            ),
        ]
    }

    /// Whether a renderbuffer of this framebuffer has never been drawn to or cleared since it got
    /// its storage. The renderbuffer knows it, because other framebuffers may hold it as well.
    fn needs_initialization(&self) -> bool {
        self.depth_stencil_slots()
            .into_iter()
            .any(|(slot, parts)| slot_needs_initialization(slot, parts)) ||
            self.colors
                .iter()
                .any(|slot| slot_needs_initialization(slot, constants::COLOR_BUFFER_BIT))
    }

    /// Returns whether this framebuffer has a stencil buffer.
    ///
    /// <https://registry.khronos.org/webgl/specs/latest/1.0/#STENCIL_SEPARATE_LIMIT>
    pub(crate) fn has_stencil_attachment(&self) -> bool {
        // STENCIL_ATTACHMENT        → self.stencil
        //
        // DEPTH_STENCIL_ATTACHMENT  → WebGL1: self.depthstencil
        //                             WebGL2: self.depth (mirrored into self.stencil)
        self.stencil.borrow().is_some() || self.depthstencil.borrow().is_some()
    }

    pub(crate) fn get_attachment_formats(
        &self,
    ) -> WebGLResult<(Option<u32>, Option<u32>, Option<u32>)> {
        if self.check_status() != constants::FRAMEBUFFER_COMPLETE {
            return Err(WebGLError::InvalidFramebufferOperation);
        }
        Ok((
            self.attachment_gl_format(self.read_buffer()),
            self.attachment_gl_format(constants::DEPTH_ATTACHMENT),
            self.attachment_gl_format(constants::STENCIL_ATTACHMENT),
        ))
    }

    pub(crate) fn color_draw_buffer_formats(&self) -> Vec<u32> {
        self.color_draw_buffers
            .borrow()
            .iter()
            .filter_map(|&buffer| self.attachment_gl_format(buffer))
            .collect()
    }

    /// Returns whether any draw buffer writes to an integer color buffer.
    pub(crate) fn has_integer_color_draw_buffer(&self) -> bool {
        self.color_draw_buffers.borrow().iter().any(|&buffer| {
            matches!(
                self.attachment_effective_format(buffer)
                    .and_then(TexFormat::component_type),
                Some(TexComponentType::SignedInt | TexComponentType::UnsignedInt)
            )
        })
    }

    pub(crate) fn color_read_buffer_is_texture(&self) -> bool {
        matches!(
            self.attachment(self.read_buffer()),
            Some(WebGLFramebufferAttachmentRoot::Texture(_))
        )
    }

    fn attachment_gl_format(&self, attachment: u32) -> Option<u32> {
        self.attachment_effective_format(attachment)
            .map(|format| format.as_gl_constant())
    }

    fn check_attachment_constraints<'a>(
        &self,
        attachment: &Option<WebGLFramebufferAttachment>,
        mut constraints: impl Iterator<Item = &'a u32>,
        fb_size: &mut Option<(i32, i32)>,
    ) -> Result<(), u32> {
        // Get the size of this attachment.
        let (format, size) = match attachment {
            Some(WebGLFramebufferAttachment::Renderbuffer(att_rb)) => {
                (Some(att_rb.internal_format()), att_rb.size())
            },
            Some(WebGLFramebufferAttachment::Texture {
                texture: att_tex,
                level,
                target,
                ..
            }) => match attached_image_info(att_tex, *level, *target) {
                Some(info) => (
                    Some(info.internal_format().as_gl_constant()),
                    Some((info.width() as i32, info.height() as i32)),
                ),
                None => return Err(constants::FRAMEBUFFER_INCOMPLETE_ATTACHMENT),
            },
            None => (None, None),
        };

        // Make sure that, if we've found any other attachment,
        // that the size matches.
        if size.is_some() {
            if fb_size.is_some() && size != *fb_size {
                return Err(constants::FRAMEBUFFER_INCOMPLETE_DIMENSIONS);
            } else {
                *fb_size = size;
            }
        }

        if let Some(format) = format &&
            constraints.all(|c| *c != format)
        {
            return Err(constants::FRAMEBUFFER_INCOMPLETE_ATTACHMENT);
        }

        Ok(())
    }

    /// Whether one image sits behind two color attachment points, which WebGL 2 reports as
    /// `FRAMEBUFFER_UNSUPPORTED`.
    fn has_shared_color_image(&self) -> bool {
        self.colors.iter().enumerate().any(|(i, slot)| {
            let slot = slot.borrow();
            let Some(att) = slot.as_ref() else {
                return false;
            };
            self.colors[..i].iter().any(|earlier| {
                earlier
                    .borrow()
                    .as_ref()
                    .is_some_and(|earlier| earlier.is_same_image(att))
            })
        })
    }

    pub(crate) fn update_status(&self) {
        let z = self.depth.borrow();
        let s = self.stencil.borrow();
        let zs = self.depthstencil.borrow();
        let has_z = z.is_some();
        let has_s = s.is_some();
        let has_zs = zs.is_some();

        let is_supported = match self.webgl_version {
            // From the WebGL 1.0 spec, 6.6 ("Framebuffer Object Attachments"):
            //
            //    "In the WebGL API, it is an error to concurrently attach
            //     renderbuffers to the following combinations of
            //     attachment points:
            //
            //     DEPTH_ATTACHMENT + DEPTH_STENCIL_ATTACHMENT
            //     STENCIL_ATTACHMENT + DEPTH_STENCIL_ATTACHMENT
            //     DEPTH_ATTACHMENT + STENCIL_ATTACHMENT
            //
            //     If any of the constraints above are violated, then:
            //
            //     checkFramebufferStatus must return FRAMEBUFFER_UNSUPPORTED."
            WebGLVersion::WebGL1 => !(has_zs && (has_z || has_s)) && !(has_z && has_s),

            // In WebGL 2.0, DEPTH_STENCIL_ATTACHMENT is considered an alias for
            // DEPTH_ATTACHMENT + STENCIL_ATTACHMENT, i.e., the same image is attached to both DEPTH_ATTACHMENT
            // and STENCIL_ATTACHMENT, overwriting the original images attached to the two attachment points.
            // If different images are bound to the depth and stencil attachment points, checkFramebufferStatus
            // returns FRAMEBUFFER_UNSUPPORTED, and getFramebufferAttachmentParameter with attachment of
            // DEPTH_STENCIL_ATTACHMENT generates an INVALID_OPERATION error.
            // -- WebGL 2.0 spec, 4.1.5 Framebuffer Object Attachments
            WebGLVersion::WebGL2 => {
                let depth_stencil_match = match (&*z, &*s) {
                    (Some(z), Some(s)) => z.is_same_image(s),
                    _ => true,
                };
                depth_stencil_match && !self.has_shared_color_image()
            },
        };
        if !is_supported {
            return self.status.set(constants::FRAMEBUFFER_UNSUPPORTED);
        }

        let mut fb_size = None;

        let attachments = [&*z, &*s, &*zs];
        let webgl1_attachment_constraints = &[
            &[
                constants::DEPTH_COMPONENT16,
                constants::DEPTH_COMPONENT24,
                constants::DEPTH_COMPONENT32F,
                constants::DEPTH24_STENCIL8,
                constants::DEPTH32F_STENCIL8,
            ][..],
            &[
                constants::STENCIL_INDEX8,
                constants::DEPTH24_STENCIL8,
                constants::DEPTH32F_STENCIL8,
            ][..],
            &[constants::DEPTH_STENCIL][..],
        ];
        let webgl2_attachment_constraints = &[
            &[constants::DEPTH_STENCIL][..],
            &[constants::DEPTH_STENCIL][..],
            &[][..],
        ];
        let empty_attachment_constrains = &[&[][..], &[][..], &[][..]];
        let extra_attachment_constraints = match self.webgl_version {
            WebGLVersion::WebGL1 => empty_attachment_constrains,
            WebGLVersion::WebGL2 => webgl2_attachment_constraints,
        };
        let attachment_constraints = webgl1_attachment_constraints
            .iter()
            .zip(extra_attachment_constraints.iter())
            .map(|(a, b)| a.iter().chain(b.iter()));

        for (attachment, constraints) in attachments.iter().zip(attachment_constraints) {
            if let Err(errnum) =
                self.check_attachment_constraints(attachment, constraints, &mut fb_size)
            {
                return self.status.set(errnum);
            }
        }

        let webgl1_color_constraints = &[
            constants::RGB,
            constants::RGB565,
            constants::RGB5_A1,
            constants::RGBA,
            constants::RGBA4,
        ][..];
        // The color-renderable formats of OpenGL ES 3.0.6 table 3.13.
        let webgl2_color_constraints = &[
            constants::R8,
            constants::R8I,
            constants::R8UI,
            constants::R16I,
            constants::R16UI,
            constants::R32I,
            constants::R32UI,
            constants::RG8,
            constants::RG8I,
            constants::RG8UI,
            constants::RG16I,
            constants::RG16UI,
            constants::RG32I,
            constants::RG32UI,
            constants::RGB8,
            constants::RGBA8,
            constants::SRGB8_ALPHA8,
            constants::RGB10_A2,
            constants::RGB10_A2UI,
            constants::RGBA8I,
            constants::RGBA8UI,
            constants::RGBA16I,
            constants::RGBA16UI,
            constants::RGBA32I,
            constants::RGBA32UI,
        ][..];
        let empty_color_constrains = &[][..];
        let extra_color_constraints = match self.webgl_version {
            WebGLVersion::WebGL1 => empty_color_constrains,
            WebGLVersion::WebGL2 => webgl2_color_constraints,
        };
        let float_color_constraints = self
            .upcast()
            .context()
            .map_or(empty_color_constrains, |context| {
                context.extension_manager().color_buffer_float_formats()
            });
        let color_constraints = webgl1_color_constraints
            .iter()
            .chain(extra_color_constraints.iter())
            .chain(float_color_constraints.iter());

        let has_c = self.colors.iter().any(|att| att.borrow().is_some());
        for attachment in self.colors.iter() {
            let attachment = attachment.borrow();
            let constraints = color_constraints.clone();
            if let Err(errnum) =
                self.check_attachment_constraints(&attachment, constraints, &mut fb_size)
            {
                return self.status.set(errnum);
            }
        }

        self.size.set(fb_size);

        if has_c || has_z || has_zs || has_s {
            if self.size.get().is_some_and(|(w, h)| w != 0 && h != 0) {
                self.status.set(constants::FRAMEBUFFER_COMPLETE);
            } else {
                self.status
                    .set(constants::FRAMEBUFFER_INCOMPLETE_ATTACHMENT);
            }
        } else {
            self.status
                .set(constants::FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT);
        }
    }

    pub(crate) fn check_status(&self) -> u32 {
        // For opaque framebuffers, check to see if the XR session is currently processing an rAF
        // https://immersive-web.github.io/webxr/#opaque-framebuffer
        #[cfg(feature = "webxr")]
        if let Some(xr_session) = self.xr_session.get() {
            return if xr_session.is_outside_raf() {
                constants::FRAMEBUFFER_UNSUPPORTED
            } else {
                constants::FRAMEBUFFER_COMPLETE
            };
        }

        self.status.get()
        // TODO: if a framebuffer has an attachment which is invalid due to
        // being outside a webxr rAF, should this make the framebuffer incomplete?
        // https://github.com/immersive-web/layers/issues/196
    }

    pub(crate) fn has_color_attachment(&self) -> bool {
        self.colors
            .iter()
            .any(|attachment| attachment.borrow().is_some())
    }

    pub(crate) fn check_status_for_rendering(&self) -> CompleteForRendering {
        // GL clears nothing in a framebuffer that is not complete, so the status must be right
        // before a renderbuffer counts as cleared.
        let needs_initialization = self.needs_initialization();
        if needs_initialization {
            self.refresh_status();
        }

        let result = self.check_status();
        if result != constants::FRAMEBUFFER_COMPLETE {
            return CompleteForRendering::Incomplete;
        }

        // XR framebuffers are complete inside an rAF
        // https://github.com/immersive-web/webxr/issues/854
        #[cfg(feature = "webxr")]
        if self.xr_session.get().is_some() {
            return CompleteForRendering::Complete;
        }

        if needs_initialization {
            // Only what was never written is cleared: the other attachments keep their pixels.
            let colors: Vec<u32> = (0..)
                .zip(&self.colors)
                .filter(|(_, slot)| slot_needs_initialization(slot, constants::COLOR_BUFFER_BIT))
                .map(|(index, _)| index)
                .collect();
            let depth_stencil = self
                .depth_stencil_slots()
                .into_iter()
                .filter(|(slot, parts)| slot_needs_initialization(slot, *parts))
                .fold(0, |bits, (_, parts)| bits | parts);

            let is_cleared = self
                .upcast()
                .context()
                .is_some_and(|context| context.initialize_framebuffer(&colors, depth_stencil));
            // What was not cleared still holds what was in the memory before, so nothing may read
            // it, and the next command tries again.
            if !is_cleared {
                return CompleteForRendering::Incomplete;
            }

            for (slot, parts) in self.depth_stencil_slots() {
                if let Some(ref att) = *slot.borrow() {
                    att.mark_initialized(parts);
                }
            }
            for slot in &self.colors {
                if let Some(ref att) = *slot.borrow() {
                    att.mark_initialized(constants::COLOR_BUFFER_BIT);
                }
            }
        }

        // TODO: if a framebuffer has an attachment which is invalid due to
        // being outside a webxr rAF, should this make the framebuffer incomplete?
        // https://github.com/immersive-web/layers/issues/196

        CompleteForRendering::Complete
    }

    /// Clears the uninitialized attachments of this framebuffer, which is bound for reading only.
    /// Clearing requires a draw binding, so the `draw_framebuffer` binding is restored afterwards.
    /// If they could not be cleared, the framebuffer must not be read.
    pub(crate) fn initialize_for_reading(
        &self,
        draw_framebuffer: Option<&WebGLFramebuffer>,
    ) -> CompleteForRendering {
        if !self.needs_initialization() {
            return CompleteForRendering::Complete;
        }
        let bind_draw = |request| {
            self.upcast().send_command(WebGLCommand::BindFramebuffer(
                constants::DRAW_FRAMEBUFFER,
                request,
            ))
        };
        bind_draw(WebGLFramebufferBindingRequest::Explicit(self.id()));
        let result = self.check_status_for_rendering();
        bind_draw(
            draw_framebuffer.map_or(WebGLFramebufferBindingRequest::Default, |fb| {
                WebGLFramebufferBindingRequest::Explicit(fb.id())
            }),
        );
        result
    }

    /// Attach `rb`. `fb_target` is where this framebuffer is bound and GL shall look for it: in
    /// WebGL 2 the target of the last binding may hold another framebuffer by now.
    pub(crate) fn renderbuffer(
        &self,
        fb_target: u32,
        attachment: u32,
        rb: Option<&WebGLRenderbuffer>,
    ) -> WebGLResult<()> {
        // Opaque framebuffers cannot have their attachments changed
        // https://immersive-web.github.io/webxr/#opaque-framebuffer
        self.validate_transparent()?;

        let binding = self
            .attachment_binding(attachment)
            .ok_or(WebGLError::InvalidEnum)?;

        let rb_id = match rb {
            Some(rb) => {
                // GL may have given the name of a deleted one to another renderbuffer.
                if !rb.ever_bound() || rb.is_deleted() {
                    return Err(WebGLError::InvalidOperation);
                }
                *binding.borrow_mut() =
                    Some(WebGLFramebufferAttachment::Renderbuffer(Dom::from_ref(rb)));
                self.mirror_alias(binding, attachment);
                rb.attach_to_framebuffer(self);
                Some(rb.id())
            },

            _ => None,
        };

        self.upcast()
            .send_command(WebGLCommand::FramebufferRenderbuffer(
                fb_target,
                attachment,
                constants::RENDERBUFFER,
                rb_id,
            ));

        if rb.is_none() {
            self.detach_binding(binding, attachment)?;
        }

        self.update_status();
        Ok(())
    }

    fn detach_binding(
        &self,
        binding: &DomRefCell<Option<WebGLFramebufferAttachment>>,
        attachment: u32,
    ) -> WebGLResult<()> {
        // Opaque framebuffers cannot have their attachments changed
        // https://immersive-web.github.io/webxr/#opaque-framebuffer
        self.validate_transparent()?;

        for slot in std::iter::once(binding).chain(self.aliased_binding(attachment)) {
            if let Some(att) = &*slot.borrow() {
                att.detach();
            }
            *slot.borrow_mut() = None;
        }
        if INTERESTING_ATTACHMENT_POINTS.contains(&attachment) {
            self.reattach_depth_stencil()?;
        }
        Ok(())
    }

    fn attachment_binding(
        &self,
        attachment: u32,
    ) -> Option<&DomRefCell<Option<WebGLFramebufferAttachment>>> {
        match attachment {
            constants::COLOR_ATTACHMENT0..=constants::COLOR_ATTACHMENT15 => {
                let idx = attachment - constants::COLOR_ATTACHMENT0;
                self.colors.get(idx as usize)
            },
            constants::DEPTH_ATTACHMENT => Some(&self.depth),
            constants::STENCIL_ATTACHMENT => Some(&self.stencil),
            constants::DEPTH_STENCIL_ATTACHMENT => match self.webgl_version {
                WebGLVersion::WebGL1 => Some(&self.depthstencil),
                WebGLVersion::WebGL2 => Some(&self.depth),
            },
            _ => None,
        }
    }

    /// Returns the stencil slot for WebGL 2's `DEPTH_STENCIL_ATTACHMENT`, which aliases
    /// `DEPTH_ATTACHMENT` + `STENCIL_ATTACHMENT`, and `None` for any other attachment.
    fn aliased_binding(
        &self,
        attachment: u32,
    ) -> Option<&DomRefCell<Option<WebGLFramebufferAttachment>>> {
        (self.webgl_version == WebGLVersion::WebGL2 &&
            attachment == constants::DEPTH_STENCIL_ATTACHMENT)
            .then_some(&self.stencil)
    }

    fn mirror_alias(
        &self,
        binding: &DomRefCell<Option<WebGLFramebufferAttachment>>,
        attachment: u32,
    ) {
        if let Some(alias) = self.aliased_binding(attachment) {
            *alias.borrow_mut() = binding.borrow().clone();
        }
    }

    /// Take the deleted images out of the attachment points for depth and stencil, here and in GL.
    /// They cannot be attached again: GL may have given their names to new objects.
    fn drop_deleted_depth_stencil(&self) {
        let mut dropped = false;
        for (slot, attachment_point) in [
            (&self.depth, constants::DEPTH_ATTACHMENT),
            (&self.stencil, constants::STENCIL_ATTACHMENT),
            (&self.depthstencil, constants::DEPTH_STENCIL_ATTACHMENT),
        ] {
            match &*slot.borrow() {
                Some(attachment) if attachment.is_deleted() => attachment.detach(),
                _ => continue,
            }
            *slot.borrow_mut() = None;
            // Without a renderbuffer it empties the point, also of a texture.
            self.upcast()
                .send_command(WebGLCommand::FramebufferRenderbuffer(
                    self.target.get().unwrap(),
                    attachment_point,
                    constants::RENDERBUFFER,
                    None,
                ));
            dropped = true;
        }
        if dropped {
            self.update_status();
        }
    }

    fn reattach_depth_stencil(&self) -> WebGLResult<()> {
        // Opaque framebuffers cannot have their attachments changed
        // https://immersive-web.github.io/webxr/#opaque-framebuffer
        self.validate_transparent()?;

        // WebGL 2 attachment points match GL's, so there is nothing to restore.
        if self.webgl_version == WebGLVersion::WebGL2 {
            return Ok(());
        }

        // First, because it can empty GL's points of what is attached again below.
        self.drop_deleted_depth_stencil();

        let reattach = |attachment: &WebGLFramebufferAttachment, attachment_point| {
            let webgl_object = self.upcast();
            match *attachment {
                WebGLFramebufferAttachment::Renderbuffer(ref rb) => {
                    rb.attach_to_framebuffer(self);
                    webgl_object.send_command(WebGLCommand::FramebufferRenderbuffer(
                        self.target.get().unwrap(),
                        attachment_point,
                        constants::RENDERBUFFER,
                        Some(rb.id()),
                    ));
                },
                WebGLFramebufferAttachment::Texture {
                    ref texture,
                    level,
                    target,
                    ..
                } => {
                    texture.attach_to_framebuffer(self);
                    webgl_object.send_command(WebGLCommand::FramebufferTexture2D(
                        self.target.get().unwrap(),
                        attachment_point,
                        // The side of a cube map, which the texture itself does not know.
                        target,
                        Some(texture.id()),
                        level,
                    ));
                },
            }
        };

        // Since the DEPTH_STENCIL attachment causes both the DEPTH and STENCIL
        // attachments to be overwritten, we need to ensure that we reattach
        // the DEPTH and STENCIL attachments when any of those attachments
        // is cleared.
        if let Some(ref depth) = *self.depth.borrow() {
            reattach(depth, constants::DEPTH_ATTACHMENT);
        }
        if let Some(ref stencil) = *self.stencil.borrow() {
            reattach(stencil, constants::STENCIL_ATTACHMENT);
        }
        if let Some(ref depth_stencil) = *self.depthstencil.borrow() {
            reattach(depth_stencil, constants::DEPTH_STENCIL_ATTACHMENT);
        }
        Ok(())
    }

    /// Whether the image that is read is this one of `texture`. A layer of a texture has a
    /// `target` that no copy into a 2D image or a side of a cube map can have.
    pub(crate) fn reads_from(
        &self,
        texture: &WebGLTexture,
        target: TexImageTarget,
        level: u32,
    ) -> bool {
        let Some(binding) = self.attachment_binding(self.read_buffer()) else {
            return false;
        };
        match &*binding.borrow() {
            Some(WebGLFramebufferAttachment::Texture {
                texture: read_texture,
                level: read_level,
                target: read_target,
                ..
            }) => {
                // Not by id: GL gives the name of a deleted texture to a new one, also while a
                // framebuffer still holds the deleted one.
                *read_texture == texture &&
                    *read_level as u32 == level &&
                    *read_target == target.as_gl_constant()
            },
            _ => false,
        }
    }

    pub(crate) fn attachment(&self, attachment: u32) -> Option<WebGLFramebufferAttachmentRoot> {
        let binding = self.attachment_binding(attachment)?;
        binding
            .borrow()
            .as_ref()
            .map(WebGLFramebufferAttachment::root)
    }

    /// Returns the effective internal format of the image bound to `attachment`: the sized
    /// format it was created with, or the sized format corresponding to its unsized format
    /// and type; `None` if no image is bound or script does not track its format.
    pub(crate) fn attachment_effective_format(&self, attachment: u32) -> Option<TexFormat> {
        match self.attachment_binding(attachment)?.borrow().as_ref()? {
            WebGLFramebufferAttachment::Renderbuffer(rb) => {
                TexFormat::from_gl_constant(rb.internal_format())
            },
            WebGLFramebufferAttachment::Texture {
                texture,
                level,
                target,
                ..
            } => {
                let info = attached_image_info(texture, *level, *target)?;
                Some(match info.data_type() {
                    Some(data_type) => info.internal_format().effective_internal_format(data_type),
                    None => info.internal_format(),
                })
            },
        }
    }

    /// Attach an image of `texture`; for `fb_target` see [`Self::renderbuffer`].
    pub(crate) fn texture2d(
        &self,
        fb_target: u32,
        attachment: u32,
        textarget: u32,
        texture: Option<&WebGLTexture>,
        level: i32,
    ) -> WebGLResult<()> {
        // Opaque framebuffers cannot have their attachments changed
        // https://immersive-web.github.io/webxr/#opaque-framebuffer
        self.validate_transparent()?;
        if let Some(texture) = texture {
            // GL may have given the name of a deleted one to another texture.
            if texture.is_deleted() {
                return Err(WebGLError::InvalidOperation);
            }

            //     "If texture is not zero, then texture must either
            //      name an existing texture object with an target of
            //      textarget, or texture must name an existing cube
            //      map texture and textarget must be one of:
            //      TEXTURE_CUBE_MAP_POSITIVE_X,
            //      TEXTURE_CUBE_MAP_POSITIVE_Y,
            //      TEXTURE_CUBE_MAP_POSITIVE_Z,
            //      TEXTURE_CUBE_MAP_NEGATIVE_X,
            //      TEXTURE_CUBE_MAP_NEGATIVE_Y, or
            //      TEXTURE_CUBE_MAP_NEGATIVE_Z. Otherwise,
            //      INVALID_OPERATION is generated."
            let is_cube = match textarget {
                constants::TEXTURE_2D => false,

                constants::TEXTURE_CUBE_MAP_POSITIVE_X => true,
                constants::TEXTURE_CUBE_MAP_POSITIVE_Y => true,
                constants::TEXTURE_CUBE_MAP_POSITIVE_Z => true,
                constants::TEXTURE_CUBE_MAP_NEGATIVE_X => true,
                constants::TEXTURE_CUBE_MAP_NEGATIVE_Y => true,
                constants::TEXTURE_CUBE_MAP_NEGATIVE_Z => true,

                _ => return Err(WebGLError::InvalidEnum),
            };

            match texture.target() {
                Some(constants::TEXTURE_CUBE_MAP) if is_cube => {},
                Some(constants::TEXTURE_2D) if !is_cube => {},
                _ => return Err(WebGLError::InvalidOperation),
            }

            let Some(context) = self.upcast().context() else {
                return Err(WebGLError::ContextLost);
            };
            let max_tex_size = if is_cube {
                context.limits().max_cube_map_tex_size
            } else {
                context.limits().max_tex_size
            };
            if level < 0 || level as u32 > max_tex_size.ilog2() {
                return Err(WebGLError::InvalidValue);
            }
        }
        self.texture2d_even_if_opaque(fb_target, attachment, textarget, texture, level)
    }

    pub(crate) fn texture2d_even_if_opaque(
        &self,
        fb_target: u32,
        attachment: u32,
        textarget: u32,
        texture: Option<&WebGLTexture>,
        level: i32,
    ) -> WebGLResult<()> {
        let binding = self
            .attachment_binding(attachment)
            .ok_or(WebGLError::InvalidEnum)?;

        let tex_id = match texture {
            // Note, from the GLES 2.0.25 spec, page 113:
            //      "If texture is zero, then textarget and level are ignored."
            Some(texture) => {
                *binding.borrow_mut() = Some(WebGLFramebufferAttachment::Texture {
                    texture: Dom::from_ref(texture),
                    level,
                    target: textarget,
                    layer: None,
                });
                self.mirror_alias(binding, attachment);
                texture.attach_to_framebuffer(self);

                Some(texture.id())
            },

            _ => None,
        };

        self.upcast()
            .send_command(WebGLCommand::FramebufferTexture2D(
                fb_target, attachment, textarget, tex_id, level,
            ));

        if texture.is_none() {
            self.detach_binding(binding, attachment)?;
        }

        self.update_status();
        Ok(())
    }

    /// Attach a layer of `texture`; for `fb_target` see [`Self::renderbuffer`].
    pub(crate) fn texture_layer(
        &self,
        fb_target: u32,
        attachment: u32,
        texture: Option<&WebGLTexture>,
        level: i32,
        layer: i32,
    ) -> WebGLResult<()> {
        // Opaque framebuffers cannot have their attachments changed
        // https://immersive-web.github.io/webxr/#opaque-framebuffer
        self.validate_transparent()?;

        let binding = self
            .attachment_binding(attachment)
            .ok_or(WebGLError::InvalidEnum)?;

        let Some(context) = self.upcast().context() else {
            return Err(WebGLError::ContextLost);
        };

        let tex_id = match texture {
            Some(texture) => {
                // See `texture2d`.
                if texture.is_deleted() {
                    return Err(WebGLError::InvalidOperation);
                }

                let (target, max_level, max_layer) = match texture.target() {
                    Some(target @ constants::TEXTURE_3D) => (
                        target,
                        context.limits().max_3d_texture_size.ilog2(),
                        context.limits().max_3d_texture_size - 1,
                    ),
                    Some(target @ constants::TEXTURE_2D_ARRAY) => (
                        target,
                        context.limits().max_tex_size.ilog2(),
                        context.limits().max_array_texture_layers - 1,
                    ),
                    _ => return Err(WebGLError::InvalidOperation),
                };

                if level < 0 || level as u32 > max_level {
                    return Err(WebGLError::InvalidValue);
                }
                if layer < 0 || layer as u32 > max_layer {
                    return Err(WebGLError::InvalidValue);
                }

                *binding.borrow_mut() = Some(WebGLFramebufferAttachment::Texture {
                    texture: Dom::from_ref(texture),
                    level,
                    target,
                    layer: Some(layer),
                });
                self.mirror_alias(binding, attachment);
                texture.attach_to_framebuffer(self);

                Some(texture.id())
            },
            _ => None,
        };

        context.send_command(WebGLCommand::FramebufferTextureLayer(
            fb_target, attachment, tex_id, level, layer,
        ));

        if texture.is_none() {
            self.detach_binding(binding, attachment)?;
        }

        self.update_status();
        Ok(())
    }

    /// Call `closure` for each attachment point that holds `rb`: this object, not another one with
    /// its id ([`WebGLFramebufferAttachment::is_same_image`]).
    fn with_matching_renderbuffers<F>(&self, rb: &WebGLRenderbuffer, mut closure: F)
    where
        F: FnMut(&DomRefCell<Option<WebGLFramebufferAttachment>>, u32),
    {
        let attachments = [
            (&self.depth, constants::DEPTH_ATTACHMENT),
            (&self.stencil, constants::STENCIL_ATTACHMENT),
            (&self.depthstencil, constants::DEPTH_STENCIL_ATTACHMENT),
        ];

        fn holds(
            attachment: &DomRefCell<Option<WebGLFramebufferAttachment>>,
            target: &WebGLRenderbuffer,
        ) -> bool {
            match *attachment.borrow() {
                Some(WebGLFramebufferAttachment::Renderbuffer(ref att_rb)) => *att_rb == target,
                _ => false,
            }
        }

        for (attachment, name) in &attachments {
            if holds(attachment, rb) {
                closure(attachment, *name);
            }
        }

        for (idx, attachment) in self.colors.iter().enumerate() {
            if holds(attachment, rb) {
                let name = constants::COLOR_ATTACHMENT0 + idx as u32;
                closure(attachment, name);
            }
        }
    }

    /// Call `closure` for each attachment point that holds an image of `texture`: of this object,
    /// not of another one with its id ([`WebGLFramebufferAttachment::is_same_image`]).
    fn with_matching_textures<F>(&self, texture: &WebGLTexture, mut closure: F)
    where
        F: FnMut(&DomRefCell<Option<WebGLFramebufferAttachment>>, u32),
    {
        let attachments = [
            (&self.depth, constants::DEPTH_ATTACHMENT),
            (&self.stencil, constants::STENCIL_ATTACHMENT),
            (&self.depthstencil, constants::DEPTH_STENCIL_ATTACHMENT),
        ];

        fn holds(
            attachment: &DomRefCell<Option<WebGLFramebufferAttachment>>,
            target: &WebGLTexture,
        ) -> bool {
            matches!(*attachment.borrow(), Some(WebGLFramebufferAttachment::Texture {
                                     texture: ref att_texture,
                                     ..
                                }) if *att_texture == target)
        }

        for (attachment, name) in &attachments {
            if holds(attachment, texture) {
                closure(attachment, *name);
            }
        }

        for (idx, attachment) in self.colors.iter().enumerate() {
            if holds(attachment, texture) {
                let name = constants::COLOR_ATTACHMENT0 + idx as u32;
                closure(attachment, name);
            }
        }
    }

    pub(crate) fn detach_renderbuffer(&self, rb: &WebGLRenderbuffer) -> WebGLResult<()> {
        // Opaque framebuffers cannot have their attachments changed
        // https://immersive-web.github.io/webxr/#opaque-framebuffer
        self.validate_transparent()?;

        let mut depth_or_stencil_updated = false;
        self.with_matching_renderbuffers(rb, |att, name| {
            depth_or_stencil_updated |= INTERESTING_ATTACHMENT_POINTS.contains(&name);
            if let Some(att) = &*att.borrow() {
                att.detach();
            }
            *att.borrow_mut() = None;
            self.update_status();
        });

        if depth_or_stencil_updated {
            self.reattach_depth_stencil()?;
        }
        Ok(())
    }

    pub(crate) fn detach_texture(&self, texture: &WebGLTexture) -> WebGLResult<()> {
        // Opaque framebuffers cannot have their attachments changed
        // https://immersive-web.github.io/webxr/#opaque-framebuffer
        self.validate_transparent()?;

        let mut depth_or_stencil_updated = false;
        self.with_matching_textures(texture, |att, name| {
            depth_or_stencil_updated |= INTERESTING_ATTACHMENT_POINTS.contains(&name);
            if let Some(att) = &*att.borrow() {
                att.detach();
            }
            *att.borrow_mut() = None;
            self.update_status();
        });

        if depth_or_stencil_updated {
            self.reattach_depth_stencil()?;
        }
        Ok(())
    }

    pub(crate) fn invalidate_renderbuffer(&self, rb: &WebGLRenderbuffer) {
        self.with_matching_renderbuffers(rb, |_att, _| {
            self.update_status();
        });
    }

    pub(crate) fn invalidate_texture(&self, texture: &WebGLTexture) {
        self.with_matching_textures(texture, |_att, _name| {
            self.update_status();
        });
    }

    pub(crate) fn set_read_buffer(&self, buffer: u32) -> WebGLResult<()> {
        let Some(context) = self.upcast().context() else {
            return Err(WebGLError::ContextLost);
        };

        match buffer {
            constants::NONE => {},
            _ if context.valid_color_attachment_enum(buffer) => {},
            _ => return Err(WebGLError::InvalidOperation),
        };

        self.color_read_buffer.set(buffer);
        context.send_command(WebGLCommand::ReadBuffer(buffer));
        Ok(())
    }

    pub(crate) fn set_draw_buffers(&self, buffers: Vec<u32>) -> WebGLResult<()> {
        let Some(context) = self.upcast().context() else {
            return Err(WebGLError::ContextLost);
        };

        if buffers.len() > context.limits().max_draw_buffers as usize {
            return Err(WebGLError::InvalidValue);
        }

        let enums_valid = buffers
            .iter()
            .all(|&val| val == constants::NONE || context.valid_color_attachment_enum(val));
        if !enums_valid {
            return Err(WebGLError::InvalidEnum);
        }

        let values_valid = buffers.iter().enumerate().all(|(i, &val)| {
            val == constants::NONE || val == (constants::COLOR_ATTACHMENT0 + i as u32)
        });
        if !values_valid {
            return Err(WebGLError::InvalidOperation);
        }

        self.color_draw_buffers.borrow_mut().clone_from(&buffers);
        context.send_command(WebGLCommand::DrawBuffers(buffers));
        Ok(())
    }

    pub(crate) fn read_buffer(&self) -> u32 {
        self.color_read_buffer.get()
    }

    pub(crate) fn draw_buffer_i(&self, index: usize) -> u32 {
        let buffers = &*self.color_draw_buffers.borrow();
        *buffers.get(index).unwrap_or(&constants::NONE)
    }

    pub(crate) fn target(&self) -> Option<u32> {
        self.target.get()
    }
}

/// Whether the image at an attachment point has one of these parts, which are bits of `clear`,
/// that was never written.
fn slot_needs_initialization(
    slot: &DomRefCell<Option<WebGLFramebufferAttachment>>,
    parts: u32,
) -> bool {
    slot.borrow()
        .as_ref()
        .is_some_and(|attachment| attachment.needs_initialization(parts))
}

/// What the script knows of the image that is attached. `target` can be a side of a cube map, and
/// each side has a size and a format of its own. A target that is not WebGL's (WebXR has one on
/// macOS) has a single image.
fn attached_image_info(texture: &WebGLTexture, level: i32, target: u32) -> Option<ImageInfo> {
    match TexImageTarget::from_gl_constant(target) {
        Some(target) => texture.image_info_for_target(&target, level as u32),
        None => texture.image_info_at_face(0, level as u32),
    }
}

static INTERESTING_ATTACHMENT_POINTS: &[u32] = &[
    constants::DEPTH_ATTACHMENT,
    constants::STENCIL_ATTACHMENT,
    constants::DEPTH_STENCIL_ATTACHMENT,
];
