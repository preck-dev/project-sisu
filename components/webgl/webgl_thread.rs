/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */
#![expect(unsafe_code)]
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use std::{slice, thread};

use byteorder::{ByteOrder, NativeEndian, WriteBytesExt};
use euclid::default::{Box2D, Point2D, Size2D};
use glow::{
    self as gl, ActiveTransformFeedback, CompressedPixelUnpackData, Context as Gl, HasContext,
    NativeFence, NativeFramebuffer, NativeTexture, NativeTransformFeedback, NativeUniformLocation,
    PixelUnpackData, ShaderPrecisionFormat,
};
use half::f16;
use itertools::Itertools;
use log::{debug, error, trace, warn};
use paint_api::{
    CrossProcessPaintApi, PainterSurfmanDetailsMap, SerializableImageData,
    WebRenderExternalImageIdManager, WebRenderImageHandlerType,
};
use parking_lot::RwLock;
use pixels::{self, PixelFormat, SnapshotAlphaMode, unmultiply_inplace};
use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::Epoch;
use servo_base::generic_channel::{
    GenericReceiver, GenericSender, GenericSharedMemory, RoutedReceiver,
    RoutedReceiverReceiveResult,
};
use servo_base::gpu_name::{CoarseGpuName, coarse_gpu_name};
use servo_base::id::{PainterId, WebViewId};
use servo_canvas_traits::webgl;
#[cfg(feature = "webxr")]
use servo_canvas_traits::webgl::WebXRCommand;
use servo_canvas_traits::webgl::{
    ActiveAttribInfo, ActiveUniformBlockInfo, ActiveUniformInfo, AlphaTreatment,
    GLContextAttributes, GLLimits, GlType, InternalFormatIntVec, MAX_CLIENT_WAIT_TIMEOUT_WEBGL,
    ProgramLinkInfo, ShaderExtensions, TexDataType, TexFormat, WebGLChan, WebGLCommand,
    WebGLCommandBacktrace, WebGLContextId, WebGLCreateContextResult,
    WebGLFramebufferBindingRequest, WebGLFramebufferId, WebGLMsg, WebGLMsgSender, WebGLProgramId,
    WebGLQueryId, WebGLRenderbufferId, WebGLSLVersion, WebGLSamplerId, WebGLShaderId, WebGLSyncId,
    WebGLTextureId, WebGLVersion, WebGLVertexArrayId, YAxisTreatment, bytes_per_pixel,
    tex_upload_len,
};
use surfman::chains::{PreserveBuffer, SwapChains, SwapChainsAPI};
use surfman::{
    self, Context, ContextAttributeFlags, ContextAttributes, Device, GLVersion, SurfaceAccess,
    SurfaceInfo, SurfaceType,
};
use webrender_api::units::DeviceIntSize;
use webrender_api::{
    ExternalImageData, ExternalImageId, ExternalImageType, ImageBufferKind, ImageDescriptor,
    ImageDescriptorFlags, ImageFormat, ImageKey,
};

use crate::draws::{DrawState, SetRestartIndex, Vertices, succeeds};
use crate::preserved_drawing::{HeldDrawing, with_surface_color};
use crate::shaders::Shaders;
use crate::waiting::{GoesOn, Queue, Translated, Waiting};
use crate::webgl_limits::GLLimitsDetect;
#[cfg(feature = "webxr")]
use crate::webxr::{WebXRBridge, WebXRBridgeInit};

#[cfg(all(test, target_os = "linux"))]
mod waiting_tests;

type GLint = i32;

fn native_uniform_location(location: i32) -> Option<NativeUniformLocation> {
    location.try_into().ok().map(NativeUniformLocation)
}

/// A map which tracks whether a given WebGL context is "busy" ie whether WebRender has
/// currently taken a surface from its [`SwapChain`] for rendering purposes. Contexts will
/// only be deleted once no WebRender instance is using it for rendering. This ensures
/// that all Surfman `Surface`s can be released properly on the [`WebGLThread`].
pub type WebGLContextBusyMap = Arc<RwLock<HashMap<WebGLContextId, usize>>>;

pub(crate) struct GLContextData {
    pub(crate) ctx: Context,
    pub(crate) gl: Rc<glow::Context>,
    device: Rc<Device>,
    state: GLState,
    attributes: GLContextAttributes,
    /// Where the drawing is over a swap, if `preserveDrawingBuffer` was asked for.
    held_drawing: Option<HeldDrawing>,
    /// The context should be removed, but the [`WebGLThread`] is currently waiting on
    /// WebRender to finish rendering to the context in order to delete it.
    marked_for_deletion: bool,
    webview_id: WebViewId,
    /// `None` where the context was not asked to report resets.
    reset_status: Option<ResetStatus>,
    /// When the reset status was last read. `None`: read it at the next use.
    status_read: Cell<Option<Instant>>,
    /// When this GL context was made, which tells one reset from the next.
    made: Instant,
}

/// The syncs of one context, by numbers that this thread hands out. GL's own name of a sync is a
/// pointer: a content process is never told it, and a number that it sends reaches the driver only
/// as the sync that it stands for here (docs/design/process-broker/858-two-waits-of-webgl.md).
#[derive(Debug, Default)]
struct Syncs {
    fences: FxHashMap<WebGLSyncId, NativeFence>,
    /// The last number that was handed out. None is used twice.
    last: u64,
}

impl Syncs {
    /// The number of a new sync.
    fn add(&mut self, fence: NativeFence) -> WebGLSyncId {
        self.last += 1;
        let id = WebGLSyncId::maybe_new(self.last).expect("counted from 1");
        self.fences.insert(id, fence);
        id
    }

    fn get(&self, id: WebGLSyncId) -> Option<NativeFence> {
        self.fences.get(&id).copied()
    }

    fn remove(&mut self, id: WebGLSyncId) -> Option<NativeFence> {
        self.fences.remove(&id)
    }
}

/// The stack of the WebGL thread. ANGLE calls itself for the parts of a shader, and the script's
/// thread translates each shader first. With SpiderMonkey that thread has the same stack
/// (`SCRIPT_STACK_SIZE`): a shader that is too deep for it must not get as far as this thread,
/// which every page shares. On Boa the script's thread has 64 MiB and so does not hold such a
/// shader back; ANGLE refused or took every deep shader tried with 8 MiB (19 kinds, up to 90,000
/// levels).
const STACK_SIZE: usize = 8 * 1024 * 1024;

/// How long the thread fills new textures of one context with zeros, at most, before the context
/// has to wait ([`FillingBudget`]). The thread is every page's, and draws for none of them
/// meanwhile. A texture that takes longer is not filled, and so not used.
const MOST_FILLING_TIME: Duration = Duration::from_secs(1);

/// A context gets back one part in so many of the time that passes, for later textures.
const FILLING_SHARE: u32 = 4;

/// The time that a context has left for the filling of new textures. A page asks for a filling
/// with a few bytes, so many textures one after another would otherwise keep the thread busy as
/// long as the page likes.
#[derive(Debug)]
struct FillingBudget {
    left: Duration,
    /// Up to when the passing time has been given back.
    counted: Instant,
}

impl FillingBudget {
    /// For the tests: a budget that gets no time back.
    #[cfg(all(test, target_os = "linux"))]
    fn fixed(left: Duration) -> FillingBudget {
        FillingBudget {
            left,
            counted: Instant::now() + Duration::from_secs(3600),
        }
    }

    fn new(now: Instant) -> FillingBudget {
        FillingBudget {
            left: MOST_FILLING_TIME,
            counted: now,
        }
    }

    /// How long the next texture may take.
    fn left(&mut self, now: Instant) -> Duration {
        let passed = now.saturating_duration_since(self.counted);
        self.left = (self.left + passed / FILLING_SHARE).min(MOST_FILLING_TIME);
        self.counted = self.counted.max(now);
        self.left
    }

    /// The filling of a texture took so long, whether it was filled or not.
    fn spend(&mut self, time: Duration) {
        self.left = self.left.saturating_sub(time);
    }
}

/// How the data of a texture is laid out that is uploaded to fill it.
#[derive(Clone, Copy, Debug)]
struct TexelLayout {
    /// The format that GL is called with.
    format: u32,
    /// The type that GL is called with. A compressed format has none.
    data_type: Option<u32>,
    /// A block has so many texels on each side: 1 if the format is not compressed.
    side: u32,
    /// The bytes of a block.
    bytes: usize,
}

impl TexelLayout {
    /// `None` for a format that has no upload in parts, and so cannot be filled.
    fn of(internal_format: TexFormat) -> Option<TexelLayout> {
        if internal_format.is_compressed() {
            return Some(TexelLayout {
                format: internal_format.as_gl_constant(),
                data_type: None,
                side: 4,
                bytes: internal_format.compressed_block_bytes()?,
            });
        }
        let data_type = *internal_format.compatible_data_types().first()?;
        let format = internal_format.to_unsized();
        Some(TexelLayout {
            format: format.as_gl_constant(),
            // The constant of `HalfFloat` is that of the extension of WebGL 1.
            data_type: Some(match data_type {
                TexDataType::HalfFloat => gl::HALF_FLOAT,
                _ => data_type.as_gl_constant(),
            }),
            side: 1,
            bytes: bytes_per_pixel(format, data_type) as usize,
        })
    }
}

/// Why a texture is not filled.
#[derive(Debug, PartialEq)]
enum FillError {
    /// It took longer than it may.
    TooLong,
    /// The driver reported this error.
    Driver(u32),
}

#[derive(Debug)]
pub struct GLState {
    /// A call that creates an object, and has no way to answer with none, gave none: the
    /// context is lost.
    driver_gave_nothing: bool,
    /// What the page may know of the card. Kept from when the context was made: after a reset
    /// `glGetString` gives null, and glow panics on that.
    gpu_name: CoarseGpuName,
    webgl_version: WebGLVersion,
    _gl_version: GLVersion,
    requested_flags: ContextAttributeFlags,
    // This is the WebGL view of the color mask
    // The GL view may be different: if the GL context supports alpha
    // but the WebGL context doesn't, then color_write_mask.3 might be true
    // but the GL color write mask is false.
    color_write_mask: [bool; 4],
    clear_color: (f32, f32, f32, f32),
    scissor_test_enabled: bool,
    // The WebGL view of the stencil write mask (see comment re `color_write_mask`)
    stencil_write_mask: (u32, u32),
    // Kept here rather than read back: glGetIntegerv cannot return a full GLuint.
    stencil_value_mask: (u32, u32),
    stencil_test_enabled: bool,
    stencil_clear_value: i32,
    // The WebGL view of the depth write mask (see comment re `color_write_mask`)
    depth_write_mask: bool,
    depth_test_enabled: bool,
    depth_clear_value: f64,
    // True when the default framebuffer is bound to DRAW_FRAMEBUFFER
    drawing_to_default_framebuffer: bool,
    syncs: Syncs,
    /// What a draw reads, to check it before GL sees it.
    draws: DrawState,
    /// The shaders, and what the thread translates them for.
    shaders: Shaders,
    /// The framebuffers of the page that have been bound, so that they can have attachments.
    framebuffers: FxHashSet<NativeFramebuffer>,
    /// Textures that could not be filled with zeros ([`WebGLImpl::withdraw_texture`]).
    withdrawn_textures: FxHashSet<NativeTexture>,
    /// The time that is left for the filling of new textures.
    filling: FillingBudget,
    /// For the tests: the first error that `WebGLImpl::apply` read, and so cleared, at its end.
    #[cfg(test)]
    first_error: Option<u32>,
}

impl GLState {
    /// The texture that a command names, or none if it must not be used.
    fn usable_texture(&self, id: Option<WebGLTextureId>) -> Option<NativeTexture> {
        id.map(WebGLTextureId::glow)
            .filter(|texture| !self.withdrawn_textures.contains(texture))
    }

    // Are we faking having no alpha / depth / stencil?
    fn fake_no_alpha(&self) -> bool {
        self.drawing_to_default_framebuffer &
            !self.requested_flags.contains(ContextAttributeFlags::ALPHA)
    }

    fn fake_no_depth(&self) -> bool {
        self.drawing_to_default_framebuffer &
            !self.requested_flags.contains(ContextAttributeFlags::DEPTH)
    }

    fn fake_no_stencil(&self) -> bool {
        self.drawing_to_default_framebuffer &
            !self
                .requested_flags
                .contains(ContextAttributeFlags::STENCIL)
    }

    // We maintain invariants between the GLState object and the GL state.
    fn restore_invariant(&self, gl: &Gl) {
        self.restore_clear_invariant(gl);
        self.restore_scissor_invariant(gl);
        self.restore_alpha_invariant(gl);
        self.restore_depth_invariant(gl);
        self.restore_stencil_invariant(gl);
    }

    fn restore_clear_invariant(&self, gl: &Gl) {
        let (r, g, b, a) = self.clear_color;
        unsafe {
            gl.clear_color(r, g, b, a);
            gl.clear_depth(self.depth_clear_value);
            gl.clear_stencil(self.stencil_clear_value);
        }
    }

    fn restore_scissor_invariant(&self, gl: &Gl) {
        if self.scissor_test_enabled {
            unsafe { gl.enable(gl::SCISSOR_TEST) };
        } else {
            unsafe { gl.disable(gl::SCISSOR_TEST) };
        }
    }

    fn restore_alpha_invariant(&self, gl: &Gl) {
        let [r, g, b, a] = self.color_write_mask;
        if self.fake_no_alpha() {
            unsafe { gl.color_mask(r, g, b, false) };
        } else {
            unsafe { gl.color_mask(r, g, b, a) };
        }
    }

    fn restore_depth_invariant(&self, gl: &Gl) {
        unsafe {
            if self.fake_no_depth() {
                gl.depth_mask(false);
                gl.disable(gl::DEPTH_TEST);
            } else {
                gl.depth_mask(self.depth_write_mask);
                if self.depth_test_enabled {
                    gl.enable(gl::DEPTH_TEST);
                } else {
                    gl.disable(gl::DEPTH_TEST);
                }
            }
        }
    }

    fn restore_stencil_invariant(&self, gl: &Gl) {
        unsafe {
            if self.fake_no_stencil() {
                gl.stencil_mask(0);
                gl.disable(gl::STENCIL_TEST);
            } else {
                let (f, b) = self.stencil_write_mask;
                gl.stencil_mask_separate(gl::FRONT, f);
                gl.stencil_mask_separate(gl::BACK, b);
                if self.stencil_test_enabled {
                    gl.enable(gl::STENCIL_TEST);
                } else {
                    gl.disable(gl::STENCIL_TEST);
                }
            }
        }
    }
}

impl Default for GLState {
    fn default() -> GLState {
        GLState {
            _gl_version: GLVersion { major: 1, minor: 0 },
            driver_gave_nothing: false,
            gpu_name: coarse_gpu_name("", ""),
            webgl_version: WebGLVersion::WebGL1,
            requested_flags: ContextAttributeFlags::empty(),
            color_write_mask: [true, true, true, true],
            clear_color: (0., 0., 0., 0.),
            scissor_test_enabled: false,
            // GL's initial stencil writemask is all ones.
            stencil_write_mask: (u32::MAX, u32::MAX),
            stencil_value_mask: (u32::MAX, u32::MAX),
            stencil_test_enabled: false,
            stencil_clear_value: 0,
            depth_write_mask: true,
            depth_test_enabled: false,
            depth_clear_value: 1.,
            syncs: Syncs::default(),
            draws: DrawState::default(),
            shaders: Shaders::default(),
            framebuffers: Default::default(),
            withdrawn_textures: Default::default(),
            filling: FillingBudget::new(Instant::now()),
            drawing_to_default_framebuffer: true,
            #[cfg(test)]
            first_error: None,
        }
    }
}

/// The steps of making a WebGL context that can fail once surfman has made its context.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SetUpStep {
    CreateSurface,
    BindSurface,
    MakeCurrent,
    CreateSwapChain,
    GetSwapChain,
    ResizeSwapChain,
    MakeCurrentAgain,
    SurfaceInfo,
}

/// The steps of a swap that can fail.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SwapStep {
    Swap,
    Clear,
}

/// Tells the pages of these contexts, each with the `WebView` of its page, that they are lost.
pub(crate) type TellOfLost = Box<dyn Fn(Vec<(WebViewId, u64)>) + Send>;

/// Makes the GL context of a WebGL context: on Linux one that is told of a reset of the
/// graphics device, where the driver can make it. Mesa's AMD driver ends the process when a
/// context that did not ask for that meets a reset, and this thread is in the first process
/// (#1416).
fn create_gl_context(
    device: &Device,
    version: GLVersion,
    flags: ContextAttributeFlags,
) -> Result<(Context, bool), String> {
    let create = |flags| {
        let descriptor = device
            .create_context_descriptor(&ContextAttributes { version, flags })
            .map_err(|err| format!("Failed to create context descriptor: {:?}", err))?;
        device
            .create_context(&descriptor, None)
            .map_err(|err| format!("Failed to create the GL context: {:?}", err))
    };
    if cfg!(any(target_os = "linux", target_os = "freebsd")) {
        match create(flags | ContextAttributeFlags::RESET_NOTIFICATION) {
            Ok(context) => return Ok((context, true)),
            // A driver that cannot report them draws as well without.
            Err(error) => warn!("No WebGL context that reports resets: {error}"),
        }
    }
    create(flags).map(|context| (context, false))
}

/// The signature of `glGetGraphicsResetStatus`.
type ResetStatus = unsafe extern "system" fn() -> u32;

/// `glGetGraphicsResetStatus` of a context that was asked to report resets.
fn reset_status_function(device: &Device, ctx: &Context, api_type: GlType) -> Option<ResetStatus> {
    let name = match api_type {
        GlType::Gl => "glGetGraphicsResetStatusARB",
        GlType::Gles => "glGetGraphicsResetStatusEXT",
    };
    let address = device.get_proc_address(ctx, name);
    if address.is_null() {
        warn!("No {name}: a reset of a WebGL context may go unnoticed");
        return None;
    }
    // SAFETY: the signature of `GL_ARB_robustness` and `GL_EXT_robustness`.
    Some(unsafe { std::mem::transmute::<*const std::ffi::c_void, ResetStatus>(address) })
}

/// How long a context that stays current goes on before its reset status is read again: the
/// driver may ask the kernel for it, which is too much for each command.
const RESET_STATUS_INTERVAL: Duration = Duration::from_millis(100);

/// More resets than this within [`RESETS_COUNTED_FOR`] and no context is made or restored any
/// more. The values are those of the painter's count of losses (docs/design/device-loss.md).
const MOST_RESETS: usize = 3;
const RESETS_COUNTED_FOR: Duration = Duration::from_secs(120);

/// `GL_CONTEXT_LOST`, what `glGetError` gives after a reset.
const CONTEXT_LOST: u32 = 0x0507;

/// A reset can come between any two calls, so a lost context is no fault here.
fn assert_no_gl_error(gl: &Gl) {
    if cfg!(debug_assertions) {
        let error = unsafe { gl.get_error() };
        debug_assert!(
            error == gl::NO_ERROR || error == CONTEXT_LOST,
            "GL error {error:#x}"
        );
    }
}

/// The calls of the driver under a context that the thread goes on after, if they fail.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DriverCall {
    MakeCurrent,
    DestroySwapChain,
    DestroyContext,
}

/// Before a surface of `ctx` is destroyed: surfman deletes its GL objects by name in whatever
/// context is current. On Linux `create_context` leaves the new one current, but not every
/// backend of surfman does, so this does not rest on it. If `ctx` cannot be made current,
/// none is.
fn make_current_or_none(device: &Device, ctx: &Context) {
    if device.make_context_current(ctx).is_err() {
        let _ = device.make_no_context_current();
    }
}

/// What [`WebGLThread::set_up_context`] found out about a new context.
struct SetUpContext {
    gl: Rc<Gl>,
    gl_version: GLVersion,
    limits: webgl::GLLimits,
    size: Size2D<u32>,
    framebuffer: Option<NativeFramebuffer>,
}

/// A WebGLThread manages the life cycle and message multiplexing of
/// a set of WebGLContexts living in the same thread.
pub(crate) struct WebGLThread {
    /// The GPU device.
    device_map: HashMap<PainterId, Rc<Device>>,
    /// Channel used to generate/update or delete `ImageKey`s.
    paint_api: CrossProcessPaintApi,
    /// Map of live WebGLContexts.
    contexts: FxHashMap<WebGLContextId, GLContextData>,
    /// Cached information for WebGLContexts.
    cached_context_info: FxHashMap<WebGLContextId, WebGLContextInfo>,
    /// The contexts that are lost, with their graphics device or by a failed call of the driver, and that
    /// the page has not removed: what it takes to make each anew.
    lost_contexts: FxHashMap<WebGLContextId, LostContext>,
    /// Set by the painters once losses come back too often: no context is made or restored
    /// for the rest of the run.
    no_more_contexts: Arc<AtomicBool>,
    /// Current bound context.
    bound_context_id: Option<WebGLContextId>,
    /// A [`WebRenderExternalImageIdManager`] used to generate new [`ExternalImageId`]s for our
    /// WebGL contexts.
    external_image_id_manager: WebRenderExternalImageIdManager,
    /// The receiver that will be used for processing WebGL messages.
    receiver: RoutedReceiver<WebGLMsg>,
    /// The receiver that should be used to send WebGL messages for processing.
    sender: GenericSender<WebGLMsg>,
    /// The swap chains used by webrender
    webrender_swap_chains: SwapChains<WebGLContextId, Device>,
    /// The per-painter details of the underlying surfman connection.
    painter_surfman_details_map: PainterSurfmanDetailsMap,
    /// A usage map used to delay the deletion of WebGL contexts until all WebRender
    /// rendering is finished, so that any existing `Surface`s can be properly released.
    busy_webgl_context_map: WebGLContextBusyMap,
    /// Lost contexts whose picture WebRender holds: each keeps its context and swap chain
    /// until WebRender gives the picture back.
    held_contexts: FxHashMap<WebGLContextId, GLContextData>,
    /// The contexts that wait for the translation of a shader. The thread itself does not.
    waiting: Waiting,
    /// For the tests: the step at which making a context fails.
    #[cfg(test)]
    failing_step: Option<SetUpStep>,
    /// For the tests: the call of the driver that fails, once.
    #[cfg(test)]
    failing_call: std::cell::Cell<Option<DriverCall>>,
    /// For the tests: the step at which a swap fails.
    #[cfg(test)]
    failing_swap: Option<SwapStep>,
    /// For a context that is lost other than with its painter.
    tell_of_lost: TellOfLost,
    /// The resets that the thread has seen in the last [`RESETS_COUNTED_FOR`].
    resets: Vec<Instant>,

    #[cfg(feature = "webxr")]
    /// The bridge to WebXR
    pub webxr_bridge: Option<WebXRBridge>,
}

/// What is kept of a context that is lost, beside its [`WebGLContextInfo`].
struct LostContext {
    webview_id: WebViewId,
    webgl_version: WebGLVersion,
    attributes: GLContextAttributes,
    /// The last size asked for while it was lost.
    resized_to: Option<Size2D<u32>>,
    /// Whether its page has been told: by the answer to a loss of the painter, or by the
    /// thread itself (a failed call of the driver, a reset of the context).
    told: bool,
}

/// What the thread has received.
enum Received {
    Message(RoutedReceiverReceiveResult<WebGLMsg>),
    Translated(Result<Translated, crossbeam_channel::RecvError>),
}

/// The data required to initialize an instance of the WebGLThread type.
pub(crate) struct WebGLThreadInit {
    pub paint_api: CrossProcessPaintApi,
    pub external_image_id_manager: WebRenderExternalImageIdManager,
    pub sender: GenericSender<WebGLMsg>,
    pub receiver: GenericReceiver<WebGLMsg>,
    pub webrender_swap_chains: SwapChains<WebGLContextId, Device>,
    pub painter_surfman_details_map: PainterSurfmanDetailsMap,
    pub busy_webgl_context_map: WebGLContextBusyMap,
    pub no_more_contexts: Arc<AtomicBool>,
    pub tell_of_lost: TellOfLost,
    #[cfg(feature = "webxr")]
    pub webxr_init: WebXRBridgeInit,
}

// A size at which it should be safe to create GL contexts
const SAFE_VIEWPORT_DIMS: [u32; 2] = [1024, 1024];

const TOO_MANY_LOSSES: &str = "the graphics device has been lost too often";

/// How many messages wait for the thread at the most (the rest wait in the kernel's buffer of
/// the channel, which costs this process nothing; see `GenericReceiver::route_bounded`).
const MOST_QUEUED_WEBGL_MESSAGES: usize = 256;

impl LostContext {
    fn of(data: &GLContextData) -> LostContext {
        LostContext {
            webview_id: data.webview_id,
            webgl_version: data.state.webgl_version,
            attributes: data.attributes,
            resized_to: None,
            told: false,
        }
    }
}

impl WebGLThread {
    /// Create a new instance of WebGLThread.
    pub(crate) fn new(
        WebGLThreadInit {
            paint_api,
            external_image_id_manager: external_images,
            sender,
            receiver,
            webrender_swap_chains,
            painter_surfman_details_map,
            busy_webgl_context_map,
            no_more_contexts,
            tell_of_lost,
            #[cfg(feature = "webxr")]
            webxr_init,
        }: WebGLThreadInit,
    ) -> Self {
        WebGLThread {
            device_map: Default::default(),
            paint_api,
            contexts: Default::default(),
            cached_context_info: Default::default(),
            lost_contexts: Default::default(),
            resets: Default::default(),
            held_contexts: Default::default(),
            no_more_contexts,
            bound_context_id: None,
            external_image_id_manager: external_images,
            sender,
            // One message at a time, and not through the IPC router, whose queue has no end: each
            // command that carries a sender is a descriptor of this process while it waits
            // (docs/design/process-broker.md, check 34).
            receiver: receiver.route_bounded(MOST_QUEUED_WEBGL_MESSAGES),
            webrender_swap_chains,
            painter_surfman_details_map,
            busy_webgl_context_map,
            waiting: Waiting::new(STACK_SIZE),
            #[cfg(test)]
            failing_step: None,
            #[cfg(test)]
            failing_call: Default::default(),
            #[cfg(test)]
            failing_swap: None,
            tell_of_lost,
            #[cfg(feature = "webxr")]
            webxr_bridge: Some(WebXRBridge::new(webxr_init)),
        }
    }

    /// Perform all initialization required to run an instance of WebGLThread
    /// in parallel on its own dedicated thread.
    pub(crate) fn run_on_own_thread(init: WebGLThreadInit) -> JoinHandle<()> {
        thread::Builder::new()
            .name("WebGL".to_owned())
            .stack_size(STACK_SIZE)
            .spawn(move || {
                let mut data = WebGLThread::new(init);
                data.process();
            })
            .expect("Thread spawning failed")
    }

    fn process(&mut self) {
        let webgl_chan = WebGLChan(self.sender.clone());
        loop {
            let received = crossbeam_channel::select! {
                recv(self.receiver) -> message => Received::Message(message),
                recv(self.waiting.translated()) -> translated => Received::Translated(translated),
            };
            match received {
                Received::Message(Ok(Ok(msg))) => {
                    if self.take_msg(msg, &webgl_chan) {
                        break;
                    }
                },
                // A message that does not read as a `WebGLMsg` must not end the thread for every
                // page (the first process's gates pass on only messages that they read).
                Received::Message(Ok(Err(error))) => {
                    warn!("WebGL thread: an unreadable message ({error})")
                },
                Received::Message(Err(_)) => break,
                Received::Translated(Ok(translated)) => {
                    self.handle_translated(translated, &webgl_chan)
                },
                Received::Translated(Err(_)) => unreachable!("`Waiting` keeps a sender"),
            }
        }
    }

    /// Handle a message that has arrived, or keep it if its context waits for a shader. The
    /// answer is whether the thread ends.
    fn take_msg(&mut self, msg: WebGLMsg, webgl_chan: &WebGLChan) -> bool {
        let msg = match msg {
            // One message for each context, because one may wait and another not.
            WebGLMsg::SwapBuffers(context_ids, canvas_epoch, sent_time)
                if context_ids.len() > 1 =>
            {
                for id in context_ids {
                    let swap = WebGLMsg::SwapBuffers(vec![id], canvas_epoch, sent_time);
                    self.take_msg(swap, webgl_chan);
                }
                return false;
            },
            msg => msg,
        };
        let Some(context_id) = self.waits_for(&msg) else {
            return self.handle_msg(msg, webgl_chan);
        };
        self.waiting.hold(context_id, msg);
        // Nothing that waits is dropped, and the thread does not wait either: one shader is not
        // compiled.
        while let Some(id) = self.waiting.above_a_limit(context_id) {
            let Some(GoesOn { shader, queue, .. }) = self.waiting.stop_waiting(id) else {
                break;
            };
            warn!("A shader is given up: too much waits for its translation");
            self.compile_translated(id, shader, None);
            self.go_on(id, queue, webgl_chan);
        }
        false
    }

    /// The context that this message has to wait for, if there is one. The messages that are not
    /// named here do not depend on the commands before them.
    fn waits_for(&self, msg: &WebGLMsg) -> Option<WebGLContextId> {
        let waits = |id: &WebGLContextId| self.waiting.is_waiting(*id);
        match msg {
            WebGLMsg::WebGLCommand(id, ..) | WebGLMsg::ResizeContext(id, ..) => {
                Some(*id).filter(waits)
            },
            WebGLMsg::SwapBuffers(ids, ..) => ids.iter().copied().find(waits),
            #[cfg(feature = "webxr")]
            WebGLMsg::WebXRCommand(command) => match command {
                WebXRCommand::CreateLayer(_, id, ..) | WebXRCommand::DestroyLayer(_, id, _) => {
                    Some((*id).into()).filter(waits)
                },
                WebXRCommand::BeginFrame(_, layers, _) | WebXRCommand::EndFrame(_, layers, _) => {
                    layers.iter().map(|(id, _)| (*id).into()).find(waits)
                },
                WebXRCommand::CreateLayerManager(..) | WebXRCommand::DestroyLayerManager(..) => {
                    None
                },
            },
            _ => None,
        }
    }

    /// A translation has ended: compile the shader, and go on with its context.
    fn handle_translated(&mut self, translated: Translated, webgl_chan: &WebGLChan) {
        let Some(GoesOn {
            context,
            shader,
            queue,
        }) = self.waiting.finish(&translated)
        else {
            // The context is gone, or has given the shader up.
            return;
        };
        self.compile_translated(context, shader, translated.source);
        self.go_on(context, queue, webgl_chan);
    }

    /// Handle what waited for a context, until it waits again.
    fn go_on(&mut self, context_id: WebGLContextId, mut queue: Queue, webgl_chan: &WebGLChan) {
        while !self.waiting.is_waiting(context_id) {
            let Some(msg) = queue.pop() else {
                return;
            };
            match self.waits_for(&msg) {
                // A WebXR frame can have a second context, which waits too.
                Some(other) => self.waiting.hold(other, msg),
                None => {
                    self.handle_msg(msg, webgl_chan);
                },
            }
        }
        self.waiting.put_back(context_id, queue);
    }

    /// Hand a shader to the thread that translates. Until it has finished, what comes for this
    /// context waits.
    fn translate_shader(
        &mut self,
        context_id: WebGLContextId,
        shader_id: WebGLShaderId,
        source: String,
        extensions: ShaderExtensions,
    ) {
        let Some(data) = self.contexts.get(&context_id) else {
            return;
        };
        let shaders = &data.state.shaders;
        let Some(source) = shaders.source(shader_id.glow(), source, extensions) else {
            warn!("CompileShader: this is no shader of the context");
            return;
        };
        self.waiting
            .translate(context_id, data.webview_id, shader_id, source);
    }

    /// Compile what the page's source was translated to. The script has found the source valid
    /// before it sent it, so it is not told of a refusal: the program does not link.
    fn compile_translated(
        &mut self,
        context_id: WebGLContextId,
        shader_id: WebGLShaderId,
        translated: Option<String>,
    ) {
        if let Ok(data) = self.make_current_if_needed(context_id) {
            WebGLImpl::compile_shader(&data.gl, shader_id, translated.as_deref());
        }
    }

    /// Enable GL_POINT_SPRITE and GL_PROGRAM_POINT_SIZE on desktop OpenGL.
    ///
    /// FIXME(nox): Should probably be done by surfman.
    /// FIXME(sagudev): Do we even need to do this?
    fn ensure_point_sprite_and_program_point_size_enabled(gl_context_data: &GLContextData) {
        // Points sprites are enabled by default in OpenGL 3.2 core
        // and in GLES.
        if gl_context_data.gl.version().is_embedded {
            return;
        }

        // Rather than doing version detection, it does not hurt to enable GL_POINT_SPRITE and
        // PROGRAM_POINT_SIZE always.
        const GL_POINT_SPRITE: u32 = 0x8861;
        unsafe { gl_context_data.gl.enable(GL_POINT_SPRITE) };
        let error = unsafe { gl_context_data.gl.get_error() };
        if error != 0 {
            warn!("Error enabling GL point sprites: {error}");
        }

        unsafe { gl_context_data.gl.enable(gl::PROGRAM_POINT_SIZE) };
        let error = unsafe { gl_context_data.gl.get_error() };
        if error != 0 {
            warn!("Error enabling GL program point size: {error}");
        }
    }

    /// Handles a generic WebGLMsg message
    fn handle_msg(&mut self, msg: WebGLMsg, webgl_chan: &WebGLChan) -> bool {
        trace!("processing {:?}", msg);
        match msg {
            WebGLMsg::CreateContext(webview_id, version, size, attributes, result_sender) => {
                let result = if self.no_more_contexts.load(Ordering::Relaxed) {
                    Err(TOO_MANY_LOSSES.to_owned())
                } else {
                    self.create_webgl_context(None, webview_id, version, size, attributes)
                };

                result_sender.send_or_warn(result.and_then(|(id, limits, size)| {
                    let data = self.make_current_if_needed(id)?;

                    let glsl_version = Self::get_glsl_version(&data.gl);
                    let api_type = if data.gl.version().is_embedded {
                        GlType::Gles
                    } else {
                        GlType::Gl
                    };

                    Ok(WebGLCreateContextResult {
                        sender: WebGLMsgSender::new(id, webgl_chan.clone()),
                        limits,
                        glsl_version,
                        api_type,
                        size,
                    })
                }));
            },
            WebGLMsg::SetImageKey(ctx_id, image_key) => {
                self.handle_set_image_key(ctx_id, image_key);
            },
            WebGLMsg::ResizeContext(ctx_id, size, sender, size_returner) => {
                let _ = sender.send(self.resize_webgl_context(ctx_id, size, size_returner));
            },
            WebGLMsg::RestoreContext(ctx_id, sender) => {
                sender.send_or_warn(self.restore_webgl_context(ctx_id));
            },
            WebGLMsg::RemoveContext(ctx_id) => {
                // Nobody sees what would still be drawn.
                self.waiting.stop_waiting(ctx_id);
                let _ = self.remove_webgl_context(ctx_id);
            },
            WebGLMsg::WebGLCommand(
                ctx_id,
                WebGLCommand::CompileShader(shader_id, source, extensions),
                _,
            ) => {
                self.translate_shader(ctx_id, shader_id, source, extensions);
            },
            WebGLMsg::WebGLCommand(ctx_id, command, backtrace) => {
                self.handle_webgl_command(ctx_id, command, backtrace);
            },
            WebGLMsg::WebXRCommand(_command) => {
                #[cfg(feature = "webxr")]
                self.handle_webxr_command(_command);
            },
            WebGLMsg::SwapBuffers(swap_ids, canvas_epoch, sent_time) => {
                self.handle_swap_buffers(canvas_epoch, swap_ids, sent_time);
            },
            WebGLMsg::FinishedRenderingToContext(context_id) => {
                self.handle_finished_rendering_to_context(context_id);
            },
            WebGLMsg::ClearPainterResources(painter_id, lose_contexts, sender) => {
                let lost = if lose_contexts {
                    self.lose_contexts(painter_id, webgl_chan)
                } else {
                    Vec::new()
                };
                self.device_map.remove(&painter_id);
                self.waiting.forget_painter(painter_id);
                if let Err(error) = sender.send(lost) {
                    warn!("Failed to send response to WebGLMsg::ClearPainterResources ({error})");
                }
            },
            WebGLMsg::Exit => {
                // Call remove_context functions in order to correctly delete WebRender image keys.
                let context_ids: Vec<WebGLContextId> = self.contexts.keys().copied().collect();
                for id in context_ids {
                    let _ = self.remove_webgl_context(id);
                }
                // Nobody takes a picture any more.
                for (id, data) in std::mem::take(&mut self.held_contexts) {
                    let _ = self.destroy_context_data(id, data);
                }
                return true;
            },
        }

        false
    }

    /// The graphics device under the contexts of this painter is lost. They go, and what is
    /// known of their pictures stays until the page removes or restores them: a command for
    /// one of them is dropped, with the sender of its answer. The answer also names those
    /// that a failed call of the driver lost before and whose page was not told of, as
    /// WebRender held their picture. Each is named once: news that arrive after a restore
    /// would mark the context as lost again.
    fn lose_contexts(
        &mut self,
        painter_id: PainterId,
        webgl_chan: &WebGLChan,
    ) -> Vec<(WebViewId, u64)> {
        let of_painter = |webview_id: WebViewId| PainterId::from(webview_id) == painter_id;
        // The painter's WebRender is down before this, so it holds no picture any more.
        let held: Vec<WebGLContextId> = self
            .held_contexts
            .iter()
            .filter(|(_, data)| of_painter(data.webview_id))
            .map(|(id, _)| *id)
            .collect();
        for context_id in self
            .contexts
            .iter()
            .filter(|(_, data)| of_painter(data.webview_id))
            .map(|(id, _)| id)
            .chain(&held)
        {
            self.busy_webgl_context_map.write().remove(context_id);
        }
        for context_id in held {
            self.free_held_context(context_id);
        }
        let lost: Vec<(WebViewId, WebGLContextId)> = self
            .contexts
            .iter()
            .map(|(id, data)| (data.webview_id, *id))
            .chain(
                self.lost_contexts
                    .iter()
                    .filter(|(_, lost)| !lost.told)
                    .map(|(id, lost)| (lost.webview_id, *id)),
            )
            .filter(|(webview_id, _)| of_painter(*webview_id))
            .collect();
        for (_, context_id) in &lost {
            let held = self.waiting.stop_waiting(*context_id);
            let marked_for_deletion = self.lose_context(*context_id);
            if let Some(lost) = self.lost_contexts.get_mut(context_id) {
                lost.told = true;
            }
            // What waited for a shader: a swap among it still has to be answered.
            if let Some(GoesOn { queue, .. }) = held {
                self.go_on(*context_id, queue, webgl_chan);
            }
            // The page had removed it, and it waited for WebRender.
            if marked_for_deletion {
                let _ = self.remove_webgl_context(*context_id);
            }
        }
        lost.into_iter()
            .map(|(webview, id)| (webview, id.0))
            .collect()
    }

    /// The context is lost, and what it takes to make it anew is kept. It is destroyed now, or
    /// when WebRender gives its picture back. The answer is whether the page had removed it
    /// already, so that the caller has to forget it.
    fn lose_context(&mut self, context_id: WebGLContextId) -> bool {
        let Some(data) = self.contexts.remove(&context_id) else {
            return false;
        };
        let marked_for_deletion = data.marked_for_deletion;
        // A restore that fails here keeps what is known of the loss before it.
        self.lost_contexts
            .entry(context_id)
            .or_insert_with(|| LostContext::of(&data));
        // A restored context has the same id, and has to be made current.
        self.bound_context_id = None;
        self.held_contexts.insert(context_id, data);
        self.free_held_context(context_id);
        marked_for_deletion
    }

    /// Tells the page of a lost context, once, and only when the context is freed: a restore
    /// is refused before that. One that the page has removed is not told of.
    fn tell_of_lost_context(&mut self, context_id: WebGLContextId) {
        if self.held_contexts.contains_key(&context_id) {
            return;
        }
        let Some(lost) = self.lost_contexts.get_mut(&context_id) else {
            return;
        };
        if !lost.told {
            lost.told = true;
            (self.tell_of_lost)(vec![(lost.webview_id, context_id.0)]);
        }
    }

    /// Destroys a lost context and its swap chain, unless WebRender holds its picture.
    fn free_held_context(&mut self, context_id: WebGLContextId) {
        let busy = self.busy_webgl_context_map.clone();
        // Locked until the end: WebRender takes no picture from a chain that is going.
        let busy = busy.read();
        if busy.get(&context_id).is_some_and(|count| *count > 0) {
            return;
        }
        let Some(data) = self.held_contexts.remove(&context_id) else {
            return;
        };
        // Nothing may be deleted in another context.
        make_current_or_none(&data.device, &data.ctx);
        let _ = self.destroy_context_data(context_id, data);
    }

    /// Destroys a context that is no longer in `contexts`, with its swap chain.
    fn destroy_context_data(
        &mut self,
        context_id: WebGLContextId,
        mut data: GLContextData,
    ) -> Result<(), String> {
        let swap_chain = self.driver_call(DriverCall::DestroySwapChain, || {
            self.webrender_swap_chains
                .destroy(context_id, &data.device, &mut data.ctx)
        });
        // Also after a failure above: the context takes its bound surface with it.
        let context = self.driver_call(DriverCall::DestroyContext, || {
            data.device.destroy_context(&mut data.ctx)
        });
        if context.is_err() {
            // surfman panics on the drop of a context that was not destroyed.
            std::mem::forget(data);
        }
        // Destroying a context may make the current bound context_id dirty.
        self.bound_context_id = None;
        swap_chain.and(context).map_err(|error| {
            warn!("Could not free a WebGL context: {error}");
            error
        })
    }

    /// Makes a call of the driver, which a test can let fail.
    fn driver_call(
        &self,
        call: DriverCall,
        make: impl FnOnce() -> Result<(), surfman::Error>,
    ) -> Result<(), String> {
        #[cfg(test)]
        if self.failing_call.get() == Some(call) {
            self.failing_call.set(None);
            return Err(format!("A test lets {call:?} fail"));
        }
        make().map_err(|error| format!("{call:?} failed: {error:?}"))
    }

    pub(crate) fn get_or_create_device_for_painter(
        &mut self,
        painter_id: PainterId,
    ) -> Result<Rc<Device>, String> {
        let entry = self.device_map.entry(painter_id);
        if let Entry::Occupied(entry) = entry {
            return Ok(entry.get().clone());
        }

        // This can happen if the Webview was dropped while one of its ScriptThreads
        // is still issuing asynchronous commands to the WebGL thread.
        let Some(surfman_details) = self.painter_surfman_details_map.get(painter_id) else {
            return Err(format!("No PainterSurfmanDetails found for {painter_id:?}"));
        };

        // Gracefully handle failure to create a device.
        let Ok(device) = surfman_details
            .connection
            .create_device(&surfman_details.adapter)
        else {
            return Err("Could not open WebGL device".into());
        };

        Ok(entry.or_insert(Rc::new(device)).clone())
    }

    #[cfg(feature = "webxr")]
    /// Handles a WebXR message
    fn handle_webxr_command(&mut self, command: WebXRCommand) {
        trace!("processing {:?}", command);
        // Take `webxr_bridge` from the `WebGLThread` in order to avoid a double mutable borrow.
        let Some(mut webxr_bridge) = self.webxr_bridge.take() else {
            return;
        };
        match command {
            WebXRCommand::CreateLayerManager(sender) => {
                let result = webxr_bridge.create_layer_manager(self);
                let _ = sender.send(result);
            },
            WebXRCommand::DestroyLayerManager(manager_id) => {
                webxr_bridge.destroy_layer_manager(manager_id);
            },
            WebXRCommand::CreateLayer(manager_id, context_id, layer_init, sender) => {
                let result = webxr_bridge.create_layer(manager_id, self, context_id, layer_init);
                let _ = sender.send(result);
            },
            WebXRCommand::DestroyLayer(manager_id, context_id, layer_id) => {
                webxr_bridge.destroy_layer(manager_id, self, context_id, layer_id);
            },
            WebXRCommand::BeginFrame(manager_id, layers, sender) => {
                let result = webxr_bridge.begin_frame(manager_id, self, &layers[..]);
                let _ = sender.send(result);
            },
            WebXRCommand::EndFrame(manager_id, layers, sender) => {
                let result = webxr_bridge.end_frame(manager_id, self, &layers[..]);
                let _ = sender.send(result);
            },
        }

        self.webxr_bridge.replace(webxr_bridge);
    }

    /// The device of a context, or `None` if the context is gone. WebXR might ask after it has
    /// been cleaned up.
    #[cfg(feature = "webxr")]
    pub(crate) fn maybe_device_for_context(
        &self,
        context_id: WebGLContextId,
    ) -> Option<Rc<Device>> {
        self.contexts
            .get(&context_id)
            .map(|context| context.device.clone())
    }

    /// Handles a WebGLCommand for a specific WebGLContext
    fn handle_webgl_command(
        &mut self,
        context_id: WebGLContextId,
        command: WebGLCommand,
        backtrace: WebGLCommandBacktrace,
    ) {
        if self.cached_context_info.get_mut(&context_id).is_none() {
            return;
        }
        if let Ok(data) = self.make_current_if_needed_mut(context_id) {
            WebGLImpl::apply(
                &data.device,
                &data.ctx,
                &data.gl,
                &mut data.state,
                &data.attributes,
                command,
                backtrace,
            );
            if std::mem::take(&mut data.state.driver_gave_nothing) {
                let made = data.made;
                warn!("A WebGL context is lost: the driver creates nothing in it");
                // A reset that the status names is counted as that says, and only once.
                if self.look_for_a_reset(context_id).is_ok() {
                    self.note_reset(made, false);
                }
                self.lose_and_tell(context_id);
            }
        }
    }

    /// A context that the thread itself finds lost: it goes, and its page is told.
    fn lose_and_tell(&mut self, context_id: WebGLContextId) {
        self.bound_context_id = None;
        if self.lose_context(context_id) {
            let _ = self.remove_webgl_context(context_id);
        }
        self.tell_of_lost_context(context_id);
    }

    /// Reads the reset status anew, after a call that a reset may have failed. The context is
    /// lost if it met one.
    fn look_for_a_reset(&mut self, context_id: WebGLContextId) -> Result<(), String> {
        if let Some(data) = self.contexts.get(&context_id) {
            data.status_read.set(None);
        }
        // The failed call may have left another context current.
        self.bound_context_id = None;
        self.bind_if_needed(context_id)
    }

    /// Counts a reset that a context made at `made` has met. A page can bring one about, restore
    /// its context and do it again, and the engine need not see any of it: after too many, no
    /// context is made or restored. One that the driver blames on this context (`guilty`) counts
    /// each time, as a page may have made many contexts beforehand. Of the others, contexts that
    /// were there at the last one counted met that one.
    fn note_reset(&mut self, made: Instant, guilty: bool) {
        let now = Instant::now();
        self.resets
            .retain(|reset| now.duration_since(*reset) < RESETS_COUNTED_FOR);
        if guilty || self.resets.iter().all(|reset| *reset <= made) {
            self.resets.push(now);
        }
        if self.resets.len() > MOST_RESETS {
            warn!("The graphics device was reset too often: no more WebGL contexts");
            self.no_more_contexts.store(true, Ordering::Relaxed);
        }
    }

    /// Makes a lost context anew. It has the id, size and attributes that it had, so it keeps
    /// its image in WebRender; all of its GL state is that of a new context.
    fn restore_webgl_context(&mut self, context_id: WebGLContextId) -> Result<(), String> {
        if self.no_more_contexts.load(Ordering::Relaxed) {
            return Err(TOO_MANY_LOSSES.to_owned());
        }
        let Some(lost) = self.lost_contexts.get(&context_id) else {
            return Err("the context is not lost".to_owned());
        };
        let (webview_id, webgl_version, attributes, resized_to) = (
            lost.webview_id,
            lost.webgl_version,
            lost.attributes,
            lost.resized_to,
        );
        let Some(info) = self.cached_context_info.get(&context_id) else {
            return Err("the context is gone".to_owned());
        };
        let (size, alpha) = (resized_to.unwrap_or(info.size.to_u32()), info.alpha);
        // The new swap chain has the id of the old one.
        self.free_held_context(context_id);
        if self.held_contexts.contains_key(&context_id) {
            return Err("WebRender still holds the picture of the lost context".to_owned());
        }
        let (_, _, size) = self.create_webgl_context(
            Some(context_id),
            webview_id,
            webgl_version,
            size,
            attributes,
        )?;
        self.lost_contexts.remove(&context_id);
        self.update_webrender_image_for_context(context_id, size.to_i32(), alpha, None);
        Ok(())
    }

    /// Creates a new WebGLContext, or the GL context of `restored` again.
    fn create_webgl_context(
        &mut self,
        restored: Option<WebGLContextId>,
        webview_id: WebViewId,
        webgl_version: WebGLVersion,
        requested_size: Size2D<u32>,
        attributes: GLContextAttributes,
    ) -> Result<(WebGLContextId, webgl::GLLimits, Size2D<u32>), String> {
        debug!(
            "WebGLThread::create_webgl_context({:?}, {:?}, {:?})",
            webgl_version, requested_size, attributes
        );

        // Creating a new GLContext may make the current bound context_id dirty.
        // Clear it to ensure that  make_current() is called in subsequent commands.
        self.bound_context_id = None;

        // This can happen if the Webview was dropped while one of its ScriptThreads
        // is still issuing asynchronous commands to the WebGL thread.
        let painter_id = PainterId::from(webview_id);
        let Some(painter_surfman_details) = self.painter_surfman_details_map.get(painter_id) else {
            return Err(format!(
                "PainterSurfmanDetails not found for {painter_id:?}"
            ));
        };

        let api_type = match painter_surfman_details.connection.gl_api() {
            surfman::GLApi::GL => GlType::Gl,
            surfman::GLApi::GLES => GlType::Gles,
        };

        let requested_flags =
            attributes.to_surfman_context_attribute_flags(webgl_version, api_type);
        // Some GL implementations seem to only allow famebuffers
        // to have alpha, depth and stencil if their creating context does.
        // WebGL requires all contexts to be able to create framebuffers with
        // alpha, depth and stencil. So we always create a context with them,
        // and fake not having them if requested.
        let flags = requested_flags |
            ContextAttributeFlags::ALPHA |
            ContextAttributeFlags::DEPTH |
            ContextAttributeFlags::STENCIL;
        let version = webgl_version.to_surfman_version(api_type);

        let device = self.get_or_create_device_for_painter(painter_id)?;

        let safe_size = Size2D::new(
            requested_size.width.min(SAFE_VIEWPORT_DIMS[0]).max(1),
            requested_size.height.min(SAFE_VIEWPORT_DIMS[1]).max(1),
        );

        let (mut ctx, reports_resets) = create_gl_context(&device, version, flags)?;
        let context_id = restored.unwrap_or_else(|| {
            WebGLContextId(
                self.external_image_id_manager
                    .next_id(WebRenderImageHandlerType::WebGl)
                    .0,
            )
        });

        // surfman panics on the drop of a context that was not destroyed, which would end
        // this thread and with it the WebGL of every page: no `?` between here and the insert.
        let set_up = self.set_up_context(
            context_id,
            &device,
            &mut ctx,
            webgl_version,
            api_type,
            requested_size,
            safe_size,
        );
        let SetUpContext {
            gl,
            gl_version,
            limits,
            size,
            framebuffer,
        } = match set_up {
            Ok(set_up) => set_up,
            Err(error) => {
                self.discard_unfinished_context(context_id, &device, ctx);
                return Err(error);
            },
        };

        let has_alpha = requested_flags.contains(ContextAttributeFlags::ALPHA);

        unsafe {
            gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer);
            gl.viewport(0, 0, size.width as i32, size.height as i32);
            gl.scissor(0, 0, size.width as i32, size.height as i32);
            gl.clear_color(0., 0., 0., !has_alpha as u32 as f32);
            gl.clear_depth(1.);
            gl.clear_stencil(0);
            gl.clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT | gl::STENCIL_BUFFER_BIT);
            gl.clear_color(0., 0., 0., 0.);
            assert_no_gl_error(&gl);
        }

        let default_vao = if let Some(vao) = WebGLImpl::create_vertex_array(&gl) {
            unsafe { gl.bind_vertex_array(Some(vao.glow())) }
            Some(vao.glow())
        } else {
            None
        };
        assert_no_gl_error(&gl);

        let state = GLState {
            _gl_version: gl_version,
            // The driver's own words stay here: the page gets a coarse name (issue #1735).
            gpu_name: unsafe {
                coarse_gpu_name(
                    &gl.get_parameter_string(gl::VENDOR),
                    &gl.get_parameter_string(gl::RENDERER),
                )
            },
            webgl_version,
            requested_flags,
            draws: DrawState::new(
                &gl,
                webgl_version,
                &limits,
                default_vao,
                set_restart_index(&device, &ctx),
            ),
            shaders: Shaders::new(
                webgl_version,
                api_type,
                Self::get_glsl_version(&gl),
                limits.clone(),
            ),
            ..Default::default()
        };
        debug!("Created state {:?}", state);

        state.restore_invariant(&gl);
        assert_no_gl_error(&gl);

        // Kept, as the image of a lost context is described when its device is gone.
        let image_buffer_kind = match device.surface_gl_texture_target() {
            gl::TEXTURE_RECTANGLE => ImageBufferKind::TextureRect,
            _ => ImageBufferKind::Texture2D,
        };

        let reset_status = reports_resets
            .then(|| reset_status_function(&device, &ctx, api_type))
            .flatten();

        self.contexts.insert(
            context_id,
            GLContextData {
                reset_status,
                status_read: Cell::new(None),
                made: Instant::now(),
                ctx,
                device,
                gl,
                state,
                attributes,
                held_drawing: None,
                marked_for_deletion: false,
                webview_id,
            },
        );

        let image_key = self
            .cached_context_info
            .get(&context_id)
            .and_then(|info| info.image_key);
        self.cached_context_info.insert(
            context_id,
            WebGLContextInfo {
                image_key,
                size: size.to_i32(),
                alpha: has_alpha,
                image_buffer_kind,
            },
        );

        if let Err(error) = self.bind(context_id) {
            // The page never gets a new context. A restored one stays lost.
            if restored.is_none() {
                let _ = self.remove_webgl_context(context_id);
            }
            return Err(error);
        }
        if let Some(data) = self.contexts.get(&context_id) {
            Self::ensure_point_sprite_and_program_point_size_enabled(data);
        }

        Ok((context_id, limits, size))
    }

    /// The steps of making a context that can fail after surfman has made it. The caller
    /// destroys the context if one does.
    #[expect(clippy::too_many_arguments)]
    fn set_up_context(
        &self,
        context_id: WebGLContextId,
        device: &Device,
        ctx: &mut Context,
        webgl_version: WebGLVersion,
        api_type: GlType,
        requested_size: Size2D<u32>,
        safe_size: Size2D<u32>,
    ) -> Result<SetUpContext, String> {
        let surface_access = self.surface_access();
        let surface_type = SurfaceType::Generic {
            size: safe_size.to_i32(),
        };
        let mut surface = device
            .create_surface(ctx, surface_access, surface_type)
            .map_err(|err| format!("Failed to create the initial surface: {:?}", err))?;
        if let Err(error) = self.check_step(SetUpStep::CreateSurface) {
            // Not bound yet, so the context does not take it with it.
            make_current_or_none(device, ctx);
            let _ = device.destroy_surface(ctx, &mut surface);
            return Err(error);
        }
        let bound = match self.check_step(SetUpStep::BindSurface) {
            Ok(()) => device.bind_surface_to_context(ctx, surface),
            Err(_) => Err((surfman::Error::Failed, surface)),
        };
        if let Err((err, mut surface)) = bound {
            make_current_or_none(device, ctx);
            let _ = device.destroy_surface(ctx, &mut surface);
            return Err(format!("Failed to bind initial surface: {:?}", err));
        }
        // https://github.com/pcwalton/surfman/issues/7
        self.check_step(SetUpStep::MakeCurrent)?;
        device
            .make_context_current(ctx)
            .map_err(|err| format!("Failed to make new context current: {:?}", err))?;

        self.webrender_swap_chains
            .create_attached_swap_chain(context_id, device, ctx, surface_access)
            .map_err(|err| format!("Failed to create swap chain: {:?}", err))?;
        self.check_step(SetUpStep::CreateSwapChain)?;

        let Some(swap_chain) = self.webrender_swap_chains.get(context_id) else {
            return Err("Failed to get the swap chain".into());
        };
        self.check_step(SetUpStep::GetSwapChain)?;

        debug!(
            "Created webgl context {:?}/{:?}",
            context_id,
            device.context_id(ctx),
        );

        let descriptor = device.context_descriptor(ctx);
        let descriptor_attributes = device.context_descriptor_attributes(&descriptor);
        let gl_version = descriptor_attributes.version;

        // On macOS, OpenGL.framework exports the core vertex array entry points even in
        // a legacy (GL 2.1) context, where calling them fails with GL_INVALID_OPERATION.
        // glow only falls back to the *APPLE entry points when the core ones fail to load,
        // so hand it the APPLE ones under the core names.
        // <https://github.com/servo/servo/issues/50104>
        // <https://github.com/grovesNL/glow/issues/377>
        let use_apple_vertex_array =
            cfg!(target_os = "macos") && api_type == GlType::Gl && gl_version.major < 3;
        let gl = unsafe {
            Rc::new(glow::Context::from_loader_function(|symbol_name| {
                let symbol_name = match symbol_name {
                    "glGenVertexArrays" if use_apple_vertex_array => "glGenVertexArraysAPPLE",
                    "glBindVertexArray" if use_apple_vertex_array => "glBindVertexArrayAPPLE",
                    "glDeleteVertexArrays" if use_apple_vertex_array => "glDeleteVertexArraysAPPLE",
                    "glIsVertexArray" if use_apple_vertex_array => "glIsVertexArrayAPPLE",
                    symbol_name => symbol_name,
                };
                device.get_proc_address(ctx, symbol_name)
            }))
        };

        let limits = GLLimits::detect(&gl, webgl_version);

        let size = clamp_viewport(&gl, requested_size);
        assert_no_gl_error(&gl);

        if safe_size != size {
            debug!("Resizing swap chain from {:?} to {:?}", safe_size, size);
            swap_chain
                .resize(device, ctx, size.to_i32())
                .map_err(|err| format!("Failed to resize swap chain: {:?}", err))?;
            self.check_step(SetUpStep::ResizeSwapChain)?;
        }

        self.check_step(SetUpStep::MakeCurrentAgain)?;
        device
            .make_context_current(ctx)
            .map_err(|err| format!("Failed to make new context current: {:?}", err))?;
        let framebuffer = device
            .context_surface_info(ctx)
            .map_err(|err| format!("Failed to get context surface info: {:?}", err))?
            .ok_or_else(|| "Failed to get context surface info".to_string())?
            .framebuffer_object;
        self.check_step(SetUpStep::SurfaceInfo)?;

        Ok(SetUpContext {
            gl,
            gl_version,
            limits,
            size,
            framebuffer,
        })
    }

    /// Fails for the step that a test has named.
    fn check_step(&self, step: SetUpStep) -> Result<(), String> {
        #[cfg(test)]
        if self.failing_step == Some(step) {
            return Err(format!("A test lets {step:?} fail"));
        }
        let _ = step;
        Ok(())
    }

    /// Destroys a context that could not be set up, with what it holds by then.
    fn discard_unfinished_context(
        &self,
        context_id: WebGLContextId,
        device: &Device,
        mut ctx: Context,
    ) {
        make_current_or_none(device, &ctx);
        // The swap chain first, if there is one: it is for this context only.
        if let Err(error) = self
            .webrender_swap_chains
            .destroy(context_id, device, &mut ctx)
        {
            warn!("Could not free the swap chain of an unfinished WebGL context: {error:?}");
        }
        if let Err(error) = device.destroy_context(&mut ctx) {
            warn!("Could not free an unfinished WebGL context: {error:?}");
            // surfman panics on the drop of a context that was not destroyed.
            std::mem::forget(ctx);
        }
    }

    /// Resizes a WebGLContext
    fn resize_webgl_context(
        &mut self,
        context_id: WebGLContextId,
        requested_size: Size2D<u32>,
        size_returner: GenericSender<Size2D<u32>>,
    ) -> Result<(), String> {
        // A context that cannot be made current is lost by this.
        let _ = self.make_current_if_needed(context_id);

        let Some(data) = self.contexts.get_mut(&context_id) else {
            // The process's record has this size from now on, so a restore has to use it.
            if let Some(lost) = self.lost_contexts.get_mut(&context_id) {
                lost.resized_to = Some(requested_size);
            }
            return Err("Missing WebGL context!".into());
        };

        let size = clamp_viewport(&data.gl, requested_size);
        assert_no_gl_error(&data.gl);

        let _ = size_returner.send(size);

        // Check to see if any of the current framebuffer bindings are the surface we're about to
        // throw out. If so, we'll have to reset them after destroying the surface.
        let framebuffer_rebinding_info =
            FramebufferRebindingInfo::detect(&data.device, &data.ctx, &data.gl);

        // Resize the swap chains
        if let Some(swap_chain) = self.webrender_swap_chains.get(context_id) {
            let alpha = data
                .state
                .requested_flags
                .contains(ContextAttributeFlags::ALPHA);
            let clear_color = [0.0, 0.0, 0.0, !alpha as i32 as f32];
            let resized = swap_chain
                .resize(&data.device, &mut data.ctx, size.to_i32())
                .and_then(|()| {
                    swap_chain.clear_surface(&data.device, &mut data.ctx, &data.gl, clear_color)
                });
            if let Err(error) = resized {
                framebuffer_rebinding_info.apply(&data.device, &data.ctx, &data.gl);
                // A reset may be why.
                if self.look_for_a_reset(context_id).is_err() &&
                    let Some(lost) = self.lost_contexts.get_mut(&context_id)
                {
                    lost.resized_to = Some(requested_size);
                }
                return Err(format!("Failed to resize swap chain: {error:?}"));
            }
        } else {
            error!("Failed to find swap chain");
        }

        // Reset framebuffer bindings as appropriate.
        framebuffer_rebinding_info.apply(&data.device, &data.ctx, &data.gl);
        assert_no_gl_error(&data.gl);

        let has_alpha = data
            .state
            .requested_flags
            .contains(ContextAttributeFlags::ALPHA);
        self.update_webrender_image_for_context(context_id, size.to_i32(), has_alpha, None);

        Ok(())
    }

    /// Note that rendering has finished in WebRender for this context. If the context
    /// is marked for deletion, it will now be deleted.
    fn handle_finished_rendering_to_context(&mut self, context_id: WebGLContextId) {
        self.free_held_context(context_id);
        self.tell_of_lost_context(context_id);
        let marked_for_deletion = self
            .contexts
            .get(&context_id)
            .is_some_and(|context_data| context_data.marked_for_deletion);
        if marked_for_deletion {
            let _ = self.remove_webgl_context(context_id);
        }
    }

    /// Removes a WebGLContext and releases attached resources.
    ///
    /// An error says that the driver failed a call. The context is gone all the same.
    fn remove_webgl_context(&mut self, context_id: WebGLContextId) -> Result<(), String> {
        {
            let mut busy_webgl_context_map = self.busy_webgl_context_map.write();
            let entry = busy_webgl_context_map.entry(context_id);
            match entry {
                Entry::Vacant(..) => {},
                // A lost context has no surface that could be waited for.
                Entry::Occupied(occupied_entry)
                    if *occupied_entry.get() > 0 && self.contexts.contains_key(&context_id) =>
                {
                    // WebRender is in the process of rendering this WebGL context, so wait until it
                    // finishes in order to release it.
                    if let Some(context_data) = self.contexts.get_mut(&context_id) {
                        context_data.marked_for_deletion = true;
                    }
                    return Ok(());
                },
                // Its swap chain stays until WebRender has given the picture back, which the
                // count says.
                Entry::Occupied(occupied_entry)
                    if *occupied_entry.get() > 0 &&
                        self.held_contexts.contains_key(&context_id) => {},
                Entry::Occupied(occupied_entry) => {
                    occupied_entry.remove();
                },
            }
        }

        // We need to make the context current so its resources can be disposed of. One that
        // cannot be is lost by this, and then forgotten like any lost context.
        let made_current = if self.contexts.contains_key(&context_id) {
            self.bind(context_id)
        } else {
            Ok(())
        };

        self.lost_contexts.remove(&context_id);

        // Release webrender image keys.
        if let Some(image_key) = self
            .cached_context_info
            .remove(&context_id)
            .and_then(|info| info.image_key)
        {
            self.paint_api.delete_image(image_key);
        }

        if !self.contexts.contains_key(&context_id) {
            return made_current;
        };

        // Destroy WebXR layers associated with this context
        #[cfg(feature = "webxr")]
        {
            // We must temporarily take the WebXRBridge, as we are passing self to a
            // method on the bridge.
            let mut webxr_bridge = self.webxr_bridge.take();
            if let Some(webxr_bridge) = &mut webxr_bridge {
                webxr_bridge.destroy_all_layers(self, context_id.into());
            }
            self.webxr_bridge = webxr_bridge;
        }

        // Release GL context.
        let Some(data) = self.contexts.remove(&context_id) else {
            return made_current;
        };
        made_current.and(self.destroy_context_data(context_id, data))
    }

    fn handle_swap_buffers(
        &mut self,
        canvas_epoch: Option<Epoch>,
        context_ids: Vec<WebGLContextId>,
        _sent_time: u64,
    ) {
        debug!("handle_swap_buffers()");
        for context_id in context_ids {
            // Lost: a display list may wait for the canvas of this epoch, which is given its
            // image as it is. A context that cannot be made current is lost by this.
            if self.make_current_if_needed(context_id).is_err() {
                self.keep_webrender_image(context_id, canvas_epoch);
                continue;
            }
            match self.swap_context(context_id) {
                Ok((size, has_alpha)) => {
                    self.update_webrender_image_for_context(
                        context_id,
                        size,
                        has_alpha,
                        canvas_epoch,
                    );
                },
                Err(error) => {
                    warn!("A WebGL context is lost, as its swap failed: {error:?}");
                    // A reset may be why, and then it has to be counted.
                    let _ = self.look_for_a_reset(context_id);
                    self.keep_webrender_image(context_id, canvas_epoch);
                    self.lose_and_tell(context_id);
                },
            }
        }
    }

    /// Gives a canvas of this epoch its image as it is: a display list may wait for it.
    fn keep_webrender_image(&mut self, context_id: WebGLContextId, canvas_epoch: Option<Epoch>) {
        if let Some(info) = self.cached_context_info.get(&context_id) {
            let (size, alpha) = (info.size, info.alpha);
            self.update_webrender_image_for_context(context_id, size, alpha, canvas_epoch);
        }
    }

    /// Whether a test lets this step of a swap fail.
    fn swap_fails(&self, step: SwapStep) -> bool {
        #[cfg(test)]
        if self.failing_swap == Some(step) {
            return true;
        }
        let _ = step;
        false
    }

    /// Shows what was drawn in one context, which is current, and gives it a cleared surface.
    /// Answers with the size and whether it has alpha.
    fn swap_context(
        &mut self,
        context_id: WebGLContextId,
    ) -> Result<(Size2D<i32>, bool), surfman::Error> {
        let (swap_fails, clear_fails) = (
            self.swap_fails(SwapStep::Swap),
            self.swap_fails(SwapStep::Clear),
        );
        let data = self
            .contexts
            .get_mut(&context_id)
            .ok_or(surfman::Error::Failed)?;
        // Some surfman backends fail to create the next surface while a GL error is pending.
        let pending_error = unsafe { data.gl.get_error() };
        debug_assert!(pending_error == gl::NO_ERROR || pending_error == CONTEXT_LOST);
        if pending_error != gl::NO_ERROR {
            warn!("Discarding GL error {pending_error:#x} before swapping {context_id:?}");
        }

        // Check to see if any of the current framebuffer bindings are the surface we're about
        // to swap out. If so, we'll have to reset them after destroying the surface.
        let framebuffer_rebinding_info =
            FramebufferRebindingInfo::detect(&data.device, &data.ctx, &data.gl);
        assert_no_gl_error(&data.gl);

        debug!("Getting swap chain for {:?}", context_id);
        let swap_chain = self
            .webrender_swap_chains
            .get(context_id)
            .ok_or(surfman::Error::Failed)?;

        // The page's renderbuffer, which is put back below: making a surface and making the
        // buffers that keep a drawing both bind others.
        let page_renderbuffer =
            NonZeroU32::new(unsafe { data.gl.get_parameter_i32(gl::RENDERBUFFER_BINDING) } as u32)
                .map(glow::NativeRenderbuffer);

        // Not surfman's `PreserveBuffer::Yes`: see `preserved_drawing`.
        if data.attributes.preserve_drawing_buffer {
            let surface = data
                .device
                .context_surface_info(&data.ctx)?
                .ok_or(surfman::Error::Failed)?;
            HeldDrawing::hold(
                &mut data.held_drawing,
                &data.gl,
                surface.framebuffer_object,
                surface.size,
            );
        }

        debug!("Swapping {:?}", context_id);
        if swap_fails {
            return Err(surfman::Error::Failed);
        }
        swap_chain.swap_buffers(&data.device, &mut data.ctx, PreserveBuffer::No)?;
        assert_no_gl_error(&data.gl);

        // Also for a drawing that is put back: the copy may fail. A surface that was used
        // before may have a `drawBuffers` of `NONE`, with which its colours are not cleared.
        debug!("Clearing {:?}", context_id);
        let alpha = data
            .state
            .requested_flags
            .contains(ContextAttributeFlags::ALPHA);
        let clear_color = [0.0, 0.0, 0.0, !alpha as i32 as f32];
        let surface = data
            .device
            .context_surface_info(&data.ctx)?
            .ok_or(surfman::Error::Failed)?
            .framebuffer_object;
        with_surface_color(&data.gl, gl::DRAW_FRAMEBUFFER, surface, None, || {
            if clear_fails {
                return Err(surfman::Error::Failed);
            }
            swap_chain.clear_surface(&data.device, &mut data.ctx, &data.gl, clear_color)
        })
        .0?;
        assert_no_gl_error(&data.gl);

        if let Some(drawing) = &data.held_drawing {
            drawing.put_back(&data.gl, surface);
        }

        // Rebind framebuffers as appropriate.
        debug!("Rebinding {:?}", context_id);
        framebuffer_rebinding_info.apply(&data.device, &data.ctx, &data.gl);
        unsafe {
            data.gl
                .bind_renderbuffer(gl::RENDERBUFFER, page_renderbuffer);
        }
        assert_no_gl_error(&data.gl);

        let SurfaceInfo {
            size,
            framebuffer_object,
            id,
            ..
        } = data
            .device
            .context_surface_info(&data.ctx)?
            .ok_or(surfman::Error::Failed)?;
        debug!(
            "... rebound framebuffer {:?}, new back buffer surface is {:?}",
            framebuffer_object, id
        );

        let has_alpha = data
            .state
            .requested_flags
            .contains(ContextAttributeFlags::ALPHA);
        Ok((size, has_alpha))
    }

    /// Which access mode to use
    fn surface_access(&self) -> SurfaceAccess {
        SurfaceAccess::GPUOnly
    }

    /// Gets a reference to a Context for a given WebGLContextId and makes it current if required.
    /// The error says that there is none: it is gone, or lost, also by this very call.
    pub(crate) fn make_current_if_needed(
        &mut self,
        context_id: WebGLContextId,
    ) -> Result<&GLContextData, String> {
        self.bind_if_needed(context_id)?;
        self.contexts
            .get(&context_id)
            .ok_or_else(|| "there is no such context".to_owned())
    }

    /// Gets a mutable reference to a GLContextWrapper for a WebGLContextId and makes it current if required.
    pub(crate) fn make_current_if_needed_mut(
        &mut self,
        context_id: WebGLContextId,
    ) -> Result<&mut GLContextData, String> {
        self.bind_if_needed(context_id)?;
        self.contexts
            .get_mut(&context_id)
            .ok_or_else(|| "there is no such context".to_owned())
    }

    /// [`Self::bind`], and the page is told if the context is lost by it.
    fn bind_if_needed(&mut self, context_id: WebGLContextId) -> Result<(), String> {
        self.bind(context_id)
            .inspect_err(|_| self.tell_of_lost_context(context_id))
    }

    /// Makes the context current if it is there and is not, and reads its reset status, also
    /// of one that stays current once [`RESET_STATUS_INTERVAL`] has passed. One that the driver
    /// does not make current, or that has met a reset, is lost. A reset may have hit this
    /// context alone, of which the engine's own context shows nothing.
    fn bind(&mut self, context_id: WebGLContextId) -> Result<(), String> {
        let Some(data) = self.contexts.get(&context_id) else {
            return Ok(());
        };
        let current = Some(context_id) == self.bound_context_id;
        if current &&
            data.status_read
                .get()
                .is_some_and(|read| read.elapsed() < RESET_STATUS_INTERVAL)
        {
            return Ok(());
        }
        let made_current = if current {
            Ok(())
        } else {
            self.driver_call(DriverCall::MakeCurrent, || {
                data.device.make_context_current(&data.ctx)
            })
        };
        let mut reset = None;
        if made_current.is_ok() &&
            let Some(reset_status) = data.reset_status
        {
            // SAFETY: the context that the function was taken from is current.
            let status = unsafe { reset_status() };
            data.status_read.set(Some(Instant::now()));
            if status != gl::NO_ERROR {
                reset = Some((status, data.made));
            }
        }
        let made = match reset {
            Some((status, made)) => {
                self.note_reset(made, status == gl::GUILTY_CONTEXT_RESET);
                Err(format!(
                    "the graphics device was reset (status {status:#x})"
                ))
            },
            None => made_current,
        };
        if let Err(error) = made {
            warn!("A WebGL context is lost: {error}");
            // The driver may have left any context current, or none.
            self.bound_context_id = None;
            if self.lose_context(context_id) {
                let _ = self.remove_webgl_context(context_id);
            }
            return Err(error);
        }
        self.bound_context_id = Some(context_id);
        Ok(())
    }

    /// Tell WebRender to invalidate any cached tiles for a given `WebGLContextId`
    /// when the underlying surface has changed e.g due to resize or buffer swap
    fn update_webrender_image_for_context(
        &mut self,
        context_id: WebGLContextId,
        size: Size2D<i32>,
        has_alpha: bool,
        canvas_epoch: Option<Epoch>,
    ) {
        let info = self.cached_context_info.get_mut(&context_id).unwrap();
        info.size = size;
        info.alpha = has_alpha;

        if let Some(image_key) = info.image_key {
            self.paint_api.update_image(
                image_key,
                info.image_descriptor(),
                info.external_image_data(context_id),
                canvas_epoch,
            );
        }
    }

    /// Gets the GLSL Version supported by a GLContext.
    fn get_glsl_version(gl: &Gl) -> WebGLSLVersion {
        let version = unsafe { gl.get_parameter_string(gl::SHADING_LANGUAGE_VERSION) };
        // Fomat used by SHADING_LANGUAGE_VERSION query : major.minor[.release] [vendor info]
        let mut values = version.split(&['.', ' '][..]);
        let major = values
            .next()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(1);
        let minor = values
            .next()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(20);

        WebGLSLVersion { major, minor }
    }

    fn handle_set_image_key(&mut self, context_id: WebGLContextId, image_key: ImageKey) {
        // The context may be lost: nothing here asks its device.
        let Some(info) = self.cached_context_info.get_mut(&context_id) else {
            self.paint_api.delete_image(image_key);
            return;
        };

        let image_data = info.external_image_data(context_id);
        info.set_image_key(&self.paint_api, image_key, image_data);
    }
}

/// Helper struct to store cached WebGLContext information.
struct WebGLContextInfo {
    image_key: Option<ImageKey>,
    size: Size2D<i32>,
    alpha: bool,
    image_buffer_kind: ImageBufferKind,
}

impl WebGLContextInfo {
    /// Helper function to create a `ImageData::External` instance.
    fn external_image_data(&self, context_id: WebGLContextId) -> SerializableImageData {
        // TODO(pcwalton): Add `GL_TEXTURE_EXTERNAL_OES`?
        let data = ExternalImageData {
            id: ExternalImageId(context_id.0),
            channel_index: 0,
            image_type: ExternalImageType::TextureHandle(self.image_buffer_kind),
            normalized_uvs: false,
        };
        SerializableImageData::External(data)
    }

    /// Give the context an image of its own in WebRender, in place of the one that it has. The
    /// new one is always added: the next swap of buffers updates it.
    fn set_image_key(
        &mut self,
        paint_api: &CrossProcessPaintApi,
        image_key: ImageKey,
        image_data: SerializableImageData,
    ) {
        if let Some(old_image_key) = self.image_key.replace(image_key) {
            paint_api.delete_image(old_image_key);
        }
        paint_api.add_image(image_key, self.image_descriptor(), image_data, false);
    }

    /// Helper function to create a `ImageDescriptor`.
    fn image_descriptor(&self) -> ImageDescriptor {
        let mut flags = ImageDescriptorFlags::empty();
        flags.set(ImageDescriptorFlags::IS_OPAQUE, !self.alpha);
        ImageDescriptor {
            size: DeviceIntSize::new(self.size.width, self.size.height),
            stride: None,
            format: ImageFormat::BGRA8,
            offset: 0,
            flags,
        }
    }
}

/// WebGL Commands Implementation
pub struct WebGLImpl;

impl WebGLImpl {
    pub fn apply(
        device: &Device,
        ctx: &Context,
        gl: &Gl,
        state: &mut GLState,
        attributes: &GLContextAttributes,
        command: WebGLCommand,
        _backtrace: WebGLCommandBacktrace,
    ) {
        // Ensure there are no pending GL errors from other parts of the pipeline.
        assert_no_gl_error(gl);

        match command {
            WebGLCommand::GetContextAttributes(ref sender) => sender.send_or_warn(*attributes),
            WebGLCommand::ActiveTexture(target) => unsafe { gl.active_texture(target) },
            WebGLCommand::AttachShader(program_id, shader_id) => unsafe {
                gl.attach_shader(program_id.glow(), shader_id.glow())
            },
            WebGLCommand::DetachShader(program_id, shader_id) => unsafe {
                gl.detach_shader(program_id.glow(), shader_id.glow())
            },
            WebGLCommand::BindAttribLocation(program_id, index, ref name) => unsafe {
                gl.bind_attrib_location(program_id.glow(), index, &to_name_in_compiled_shader(name))
            },
            WebGLCommand::BlendColor(r, g, b, a) => unsafe { gl.blend_color(r, g, b, a) },
            WebGLCommand::BlendEquation(mode) => unsafe { gl.blend_equation(mode) },
            WebGLCommand::BlendEquationSeparate(mode_rgb, mode_alpha) => unsafe {
                gl.blend_equation_separate(mode_rgb, mode_alpha)
            },
            WebGLCommand::BlendFunc(src, dest) => unsafe { gl.blend_func(src, dest) },
            WebGLCommand::BlendFuncSeparate(src_rgb, dest_rgb, src_alpha, dest_alpha) => unsafe {
                gl.blend_func_separate(src_rgb, dest_rgb, src_alpha, dest_alpha)
            },
            WebGLCommand::BufferData(buffer_type, ref data, usage) => {
                state.draws.buffer_data(gl, buffer_type, data, usage)
            },
            WebGLCommand::BufferSubData(buffer_type, offset, ref data) => {
                state.draws.buffer_sub_data(gl, buffer_type, offset, data)
            },
            WebGLCommand::CopyBufferSubData(src, dst, src_offset, dst_offset, size) => state
                .draws
                .copy_buffer_sub_data(gl, (src, dst), (src_offset, dst_offset), size),
            WebGLCommand::GetBufferSubData(buffer_type, offset, length, ref sender) => unsafe {
                // GL takes the range as 32-bit signed numbers. A range that does not fit is not
                // one that GL could map: a cast would turn it into another range, and the slice
                // below must be no longer than what GL mapped.
                let range = i32::try_from(offset).ok().zip(i32::try_from(length).ok());
                let ptr = match range {
                    Some((offset, length)) => {
                        gl.map_buffer_range(buffer_type, offset, length, gl::MAP_READ_BIT)
                    },
                    None => std::ptr::null_mut(),
                };
                if ptr.is_null() {
                    // GL refused the range (the script checks it, a process that has been taken
                    // over does not): nothing is mapped, so there is nothing to read or to
                    // unmap, and the answer is empty.
                    warn!("GetBufferSubData: GL mapped no range of {length} bytes at {offset}");
                    sender.send_or_warn(GenericSharedMemory::from_bytes(&[]));
                } else {
                    // The slice is as long as what GL mapped (`length` fits an `i32` here).
                    let mapped = range.map_or(0, |(_, length)| length as usize);
                    let data: &[u8] = slice::from_raw_parts(ptr as _, mapped);
                    let buffer = GenericSharedMemory::from_bytes(data);
                    sender.send_or_warn(buffer);
                    gl.unmap_buffer(buffer_type);
                }
            },
            WebGLCommand::Clear(mask) => {
                unsafe { gl.clear(mask) };
            },
            WebGLCommand::ClearColor(r, g, b, a) => {
                state.clear_color = (r, g, b, a);
                unsafe { gl.clear_color(r, g, b, a) };
            },
            WebGLCommand::ClearDepth(depth) => {
                let value = depth.clamp(0., 1.) as f64;
                state.depth_clear_value = value;
                unsafe { gl.clear_depth(value) }
            },
            WebGLCommand::ClearStencil(stencil) => {
                state.stencil_clear_value = stencil;
                unsafe { gl.clear_stencil(stencil) };
            },
            WebGLCommand::ColorMask(r, g, b, a) => {
                state.color_write_mask = [r, g, b, a];
                state.restore_alpha_invariant(gl);
            },
            WebGLCommand::CopyTexImage2D(
                target,
                level,
                internal_format,
                x,
                y,
                width,
                height,
                border,
            ) => unsafe {
                gl.copy_tex_image_2d(target, level, internal_format, x, y, width, height, border)
            },
            WebGLCommand::CopyTexSubImage2D(
                target,
                level,
                xoffset,
                yoffset,
                x,
                y,
                width,
                height,
            ) => unsafe {
                gl.copy_tex_sub_image_2d(target, level, xoffset, yoffset, x, y, width, height)
            },
            WebGLCommand::CullFace(mode) => unsafe { gl.cull_face(mode) },
            WebGLCommand::DepthFunc(func) => unsafe { gl.depth_func(func) },
            WebGLCommand::DepthMask(flag) => {
                state.depth_write_mask = flag;
                state.restore_depth_invariant(gl);
            },
            WebGLCommand::DepthRange(near, far) => unsafe {
                gl.depth_range(near.clamp(0., 1.) as f64, far.clamp(0., 1.) as f64)
            },
            WebGLCommand::Disable(cap) => match cap {
                gl::SCISSOR_TEST => {
                    state.scissor_test_enabled = false;
                    state.restore_scissor_invariant(gl);
                },
                gl::DEPTH_TEST => {
                    state.depth_test_enabled = false;
                    state.restore_depth_invariant(gl);
                },
                gl::STENCIL_TEST => {
                    state.stencil_test_enabled = false;
                    state.restore_stencil_invariant(gl);
                },
                _ => unsafe { gl.disable(cap) },
            },
            WebGLCommand::Enable(cap) => match cap {
                gl::SCISSOR_TEST => {
                    state.scissor_test_enabled = true;
                    state.restore_scissor_invariant(gl);
                },
                gl::DEPTH_TEST => {
                    state.depth_test_enabled = true;
                    state.restore_depth_invariant(gl);
                },
                gl::STENCIL_TEST => {
                    state.stencil_test_enabled = true;
                    state.restore_stencil_invariant(gl);
                },
                _ => unsafe { gl.enable(cap) },
            },
            WebGLCommand::FramebufferRenderbuffer(target, attachment, renderbuffertarget, rb) => {
                let attach = |attachment| unsafe {
                    gl.framebuffer_renderbuffer(
                        target,
                        attachment,
                        renderbuffertarget,
                        rb.map(WebGLRenderbufferId::glow),
                    )
                };
                if attachment == gl::DEPTH_STENCIL_ATTACHMENT {
                    attach(gl::DEPTH_ATTACHMENT);
                    attach(gl::STENCIL_ATTACHMENT);
                } else {
                    attach(attachment);
                }
            },
            WebGLCommand::FramebufferTexture2D(target, attachment, textarget, texture, level) => {
                let attach = |attachment| unsafe {
                    gl.framebuffer_texture_2d(
                        target,
                        attachment,
                        textarget,
                        state.usable_texture(texture),
                        level,
                    )
                };
                if attachment == gl::DEPTH_STENCIL_ATTACHMENT {
                    attach(gl::DEPTH_ATTACHMENT);
                    attach(gl::STENCIL_ATTACHMENT);
                } else {
                    attach(attachment)
                }
            },
            WebGLCommand::FrontFace(mode) => unsafe { gl.front_face(mode) },
            WebGLCommand::DisableVertexAttribArray(attrib_id) => {
                state.draws.enable_attribute(gl, attrib_id, false)
            },
            WebGLCommand::EnableVertexAttribArray(attrib_id) => {
                state.draws.enable_attribute(gl, attrib_id, true)
            },
            WebGLCommand::Hint(name, val) => unsafe { gl.hint(name, val) },
            WebGLCommand::LineWidth(width) => Self::line_width(gl, width),
            WebGLCommand::PixelStorei(name, val) => unsafe { gl.pixel_store_i32(name, val) },
            WebGLCommand::PolygonOffset(factor, units) => unsafe {
                gl.polygon_offset(factor, units)
            },
            WebGLCommand::ReadPixels(rect, format, pixel_type, ref sender) => {
                let alpha_mode = match (attributes.alpha, attributes.premultiplied_alpha) {
                    (true, premultiplied) => SnapshotAlphaMode::Transparent { premultiplied },
                    (false, _) => SnapshotAlphaMode::Opaque,
                };
                let Some(len) = read_pixels_len(format, pixel_type, rect.size) else {
                    // The script validates the format, the type and the rectangle; a process
                    // that has been taken over does not, and neither the unknown names nor a
                    // rectangle of billions of pixels may end the thread.
                    warn!(
                        "ReadPixels: refused {format:#x} {pixel_type:#x} {:?}",
                        rect.size
                    );
                    sender.send_or_warn((GenericSharedMemory::from_bytes(&[]), alpha_mode));
                    return;
                };
                let mut pixels = vec![0; len];
                let bound = Self::unbind_pixel_buffer(gl, gl::PIXEL_PACK_BUFFER);
                unsafe {
                    // We don't want any alignment padding on pixel rows.
                    gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
                    Self::reset_pack_layout(gl);
                    gl.read_pixels(
                        rect.origin.x as i32,
                        rect.origin.y as i32,
                        rect.size.width as i32,
                        rect.size.height as i32,
                        format,
                        pixel_type,
                        glow::PixelPackData::Slice(Some(&mut pixels)),
                    )
                };
                Self::rebind_pixel_buffer(gl, gl::PIXEL_PACK_BUFFER, bound);
                sender.send_or_warn((GenericSharedMemory::from_vec(pixels), alpha_mode));
            },
            WebGLCommand::ReadPixelsPP(rect, format, pixel_type, offset) => {
                let Some(offset) =
                    Self::offset_for_read_pixels(gl, rect.size, format, pixel_type, offset)
                else {
                    warn!("ReadPixelsPP: no buffer is bound that holds the pixels at {offset}");
                    return;
                };
                unsafe {
                    gl.read_pixels(
                        rect.origin.x,
                        rect.origin.y,
                        rect.size.width,
                        rect.size.height,
                        format,
                        pixel_type,
                        glow::PixelPackData::BufferOffset(offset),
                    );
                }
            },
            WebGLCommand::RenderbufferStorage(target, format, width, height) => unsafe {
                gl.renderbuffer_storage(target, format, width, height)
            },
            WebGLCommand::RenderbufferStorageMultisample(
                target,
                samples,
                format,
                width,
                height,
            ) => unsafe {
                gl.renderbuffer_storage_multisample(target, samples, format, width, height)
            },
            WebGLCommand::SampleCoverage(value, invert) => unsafe {
                gl.sample_coverage(value, invert)
            },
            WebGLCommand::Scissor(x, y, width, height) => {
                // FIXME(nox): Kinda unfortunate that some u32 values could
                // end up as negative numbers here, but I don't even think
                // that can happen in the real world.
                unsafe { gl.scissor(x, y, width as i32, height as i32) };
            },
            WebGLCommand::StencilFunc(func, ref_, mask) => {
                state.stencil_value_mask = (mask, mask);
                unsafe { gl.stencil_func(func, ref_, mask) }
            },
            WebGLCommand::StencilFuncSeparate(face, func, ref_, mask) => {
                if face != gl::BACK {
                    state.stencil_value_mask.0 = mask;
                }
                if face != gl::FRONT {
                    state.stencil_value_mask.1 = mask;
                }
                unsafe { gl.stencil_func_separate(face, func, ref_, mask) }
            },
            WebGLCommand::StencilMask(mask) => {
                state.stencil_write_mask = (mask, mask);
                state.restore_stencil_invariant(gl);
            },
            WebGLCommand::StencilMaskSeparate(face, mask) => {
                match face {
                    gl::FRONT => state.stencil_write_mask.0 = mask,
                    gl::BACK => state.stencil_write_mask.1 = mask,
                    gl::FRONT_AND_BACK => state.stencil_write_mask = (mask, mask),
                    _ => debug_assert!(
                        false,
                        "stencilMaskSeparate face {face:#x} should have been rejected by the DOM"
                    ),
                }
                state.restore_stencil_invariant(gl);
            },
            WebGLCommand::StencilOp(fail, zfail, zpass) => unsafe {
                gl.stencil_op(fail, zfail, zpass)
            },
            WebGLCommand::StencilOpSeparate(face, fail, zfail, zpass) => unsafe {
                gl.stencil_op_separate(face, fail, zfail, zpass)
            },
            WebGLCommand::GetRenderbufferParameter(target, pname, ref chan) => {
                Self::get_renderbuffer_parameter(gl, target, pname, chan)
            },
            WebGLCommand::CreateTransformFeedback(ref sender) => {
                let value = unsafe { gl.create_transform_feedback() }.ok();
                sender.send_or_warn(value.map(|ntf| ntf.0.get()).unwrap_or_default())
            },
            WebGLCommand::DeleteTransformFeedback(id) => {
                state.draws.delete_transform_feedback(gl, id)
            },
            WebGLCommand::IsTransformFeedback(id, ref sender) => {
                let value = NonZeroU32::new(id)
                    .map(|id| unsafe { gl.is_transform_feedback(NativeTransformFeedback(id)) })
                    .unwrap_or_default();
                sender.send_or_warn(value)
            },
            WebGLCommand::BindTransformFeedback(target, id) => {
                state.draws.bind_transform_feedback(gl, target, id)
            },
            WebGLCommand::BeginTransformFeedback(mode) => {
                state.draws.begin_transform_feedback(gl, mode)
            },
            WebGLCommand::EndTransformFeedback() => {
                state
                    .draws
                    .change_transform_feedback(gl, || unsafe { gl.end_transform_feedback() });
            },
            WebGLCommand::PauseTransformFeedback() => {
                state
                    .draws
                    .change_transform_feedback(gl, || unsafe { gl.pause_transform_feedback() });
            },
            WebGLCommand::ResumeTransformFeedback() => {
                state
                    .draws
                    .change_transform_feedback(gl, || unsafe { gl.resume_transform_feedback() });
            },
            WebGLCommand::GetTransformFeedbackVarying(program, index, ref sender) => {
                if let Some(ActiveTransformFeedback { size, tftype, name }) =
                    unsafe { gl.get_transform_feedback_varying(program.glow(), index) }
                {
                    // We need to split, because the name starts with '_u' prefix.
                    let name = from_name_in_compiled_shader(&name);
                    sender.send_or_warn((size, tftype, name));
                }
            },
            WebGLCommand::TransformFeedbackVaryings(program, ref varyings, buffer_mode) => {
                let varyings: Vec<String> = varyings
                    .iter()
                    .map(|varying| to_name_in_compiled_shader(varying))
                    .collect();
                let varyings_refs: Vec<&str> = varyings.iter().map(String::as_ref).collect();
                unsafe {
                    gl.transform_feedback_varyings(
                        program.glow(),
                        varyings_refs.as_slice(),
                        buffer_mode,
                    )
                };
            },
            WebGLCommand::GetFramebufferAttachmentParameter(
                target,
                attachment,
                pname,
                ref chan,
            ) => Self::get_framebuffer_attachment_parameter(gl, target, attachment, pname, chan),
            WebGLCommand::GetShaderPrecisionFormat(shader_type, precision_type, ref chan) => {
                Self::shader_precision_format(gl, shader_type, precision_type, chan)
            },
            WebGLCommand::GetExtensions(ref chan) => Self::get_extensions(gl, chan),
            WebGLCommand::GetFragDataLocation(program_id, ref name, ref sender) => {
                let location = unsafe {
                    gl.get_frag_data_location(program_id.glow(), &to_name_in_compiled_shader(name))
                };
                sender.send_or_warn(location);
            },
            WebGLCommand::GetUniformLocation(program_id, ref name, ref chan) => {
                Self::uniform_location(gl, program_id, name, chan)
            },
            WebGLCommand::CompileShader(shader_id, ref source, extensions) => {
                // The thread does not come here: another thread translates for it.
                let source = source.clone();
                let source = state.shaders.source(shader_id.glow(), source, extensions);
                let translated = source.and_then(|source| source.translate());
                Self::compile_shader(gl, shader_id, translated.as_deref())
            },
            WebGLCommand::CreateBuffer(ref chan) => {
                chan.send_or_warn(state.draws.create_buffer(gl))
            },
            WebGLCommand::CreateFramebuffer(ref chan) => Self::create_framebuffer(gl, chan),
            WebGLCommand::CreateRenderbuffer(ref chan) => Self::create_renderbuffer(gl, chan),
            WebGLCommand::CreateTexture(ref chan) => Self::create_texture(gl, chan),
            WebGLCommand::CreateProgram(ref chan) => Self::create_program(gl, state, chan),
            WebGLCommand::CreateShader(shader_type, ref chan) => {
                Self::create_shader(gl, state, shader_type, chan)
            },
            WebGLCommand::DeleteBuffer(id) => state.draws.delete_buffer(gl, id),
            WebGLCommand::DeleteFramebuffer(id) => {
                state.framebuffers.remove(&id.glow());
                unsafe { gl.delete_framebuffer(id.glow()) }
            },
            WebGLCommand::DeleteRenderbuffer(id) => unsafe { gl.delete_renderbuffer(id.glow()) },
            WebGLCommand::DeleteTexture(id) => {
                state.withdrawn_textures.remove(&id.glow());
                unsafe { gl.delete_texture(id.glow()) }
            },
            WebGLCommand::DeleteProgram(id) => unsafe { gl.delete_program(id.glow()) },
            WebGLCommand::DeleteShader(id) => unsafe { gl.delete_shader(id.glow()) },
            WebGLCommand::BindBuffer(target, id) => state.draws.bind_buffer(gl, target, id),
            WebGLCommand::BindFramebuffer(target, request) => {
                Self::bind_framebuffer(gl, target, request, ctx, device, state)
            },
            WebGLCommand::BindRenderbuffer(target, id) => unsafe {
                gl.bind_renderbuffer(target, id.map(WebGLRenderbufferId::glow))
            },
            WebGLCommand::BindTexture(target, id) => unsafe {
                gl.bind_texture(target, state.usable_texture(id))
            },
            WebGLCommand::BlitFrameBuffer(
                src_x0,
                src_y0,
                src_x1,
                src_y1,
                dst_x0,
                dst_y0,
                dst_x1,
                dst_y1,
                mask,
                filter,
                only,
            ) => Self::blit_framebuffer(
                gl,
                state,
                [src_x0, src_y0, src_x1, src_y1],
                [dst_x0, dst_y0, dst_x1, dst_y1],
                mask,
                filter,
                only,
            ),
            WebGLCommand::Uniform1f(uniform_id, v) => unsafe {
                gl.uniform_1_f32(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform1fv(uniform_id, ref v) => unsafe {
                gl.uniform_1_f32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform1i(uniform_id, v) => unsafe {
                gl.uniform_1_i32(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform1iv(uniform_id, ref v) => unsafe {
                gl.uniform_1_i32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform1ui(uniform_id, v) => unsafe {
                gl.uniform_1_u32(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform1uiv(uniform_id, ref v) => unsafe {
                gl.uniform_1_u32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform2f(uniform_id, x, y) => unsafe {
                gl.uniform_2_f32(native_uniform_location(uniform_id).as_ref(), x, y)
            },
            WebGLCommand::Uniform2fv(uniform_id, ref v) => unsafe {
                gl.uniform_2_f32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform2i(uniform_id, x, y) => unsafe {
                gl.uniform_2_i32(native_uniform_location(uniform_id).as_ref(), x, y)
            },
            WebGLCommand::Uniform2iv(uniform_id, ref v) => unsafe {
                gl.uniform_2_i32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform2ui(uniform_id, x, y) => unsafe {
                gl.uniform_2_u32(native_uniform_location(uniform_id).as_ref(), x, y)
            },
            WebGLCommand::Uniform2uiv(uniform_id, ref v) => unsafe {
                gl.uniform_2_u32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform3f(uniform_id, x, y, z) => unsafe {
                gl.uniform_3_f32(native_uniform_location(uniform_id).as_ref(), x, y, z)
            },
            WebGLCommand::Uniform3fv(uniform_id, ref v) => unsafe {
                gl.uniform_3_f32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform3i(uniform_id, x, y, z) => unsafe {
                gl.uniform_3_i32(native_uniform_location(uniform_id).as_ref(), x, y, z)
            },
            WebGLCommand::Uniform3iv(uniform_id, ref v) => unsafe {
                gl.uniform_3_i32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform3ui(uniform_id, x, y, z) => unsafe {
                gl.uniform_3_u32(native_uniform_location(uniform_id).as_ref(), x, y, z)
            },
            WebGLCommand::Uniform3uiv(uniform_id, ref v) => unsafe {
                gl.uniform_3_u32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform4f(uniform_id, x, y, z, w) => unsafe {
                gl.uniform_4_f32(native_uniform_location(uniform_id).as_ref(), x, y, z, w)
            },
            WebGLCommand::Uniform4fv(uniform_id, ref v) => unsafe {
                gl.uniform_4_f32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform4i(uniform_id, x, y, z, w) => unsafe {
                gl.uniform_4_i32(native_uniform_location(uniform_id).as_ref(), x, y, z, w)
            },
            WebGLCommand::Uniform4iv(uniform_id, ref v) => unsafe {
                gl.uniform_4_i32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::Uniform4ui(uniform_id, x, y, z, w) => unsafe {
                gl.uniform_4_u32(native_uniform_location(uniform_id).as_ref(), x, y, z, w)
            },
            WebGLCommand::Uniform4uiv(uniform_id, ref v) => unsafe {
                gl.uniform_4_u32_slice(native_uniform_location(uniform_id).as_ref(), v)
            },
            WebGLCommand::UniformMatrix2fv(uniform_id, ref v) => unsafe {
                gl.uniform_matrix_2_f32_slice(
                    native_uniform_location(uniform_id).as_ref(),
                    false,
                    v,
                )
            },
            WebGLCommand::UniformMatrix3fv(uniform_id, ref v) => unsafe {
                gl.uniform_matrix_3_f32_slice(
                    native_uniform_location(uniform_id).as_ref(),
                    false,
                    v,
                )
            },
            WebGLCommand::UniformMatrix4fv(uniform_id, ref v) => unsafe {
                gl.uniform_matrix_4_f32_slice(
                    native_uniform_location(uniform_id).as_ref(),
                    false,
                    v,
                )
            },
            WebGLCommand::UniformMatrix3x2fv(uniform_id, ref v) => unsafe {
                gl.uniform_matrix_3x2_f32_slice(
                    native_uniform_location(uniform_id).as_ref(),
                    false,
                    v,
                )
            },
            WebGLCommand::UniformMatrix4x2fv(uniform_id, ref v) => unsafe {
                gl.uniform_matrix_4x2_f32_slice(
                    native_uniform_location(uniform_id).as_ref(),
                    false,
                    v,
                )
            },
            WebGLCommand::UniformMatrix2x3fv(uniform_id, ref v) => unsafe {
                gl.uniform_matrix_2x3_f32_slice(
                    native_uniform_location(uniform_id).as_ref(),
                    false,
                    v,
                )
            },
            WebGLCommand::UniformMatrix4x3fv(uniform_id, ref v) => unsafe {
                gl.uniform_matrix_4x3_f32_slice(
                    native_uniform_location(uniform_id).as_ref(),
                    false,
                    v,
                )
            },
            WebGLCommand::UniformMatrix2x4fv(uniform_id, ref v) => unsafe {
                gl.uniform_matrix_2x4_f32_slice(
                    native_uniform_location(uniform_id).as_ref(),
                    false,
                    v,
                )
            },
            WebGLCommand::UniformMatrix3x4fv(uniform_id, ref v) => unsafe {
                gl.uniform_matrix_3x4_f32_slice(
                    native_uniform_location(uniform_id).as_ref(),
                    false,
                    v,
                )
            },
            WebGLCommand::ValidateProgram(program_id) => unsafe {
                gl.validate_program(program_id.glow())
            },
            WebGLCommand::VertexAttrib(attrib_id, x, y, z, w) => unsafe {
                gl.vertex_attrib_4_f32(attrib_id, x, y, z, w)
            },
            WebGLCommand::VertexAttribI(attrib_id, x, y, z, w) => unsafe {
                gl.vertex_attrib_4_i32(attrib_id, x, y, z, w)
            },
            WebGLCommand::VertexAttribU(attrib_id, x, y, z, w) => unsafe {
                gl.vertex_attrib_4_u32(attrib_id, x, y, z, w)
            },
            WebGLCommand::VertexAttribPointer2f(attrib_id, size, normalized, stride, offset) => {
                let format = (size, gl::FLOAT);
                state
                    .draws
                    .set_pointer(gl, attrib_id, format, stride, offset, || unsafe {
                        gl.vertex_attrib_pointer_f32(
                            attrib_id,
                            size,
                            gl::FLOAT,
                            normalized,
                            stride,
                            offset as _,
                        )
                    })
            },
            WebGLCommand::VertexAttribPointer(
                attrib_id,
                size,
                data_type,
                normalized,
                stride,
                offset,
            ) => {
                let format = (size, data_type);
                state
                    .draws
                    .set_pointer(gl, attrib_id, format, stride, offset, || unsafe {
                        gl.vertex_attrib_pointer_f32(
                            attrib_id,
                            size,
                            data_type,
                            normalized,
                            stride,
                            offset as _,
                        )
                    })
            },
            WebGLCommand::VertexAttribIPointer(attrib_id, size, data_type, stride, offset) => {
                let format = (size, data_type);
                state
                    .draws
                    .set_pointer(gl, attrib_id, format, stride, offset, || unsafe {
                        gl.vertex_attrib_pointer_i32(
                            attrib_id,
                            size,
                            data_type,
                            stride,
                            offset as _,
                        )
                    })
            },
            WebGLCommand::SetViewport(x, y, width, height) => unsafe {
                gl.viewport(x, y, width, height)
            },
            WebGLCommand::TexImage3D {
                target,
                level,
                internal_format,
                size,
                depth,
                format,
                data_type,
                effective_data_type,
                unpacking_alignment,
                alpha_treatment,
                y_axis_treatment,
                pixel_format,
                ref data,
            } => {
                let Some(pixels) = prepare_pixels(
                    format,
                    data_type,
                    size,
                    unpacking_alignment,
                    alpha_treatment,
                    y_axis_treatment,
                    pixel_format,
                    Cow::Borrowed(data),
                ) else {
                    debug!("the pixels cannot be made into what the upload names");
                    return;
                };
                let Some(pixels) = Self::upload_pixels(
                    format,
                    effective_data_type,
                    size,
                    depth,
                    unpacking_alignment,
                    pixels,
                ) else {
                    debug!("TexImage3D: the data is shorter than the texels it names");
                    return;
                };

                let bound = Self::unbind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER);
                unsafe {
                    gl.pixel_store_i32(gl::UNPACK_ALIGNMENT, unpacking_alignment as i32);
                    Self::reset_unpack_layout(gl);
                    gl.tex_image_3d(
                        target,
                        level as i32,
                        internal_format.as_gl_constant() as i32,
                        size.width as i32,
                        size.height as i32,
                        depth as i32,
                        0,
                        format.as_gl_constant(),
                        effective_data_type,
                        PixelUnpackData::Slice(Some(&pixels)),
                    );
                }
                Self::rebind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER, bound);
            },
            WebGLCommand::TexImage2D {
                target,
                level,
                internal_format,
                size,
                format,
                data_type,
                effective_data_type,
                unpacking_alignment,
                alpha_treatment,
                y_axis_treatment,
                pixel_format,
                ref data,
            } => {
                let Some(pixels) = prepare_pixels(
                    format,
                    data_type,
                    size,
                    unpacking_alignment,
                    alpha_treatment,
                    y_axis_treatment,
                    pixel_format,
                    Cow::Borrowed(data),
                ) else {
                    debug!("the pixels cannot be made into what the upload names");
                    return;
                };
                let Some(pixels) = Self::upload_pixels(
                    format,
                    effective_data_type,
                    size,
                    1,
                    unpacking_alignment,
                    pixels,
                ) else {
                    debug!("TexImage2D: the data is shorter than the texels it names");
                    return;
                };

                let bound = Self::unbind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER);
                unsafe {
                    gl.pixel_store_i32(gl::UNPACK_ALIGNMENT, unpacking_alignment as i32);
                    Self::reset_unpack_layout(gl);
                    gl.tex_image_2d(
                        target,
                        level as i32,
                        internal_format.as_gl_constant() as i32,
                        size.width as i32,
                        size.height as i32,
                        0,
                        format.as_gl_constant(),
                        effective_data_type,
                        PixelUnpackData::Slice(Some(&pixels)),
                    );
                }
                Self::rebind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER, bound);
            },
            WebGLCommand::TexImage2DPBO {
                target,
                level,
                internal_format,
                size,
                format,
                effective_data_type,
                unpacking_alignment,
                offset,
            } => {
                let Some(offset) = Self::offset_for_tex_image(
                    gl,
                    format,
                    effective_data_type,
                    size,
                    unpacking_alignment,
                    offset,
                ) else {
                    warn!("TexImage2DPBO: no buffer is bound that holds the texels at {offset}");
                    return;
                };
                unsafe {
                    gl.pixel_store_i32(gl::UNPACK_ALIGNMENT, unpacking_alignment as i32);
                    Self::reset_unpack_layout(gl);
                    gl.tex_image_2d(
                        target,
                        level as i32,
                        internal_format.as_gl_constant() as i32,
                        size.width as i32,
                        size.height as i32,
                        0,
                        format.as_gl_constant(),
                        effective_data_type,
                        PixelUnpackData::BufferOffset(offset),
                    );
                }
            },
            WebGLCommand::TexSubImage2D {
                target,
                level,
                xoffset,
                yoffset,
                size,
                format,
                data_type,
                effective_data_type,
                unpacking_alignment,
                alpha_treatment,
                y_axis_treatment,
                pixel_format,
                ref data,
            } => {
                let Some(pixels) = prepare_pixels(
                    format,
                    data_type,
                    size,
                    unpacking_alignment,
                    alpha_treatment,
                    y_axis_treatment,
                    pixel_format,
                    Cow::Borrowed(data),
                ) else {
                    debug!("the pixels cannot be made into what the upload names");
                    return;
                };
                let Some(pixels) = Self::upload_pixels(
                    format,
                    effective_data_type,
                    size,
                    1,
                    unpacking_alignment,
                    pixels,
                ) else {
                    debug!("TexSubImage2D: the data is shorter than the texels it names");
                    return;
                };

                let bound = Self::unbind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER);
                unsafe {
                    gl.pixel_store_i32(gl::UNPACK_ALIGNMENT, unpacking_alignment as i32);
                    Self::reset_unpack_layout(gl);
                    gl.tex_sub_image_2d(
                        target,
                        level as i32,
                        xoffset,
                        yoffset,
                        size.width as i32,
                        size.height as i32,
                        format.as_gl_constant(),
                        effective_data_type,
                        glow::PixelUnpackData::Slice(Some(&pixels)),
                    );
                }
                Self::rebind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER, bound);
            },
            WebGLCommand::CompressedTexImage2D {
                target,
                level,
                internal_format,
                size,
                ref data,
            } => {
                let bound = Self::unbind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER);
                unsafe {
                    gl.compressed_tex_image_2d(
                        target,
                        level as i32,
                        internal_format as i32,
                        size.width as i32,
                        size.height as i32,
                        0,
                        data.len() as i32,
                        data,
                    )
                };
                Self::rebind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER, bound);
            },
            WebGLCommand::CompressedTexSubImage2D {
                target,
                level,
                xoffset,
                yoffset,
                size,
                format,
                ref data,
            } => {
                let bound = Self::unbind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER);
                unsafe {
                    gl.compressed_tex_sub_image_2d(
                        target,
                        level,
                        xoffset,
                        yoffset,
                        size.width as i32,
                        size.height as i32,
                        format,
                        glow::CompressedPixelUnpackData::Slice(data),
                    )
                };
                Self::rebind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER, bound);
            },
            WebGLCommand::TexStorage2D(target, levels, internal_format, width, height) => {
                let size = (width, height, 1);
                Self::tex_storage(gl, state, 2, target, levels, internal_format, size)
            },
            WebGLCommand::TexStorage3D(target, levels, internal_format, width, height, depth) => {
                let size = (width, height, depth);
                Self::tex_storage(gl, state, 3, target, levels, internal_format, size)
            },
            WebGLCommand::Finish(ref sender) => Self::finish(gl, sender),
            WebGLCommand::Flush => unsafe { gl.flush() },
            WebGLCommand::GenerateMipmap(target) => unsafe { gl.generate_mipmap(target) },
            WebGLCommand::CreateVertexArray(ref chan) => {
                let id = Self::create_vertex_array(gl);
                if let Some(id) = id {
                    state.draws.vertex_array_created(id);
                }
                let _ = chan.send(id);
            },
            WebGLCommand::DeleteVertexArray(id) => state.draws.delete_vertex_array(gl, id),
            WebGLCommand::BindVertexArray(id) => state.draws.bind_vertex_array(gl, id),
            WebGLCommand::GetParameterBool(param, ref sender) => {
                let value = match param {
                    webgl::ParameterBool::DepthWritemask => state.depth_write_mask,
                    _ => unsafe { gl.get_parameter_bool(param as u32) },
                };
                sender.send_or_warn(value)
            },
            WebGLCommand::FenceSync(ref sender) => {
                // With no answer the script takes the context as lost, and so does the thread.
                match unsafe { gl.fence_sync(gl::SYNC_GPU_COMMANDS_COMPLETE, 0) } {
                    Ok(fence) if !fence.0.is_null() => sender.send_or_warn(state.syncs.add(fence)),
                    // glow answers `Ok` also for a fence that GL did not make.
                    _ => state.driver_gave_nothing = true,
                }
            },
            WebGLCommand::IsSync(sync_id, ref sender) => {
                let value = match state.syncs.get(sync_id) {
                    Some(fence) => unsafe { gl.is_sync(fence) },
                    None => false,
                };
                sender.send_or_warn(value);
            },
            WebGLCommand::ClientWaitSync(sync_id, flags, timeout, ref sender) => {
                let value = match (state.syncs.get(sync_id), client_wait_timeout(timeout)) {
                    (Some(fence), Some(timeout)) => unsafe {
                        gl.client_wait_sync(fence, flags, timeout)
                    },
                    (None, _) => gl::WAIT_FAILED,
                    (_, None) => {
                        warn!("ClientWaitSync: refused a wait of {timeout} ns");
                        gl::WAIT_FAILED
                    },
                };
                sender.send_or_warn(value);
            },
            WebGLCommand::WaitSync(sync_id, flags, timeout) => {
                if let Some(fence) = state.syncs.get(sync_id) {
                    unsafe { gl.wait_sync(fence, flags, timeout as u64) };
                }
            },
            WebGLCommand::GetSyncParameter(sync_id, param, ref sender) => {
                let value = match state.syncs.get(sync_id) {
                    Some(fence) => unsafe { gl.get_sync_parameter_i32(fence, param) },
                    None => 0,
                };
                sender.send_or_warn(value as u32);
            },
            WebGLCommand::DeleteSync(sync_id) => {
                if let Some(fence) = state.syncs.remove(sync_id) {
                    unsafe { gl.delete_sync(fence) };
                }
            },
            WebGLCommand::GetParameterBool4(param, ref sender) => {
                let value = match param {
                    webgl::ParameterBool4::ColorWritemask => state.color_write_mask,
                };
                sender.send_or_warn(value)
            },
            WebGLCommand::GetParameterInt(param, ref sender) => {
                // The core profiles used for WebGL 2 dropped the `*_BITS` queries.
                let webgl2 = state.webgl_version == WebGLVersion::WebGL2;
                let value = match param {
                    webgl::ParameterInt::AlphaBits if state.fake_no_alpha() => 0,
                    webgl::ParameterInt::DepthBits if state.fake_no_depth() => 0,
                    webgl::ParameterInt::StencilBits if state.fake_no_stencil() => 0,
                    webgl::ParameterInt::RedBits if webgl2 => Self::read_draw_framebuffer_bits(
                        gl,
                        gl::COLOR_ATTACHMENT0,
                        gl::FRAMEBUFFER_ATTACHMENT_RED_SIZE,
                    ),
                    webgl::ParameterInt::GreenBits if webgl2 => Self::read_draw_framebuffer_bits(
                        gl,
                        gl::COLOR_ATTACHMENT0,
                        gl::FRAMEBUFFER_ATTACHMENT_GREEN_SIZE,
                    ),
                    webgl::ParameterInt::BlueBits if webgl2 => Self::read_draw_framebuffer_bits(
                        gl,
                        gl::COLOR_ATTACHMENT0,
                        gl::FRAMEBUFFER_ATTACHMENT_BLUE_SIZE,
                    ),
                    webgl::ParameterInt::AlphaBits if webgl2 => Self::read_draw_framebuffer_bits(
                        gl,
                        gl::COLOR_ATTACHMENT0,
                        gl::FRAMEBUFFER_ATTACHMENT_ALPHA_SIZE,
                    ),
                    webgl::ParameterInt::DepthBits if webgl2 => Self::read_draw_framebuffer_bits(
                        gl,
                        gl::DEPTH_ATTACHMENT,
                        gl::FRAMEBUFFER_ATTACHMENT_DEPTH_SIZE,
                    ),
                    webgl::ParameterInt::StencilBits if webgl2 => Self::read_draw_framebuffer_bits(
                        gl,
                        gl::STENCIL_ATTACHMENT,
                        gl::FRAMEBUFFER_ATTACHMENT_STENCIL_SIZE,
                    ),
                    _ => unsafe { gl.get_parameter_i32(param as u32) },
                };
                sender.send_or_warn(value)
            },
            WebGLCommand::GetParameterUInt(param, ref sender) => {
                let value = match param {
                    webgl::ParameterUInt::StencilWritemask => state.stencil_write_mask.0,
                    webgl::ParameterUInt::StencilBackWritemask => state.stencil_write_mask.1,
                    webgl::ParameterUInt::StencilValueMask => state.stencil_value_mask.0,
                    webgl::ParameterUInt::StencilBackValueMask => state.stencil_value_mask.1,
                };
                sender.send_or_warn(value)
            },
            WebGLCommand::GetParameterInt2(param, ref sender) => {
                let mut value = [0; 2];
                unsafe {
                    gl.get_parameter_i32_slice(param as u32, &mut value);
                }
                sender.send_or_warn(value)
            },
            WebGLCommand::GetParameterInt4(param, ref sender) => {
                let mut value = [0; 4];
                unsafe {
                    gl.get_parameter_i32_slice(param as u32, &mut value);
                }
                sender.send_or_warn(value)
            },
            WebGLCommand::GetParameterFloat(param, ref sender) => {
                let mut value = [0.];
                unsafe {
                    gl.get_parameter_f32_slice(param as u32, &mut value);
                }
                sender.send_or_warn(value[0])
            },
            WebGLCommand::GetParameterFloat2(param, ref sender) => {
                let mut value = [0.; 2];
                unsafe {
                    gl.get_parameter_f32_slice(param as u32, &mut value);
                }
                sender.send_or_warn(value)
            },
            WebGLCommand::GetParameterFloat4(param, ref sender) => {
                let mut value = [0.; 4];
                unsafe {
                    gl.get_parameter_f32_slice(param as u32, &mut value);
                }
                sender.send_or_warn(value)
            },
            WebGLCommand::GetParameterString(param, ref sender) => {
                let value = match param {
                    webgl::ParameterString::UnmaskedVendor => state.gpu_name.vendor,
                    webgl::ParameterString::UnmaskedRenderer => state.gpu_name.renderer,
                };
                sender.send_or_warn(value.to_owned())
            },
            WebGLCommand::GetProgramValidateStatus(program, ref sender) => {
                sender.send_or_warn(unsafe { gl.get_program_validate_status(program.glow()) })
            },
            WebGLCommand::GetProgramActiveUniforms(program, ref sender) => {
                sender.send_or_warn(unsafe {
                    gl.get_program_parameter_i32(program.glow(), gl::ACTIVE_UNIFORMS)
                })
            },
            WebGLCommand::GetCurrentVertexAttrib(index, ref sender) => {
                let mut value = [0.; 4];
                unsafe {
                    gl.get_vertex_attrib_parameter_f32_slice(
                        index,
                        gl::CURRENT_VERTEX_ATTRIB,
                        &mut value,
                    );
                }
                sender.send_or_warn(value);
            },
            WebGLCommand::GetTexParameterFloat(target, param, ref sender) => {
                sender.send_or_warn(unsafe { gl.get_tex_parameter_f32(target, param as u32) });
            },
            WebGLCommand::GetTexParameterInt(target, param, ref sender) => {
                sender.send_or_warn(unsafe { gl.get_tex_parameter_i32(target, param as u32) });
            },
            WebGLCommand::GetTexParameterBool(target, param, ref sender) => {
                sender.send_or_warn(unsafe { gl.get_tex_parameter_i32(target, param as u32) } != 0);
            },
            WebGLCommand::GetInternalFormatIntVec(target, internal_format, param, ref sender) => {
                match param {
                    InternalFormatIntVec::Samples => {
                        let mut count = [0; 1];
                        unsafe {
                            gl.get_internal_format_i32_slice(
                                target,
                                internal_format,
                                gl::NUM_SAMPLE_COUNTS,
                                &mut count,
                            )
                        };
                        assert!(count[0] >= 0);

                        let mut values = vec![0; count[0] as usize];
                        unsafe {
                            gl.get_internal_format_i32_slice(
                                target,
                                internal_format,
                                param as u32,
                                &mut values,
                            )
                        };
                        sender.send_or_warn(values)
                    },
                }
            },
            WebGLCommand::TexParameteri(target, param, value) => unsafe {
                gl.tex_parameter_i32(target, param, value)
            },
            WebGLCommand::TexParameterf(target, param, value) => unsafe {
                gl.tex_parameter_f32(target, param, value)
            },
            WebGLCommand::LinkProgram(program_id, ref sender) => {
                let native = program_id.glow();
                let is_taken = unsafe { succeeds(gl, "LinkProgram", || gl.link_program(native)) };
                let info = Self::program_link_info(gl, program_id);
                if is_taken {
                    state.draws.program_linked(gl, program_id, &info);
                    if !info.linked {
                        Self::log_link_failure(gl, program_id);
                    }
                }
                sender.send_or_warn(info)
            },
            WebGLCommand::UseProgram(program_id) => state.draws.use_program(gl, program_id),
            WebGLCommand::DrawArrays { mode, first, count } => {
                let vertices = Vertices::Range { mode, first, count };
                if !state.draws.allows(gl, vertices, 1) {
                    return;
                }
                unsafe { gl.draw_arrays(mode, first, count) }
            },
            WebGLCommand::DrawArraysInstanced {
                mode,
                first,
                count,
                primcount,
            } => {
                let vertices = Vertices::Range { mode, first, count };
                if !state.draws.allows(gl, vertices, primcount) {
                    return;
                }
                unsafe { gl.draw_arrays_instanced(mode, first, count, primcount) }
            },
            WebGLCommand::DrawElements {
                mode,
                count,
                type_,
                offset,
            } => {
                let vertices = Vertices::Indexed {
                    count,
                    type_,
                    offset,
                };
                if !state.draws.allows(gl, vertices, 1) {
                    return;
                }
                unsafe { gl.draw_elements(mode, count, type_, offset as _) }
            },
            WebGLCommand::DrawElementsInstanced {
                mode,
                count,
                type_,
                offset,
                primcount,
            } => {
                let vertices = Vertices::Indexed {
                    count,
                    type_,
                    offset,
                };
                if !state.draws.allows(gl, vertices, primcount) {
                    return;
                }
                unsafe { gl.draw_elements_instanced(mode, count, type_, offset as i32, primcount) }
            },
            WebGLCommand::TakeDrawError(ref sender) => {
                sender.send_or_warn(state.draws.take_refusal())
            },
            WebGLCommand::VertexAttribDivisor { index, divisor } => {
                state.draws.set_divisor(gl, index, divisor)
            },
            WebGLCommand::GetUniformBool(program_id, loc, ref sender) => {
                let [value] = Self::uniform_i32(gl, program_id, loc);
                sender.send_or_warn(value != 0);
            },
            WebGLCommand::GetUniformBool2(program_id, loc, ref sender) => {
                let values = Self::uniform_i32(gl, program_id, loc);
                sender.send_or_warn(values.map(|value| value != 0));
            },
            WebGLCommand::GetUniformBool3(program_id, loc, ref sender) => {
                let values = Self::uniform_i32(gl, program_id, loc);
                sender.send_or_warn(values.map(|value| value != 0));
            },
            WebGLCommand::GetUniformBool4(program_id, loc, ref sender) => {
                let values = Self::uniform_i32(gl, program_id, loc);
                sender.send_or_warn(values.map(|value| value != 0));
            },
            WebGLCommand::GetUniformInt(program_id, loc, ref sender) => {
                let [value] = Self::uniform_i32(gl, program_id, loc);
                sender.send_or_warn(value);
            },
            WebGLCommand::GetUniformInt2(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_i32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformInt3(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_i32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformInt4(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_i32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformUint(program_id, loc, ref sender) => {
                let [value] = Self::uniform_u32(gl, program_id, loc);
                sender.send_or_warn(value);
            },
            WebGLCommand::GetUniformUint2(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_u32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformUint3(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_u32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformUint4(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_u32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformFloat(program_id, loc, ref sender) => {
                let [value] = Self::uniform_f32(gl, program_id, loc);
                sender.send_or_warn(value);
            },
            WebGLCommand::GetUniformFloat2(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_f32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformFloat3(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_f32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformFloat4(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_f32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformFloat9(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_f32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformFloat16(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_f32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformFloat2x3(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_f32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformFloat2x4(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_f32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformFloat3x2(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_f32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformFloat3x4(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_f32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformFloat4x2(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_f32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformFloat4x3(program_id, loc, ref sender) => {
                sender.send_or_warn(Self::uniform_f32(gl, program_id, loc));
            },
            WebGLCommand::GetUniformBlockIndex(program_id, ref name, ref sender) => {
                let name = to_name_in_compiled_shader(name);
                let index = unsafe { gl.get_uniform_block_index(program_id.glow(), &name) };
                // TODO(#34300): use Option<u32>
                sender.send_or_warn(index.unwrap_or(gl::INVALID_INDEX));
            },
            WebGLCommand::GetUniformIndices(program_id, ref names, ref sender) => {
                let names = names
                    .iter()
                    .map(|name| to_name_in_compiled_shader(name))
                    .collect::<Vec<_>>();
                let name_strs = names.iter().map(|name| name.as_str()).collect::<Vec<_>>();
                let indices = unsafe {
                    gl.get_uniform_indices(program_id.glow(), &name_strs)
                        .iter()
                        .map(|index| index.unwrap_or(gl::INVALID_INDEX))
                        .collect()
                };
                sender.send_or_warn(indices);
            },
            WebGLCommand::GetActiveUniforms(program_id, ref indices, pname, ref sender) => {
                let results =
                    unsafe { gl.get_active_uniforms_parameter(program_id.glow(), indices, pname) };
                sender.send_or_warn(results);
            },
            WebGLCommand::GetActiveUniformBlockName(program_id, block_idx, ref sender) => {
                let name =
                    unsafe { gl.get_active_uniform_block_name(program_id.glow(), block_idx) };
                sender.send_or_warn(name);
            },
            WebGLCommand::GetActiveUniformBlockParameter(
                program_id,
                block_idx,
                pname,
                ref sender,
            ) => {
                let size = match pname {
                    gl::UNIFORM_BLOCK_ACTIVE_UNIFORM_INDICES => unsafe {
                        gl.get_active_uniform_block_parameter_i32(
                            program_id.glow(),
                            block_idx,
                            gl::UNIFORM_BLOCK_ACTIVE_UNIFORMS,
                        ) as usize
                    },
                    _ => 1,
                };
                let mut result = vec![0; size];
                unsafe {
                    gl.get_active_uniform_block_parameter_i32_slice(
                        program_id.glow(),
                        block_idx,
                        pname,
                        &mut result,
                    )
                };
                sender.send_or_warn(result);
            },
            WebGLCommand::UniformBlockBinding(program_id, block_idx, block_binding) => state
                .draws
                .bind_uniform_block(gl, program_id, block_idx, block_binding),
            WebGLCommand::InitializeFramebuffer {
                ref colors,
                depth,
                stencil,
                ref cleared,
            } => cleared.send_or_warn(Self::initialize_framebuffer(
                gl, state, colors, depth, stencil,
            )),
            WebGLCommand::BeginQuery(target, query_id) => {
                unsafe { gl.begin_query(target, query_id.glow()) };
            },
            WebGLCommand::EndQuery(target) => {
                unsafe { gl.end_query(target) };
            },
            WebGLCommand::DeleteQuery(query_id) => {
                unsafe { gl.delete_query(query_id.glow()) };
            },
            WebGLCommand::GenerateQuery(ref sender) => {
                // TODO(#34300): use Option<WebGLQueryId>
                match unsafe { gl.create_query() } {
                    Ok(id) => sender.send_or_warn(WebGLQueryId::from_glow(id)),
                    Err(_) => state.driver_gave_nothing = true,
                }
            },
            WebGLCommand::GetQueryState(ref sender, query_id, pname) => {
                let value = unsafe { gl.get_query_parameter_u32(query_id.glow(), pname) };
                sender.send_or_warn(value)
            },
            WebGLCommand::GenerateSampler(ref sender) => match unsafe { gl.create_sampler() } {
                Ok(id) => sender.send_or_warn(WebGLSamplerId::from_glow(id)),
                Err(_) => state.driver_gave_nothing = true,
            },
            WebGLCommand::DeleteSampler(sampler_id) => {
                unsafe { gl.delete_sampler(sampler_id.glow()) };
            },
            WebGLCommand::BindSampler(unit, sampler_id) => {
                unsafe { gl.bind_sampler(unit, Some(sampler_id.glow())) };
            },
            WebGLCommand::SetSamplerParameterInt(sampler_id, pname, value) => {
                unsafe { gl.sampler_parameter_i32(sampler_id.glow(), pname, value) };
            },
            WebGLCommand::SetSamplerParameterFloat(sampler_id, pname, value) => {
                unsafe { gl.sampler_parameter_f32(sampler_id.glow(), pname, value) };
            },
            WebGLCommand::GetSamplerParameterInt(sampler_id, pname, ref sender) => {
                // `glow` has room for one value.
                let value = if webgl::is_webgl_sampler_parameter(pname) {
                    unsafe { gl.get_sampler_parameter_i32(sampler_id.glow(), pname) }
                } else {
                    warn!("GetSamplerParameterInt: WebGL has no parameter {pname:#x}");
                    0
                };
                sender.send_or_warn(value);
            },
            WebGLCommand::GetSamplerParameterFloat(sampler_id, pname, ref sender) => {
                // `glow` has room for one value.
                let value = if webgl::is_webgl_sampler_parameter(pname) {
                    unsafe { gl.get_sampler_parameter_f32(sampler_id.glow(), pname) }
                } else {
                    warn!("GetSamplerParameterFloat: WebGL has no parameter {pname:#x}");
                    0.
                };
                sender.send_or_warn(value);
            },
            WebGLCommand::BindBufferBase(target, index, id) => {
                state.draws.bind_indexed_buffer(gl, target, index, id, None)
            },
            WebGLCommand::BindBufferRange(target, index, id, offset, size) => state
                .draws
                .bind_indexed_buffer(gl, target, index, id, Some((offset, size))),
            WebGLCommand::ClearBufferfv(buffer, draw_buffer, ref value) => {
                if !webgl::clear_buffer_has_its_values(buffer, value.len()) {
                    warn!("ClearBufferfv: {} values for {buffer:#x}", value.len());
                    return;
                }
                unsafe { gl.clear_buffer_f32_slice(buffer, draw_buffer as u32, value) }
            },
            WebGLCommand::ClearBufferiv(buffer, draw_buffer, ref value) => {
                if !webgl::clear_buffer_has_its_values(buffer, value.len()) {
                    warn!("ClearBufferiv: {} values for {buffer:#x}", value.len());
                    return;
                }
                unsafe { gl.clear_buffer_i32_slice(buffer, draw_buffer as u32, value) }
            },
            WebGLCommand::ClearBufferuiv(buffer, draw_buffer, ref value) => {
                if !webgl::clear_buffer_has_its_values(buffer, value.len()) {
                    warn!("ClearBufferuiv: {} values for {buffer:#x}", value.len());
                    return;
                }
                unsafe { gl.clear_buffer_u32_slice(buffer, draw_buffer as u32, value) }
            },
            WebGLCommand::ClearBufferfi(buffer, draw_buffer, depth, stencil) => unsafe {
                gl.clear_buffer_depth_stencil(buffer, draw_buffer as u32, depth, stencil)
            },
            WebGLCommand::InvalidateFramebuffer(target, ref attachments) => unsafe {
                gl.invalidate_framebuffer(target, attachments)
            },
            WebGLCommand::InvalidateSubFramebuffer(target, ref attachments, x, y, w, h) => unsafe {
                gl.invalidate_sub_framebuffer(target, attachments, x, y, w, h)
            },
            WebGLCommand::FramebufferTextureLayer(target, attachment, tex_id, level, layer) => {
                let tex_id = state.usable_texture(tex_id);
                let attach = |attachment| unsafe {
                    gl.framebuffer_texture_layer(target, attachment, tex_id, level, layer)
                };

                if attachment == gl::DEPTH_STENCIL_ATTACHMENT {
                    attach(gl::DEPTH_ATTACHMENT);
                    attach(gl::STENCIL_ATTACHMENT);
                } else {
                    attach(attachment)
                }
            },
            WebGLCommand::ReadBuffer(buffer) => unsafe {
                gl.read_buffer(Self::default_framebuffer_color_buffer(buffer, ctx, device))
            },
            WebGLCommand::DrawBuffers(ref buffers) => {
                let buffers: Vec<_> = buffers
                    .iter()
                    .map(|&buffer| Self::default_framebuffer_color_buffer(buffer, ctx, device))
                    .collect();
                unsafe { gl.draw_buffers(&buffers) }
            },
        }

        // If debug asertions are enabled, then check the error state.
        #[cfg(debug_assertions)]
        {
            let error = unsafe { gl.get_error() };
            if error != gl::NO_ERROR {
                #[cfg(test)]
                state.first_error.get_or_insert(error);
                error!("Last GL operation failed: {:?}", command);
                if error == gl::INVALID_FRAMEBUFFER_OPERATION {
                    let framebuffer_bindings =
                        unsafe { gl.get_parameter_framebuffer(gl::DRAW_FRAMEBUFFER_BINDING) };
                    debug!(
                        "(thread {:?}) Current draw framebuffer binding: {:?}",
                        ::std::thread::current().id(),
                        framebuffer_bindings
                    );
                }
                #[cfg(feature = "webgl_backtrace")]
                {
                    error!("Backtrace from failed WebGL API:\n{}", _backtrace.backtrace);
                    if let Some(backtrace) = _backtrace.js_backtrace {
                        error!("JS backtrace from failed WebGL API:\n{}", backtrace);
                    }
                }
                // TODO(servo#30568) revert to panic!() once underlying bug is fixed
                log::warn!(
                    "debug assertion failed! Unexpected WebGL error: 0x{:x} ({}) [{:?}]",
                    error,
                    error,
                    command
                );
            }
        }
    }

    /// `offset`, if a buffer is bound to `target` and `len` bytes from there lie inside of it.
    /// With no buffer bound GL takes an offset for an address, and reads or writes the first
    /// process's memory at a place that the process chooses. GL is asked which buffer is bound
    /// and how long it is, not the process. `None` for the offset or the length is one that
    /// cannot be.
    fn offset_in_bound_buffer(
        gl: &Gl,
        target: u32,
        offset: Option<u64>,
        len: Option<u64>,
    ) -> Option<u32> {
        let binding = match target {
            gl::PIXEL_PACK_BUFFER => gl::PIXEL_PACK_BUFFER_BINDING,
            gl::PIXEL_UNPACK_BUFFER => gl::PIXEL_UNPACK_BUFFER_BINDING,
            _ => return None,
        };
        // The size of no buffer is a GL error, so the binding is looked at first.
        if unsafe { gl.get_parameter_i32(binding) } == 0 {
            return None;
        }
        let held = unsafe { gl.get_buffer_parameter_i32(target, gl::BUFFER_SIZE) };
        let (offset, held) = (offset?, u64::try_from(held).ok()?);
        if offset.checked_add(len?)? > held {
            return None;
        }
        u32::try_from(offset).ok()
    }

    /// `offset`, if a `ReadPixels` of `size` pixels into the buffer that is bound to
    /// PIXEL_PACK_BUFFER writes inside of it from there. The pack state counts, as the page set
    /// it.
    fn offset_for_read_pixels(
        gl: &Gl,
        size: Size2D<i32>,
        format: u32,
        pixel_type: u32,
        offset: usize,
    ) -> Option<u32> {
        let state = |name| u64::try_from(unsafe { gl.get_parameter_i32(name) }).ok();
        let len = packed_pixels_len(
            size,
            read_pixels_bytes_per_pixel(format, pixel_type)?,
            PackLayout {
                alignment: state(gl::PACK_ALIGNMENT)?,
                row_length: state(gl::PACK_ROW_LENGTH)?,
                skip_rows: state(gl::PACK_SKIP_ROWS)?,
                skip_pixels: state(gl::PACK_SKIP_PIXELS)?,
            },
        );
        Self::offset_in_bound_buffer(gl, gl::PIXEL_PACK_BUFFER, u64::try_from(offset).ok(), len)
    }

    /// `offset`, if an upload of `size` texels from the buffer that is bound to
    /// PIXEL_UNPACK_BUFFER reads inside of it from there.
    fn offset_for_tex_image(
        gl: &Gl,
        format: TexFormat,
        effective_data_type: u32,
        size: Size2D<u32>,
        alignment: u32,
        offset: i64,
    ) -> Option<u32> {
        let len = tex_upload_len(
            format,
            effective_data_type,
            size.width,
            size.height,
            1,
            alignment,
        );
        Self::offset_in_bound_buffer(gl, gl::PIXEL_UNPACK_BUFFER, u64::try_from(offset).ok(), len)
    }

    /// Unbind the buffer that is bound to `target` (PIXEL_PACK_BUFFER or PIXEL_UNPACK_BUFFER), if
    /// there is one, before GL is given an address of this process: with a buffer bound GL takes
    /// the address for an offset in it. The script refuses to read or upload with one bound; a
    /// process that has been taken over does not. [`Self::rebind_pixel_buffer`] puts it back.
    fn unbind_pixel_buffer(gl: &Gl, target: u32) -> Option<gl::NativeBuffer> {
        let binding = if target == gl::PIXEL_PACK_BUFFER {
            gl::PIXEL_PACK_BUFFER_BINDING
        } else {
            gl::PIXEL_UNPACK_BUFFER_BINDING
        };
        let bound = unsafe { gl.get_parameter_buffer(binding) };
        if bound.is_some() {
            unsafe { gl.bind_buffer(target, None) };
        }
        bound
    }

    fn rebind_pixel_buffer(gl: &Gl, target: u32, bound: Option<gl::NativeBuffer>) {
        if bound.is_some() {
            unsafe { gl.bind_buffer(target, bound) };
        }
    }

    /// The first `N` values of a uniform. The process names the location and the command, and
    /// they need not fit each other: see [`uniform_values`].
    fn uniform_i32<const N: usize>(gl: &Gl, program: WebGLProgramId, location: i32) -> [i32; N] {
        let location = NativeUniformLocation(location as u32);
        uniform_values(|room| unsafe { gl.get_uniform_i32(program.glow(), &location, room) })
    }

    fn uniform_u32<const N: usize>(gl: &Gl, program: WebGLProgramId, location: i32) -> [u32; N] {
        let location = NativeUniformLocation(location as u32);
        uniform_values(|room| unsafe { gl.get_uniform_u32(program.glow(), &location, room) })
    }

    fn uniform_f32<const N: usize>(gl: &Gl, program: WebGLProgramId, location: i32) -> [f32; N] {
        let location = NativeUniformLocation(location as u32);
        uniform_values(|room| unsafe { gl.get_uniform_f32(program.glow(), &location, room) })
    }

    /// Set the row length and the skips of GL's pack state to 0, so that a read into memory
    /// writes `width * height * bytes per pixel` bytes, which is what the vector that it reads
    /// into holds. The state is the process's to set (`PixelStorei`), and a row length of 65,536
    /// would make
    /// GL write 16 MiB into a vector of 16 KiB: the first process's memory (check 34,
    /// `docs/design/process-broker.md`). These names do not exist in OpenGL ES 2.
    ///
    /// # Safety
    /// The context of `gl` must be current.
    unsafe fn reset_pack_layout(gl: &Gl) {
        let version = gl.version();
        if version.is_embedded && version.major < 3 {
            return;
        }
        unsafe {
            gl.pixel_store_i32(gl::PACK_ROW_LENGTH, 0);
            gl.pixel_store_i32(gl::PACK_SKIP_ROWS, 0);
            gl.pixel_store_i32(gl::PACK_SKIP_PIXELS, 0);
        }
    }

    /// The same for the unpack state, before a texture upload from memory: GL reads as many bytes
    /// from the data as the row length, the image height and the skips make of the upload, which
    /// is more than the data holds if they are set (check 34). The script never sends them (it
    /// lays the data out itself); a process that was taken over can.
    ///
    /// # Safety
    /// The context of `gl` must be current.
    unsafe fn reset_unpack_layout(gl: &Gl) {
        let version = gl.version();
        if version.is_embedded && version.major < 3 {
            return;
        }
        unsafe {
            gl.pixel_store_i32(gl::UNPACK_ROW_LENGTH, 0);
            gl.pixel_store_i32(gl::UNPACK_IMAGE_HEIGHT, 0);
            gl.pixel_store_i32(gl::UNPACK_SKIP_ROWS, 0);
            gl.pixel_store_i32(gl::UNPACK_SKIP_PIXELS, 0);
            gl.pixel_store_i32(gl::UNPACK_SKIP_IMAGES, 0);
        }
    }

    /// The pixels that GL is given for an upload, made as long as GL reads (`tex_upload_len`), or
    /// `None` if the upload must not be made. GL reads that many bytes from the address whatever
    /// the length of what it is given, so the memory of the first process behind a short message
    /// would be read into a texture that the process can read back (check 34).
    ///
    /// What is shorter than the pixels of the texels themselves (the rows without their padding)
    /// is refused. What lacks only the padding of the rows (an image that was made RGB or alpha
    /// only, which is packed tight, for an alignment of 4) is made up with zeros, as it is what
    /// GL read past the end before.
    fn upload_pixels<'a>(
        format: TexFormat,
        effective_data_type: u32,
        size: Size2D<u32>,
        depth: u32,
        alignment: u32,
        mut pixels: Cow<'a, [u8]>,
    ) -> Option<Cow<'a, [u8]>> {
        let tight = tex_upload_len(
            format,
            effective_data_type,
            size.width,
            size.height,
            depth,
            1,
        )?;
        let wanted = tex_upload_len(
            format,
            effective_data_type,
            size.width,
            size.height,
            depth,
            alignment,
        )?;
        let held = pixels.len() as u64;
        if held < tight {
            return None;
        }
        if held < wanted {
            pixels.to_mut().resize(wanted as usize, 0);
        }
        Some(pixels)
    }

    fn line_width(gl: &Gl, width: f32) {
        // In OpenGL Core Profile >3.2, any non-1.0 value will generate INVALID_VALUE. That one is
        // expected, and an older error is not.
        if width == 1.0 {
            unsafe { gl.line_width(width) };
            return;
        }
        Self::clear_errors(gl, "LineWidth");
        unsafe { gl.line_width(width) };
        let error = unsafe { gl.get_error() };
        if !matches!(error, gl::NO_ERROR | gl::INVALID_VALUE) {
            warn!("LineWidth: discarding the GL error {error:#x}");
        }
    }

    /// `TexStorage2D` (`dimensions` is 2) or `TexStorage3D` (3): makes the texture and fills it
    /// with zeros. The numbers are the process's to write, and the zeros are uploaded for as many
    /// levels, images and rows as they name, on the thread that every page shares. So they are
    /// held against what GL takes before, and nothing is filled if GL has made no texture.
    ///
    /// A texture that could not be filled holds what was in the memory before, so no page gets to
    /// use it ([`Self::withdraw_texture`]).
    fn tex_storage(
        gl: &Gl,
        state: &mut GLState,
        dimensions: u8,
        target: u32,
        levels: u32,
        internal_format: TexFormat,
        size: (u32, u32, u32),
    ) {
        let (width, height, depth) = size;
        let allowed = webgl::tex_storage_is_sound(dimensions, target, levels, width, height, depth) &&
            Self::a_texture_may_be_as_large(gl, target, width, height, depth);
        // An error that is older, or of a limit that this GL does not know, is not the texture's.
        Self::clear_errors(gl, "TexStorage");
        if !allowed {
            warn!(
                "TexStorage{dimensions}D: refused {width} by {height} by {depth}, {levels} levels"
            );
            return;
        }
        let Some(layout) = TexelLayout::of(internal_format) else {
            warn!("TexStorage{dimensions}D: refused {internal_format:?}, which cannot be filled");
            return;
        };
        let format = internal_format.as_gl_constant();
        let (gl_levels, gl_width, gl_height) = (levels as i32, width as i32, height as i32);
        unsafe {
            if dimensions == 2 {
                gl.tex_storage_2d(target, gl_levels, format, gl_width, gl_height);
            } else {
                gl.tex_storage_3d(target, gl_levels, format, gl_width, gl_height, depth as i32);
            }
        }
        let error = unsafe { gl.get_error() };
        if error != gl::NO_ERROR {
            warn!("TexStorage{dimensions}D: GL made no texture ({error:#x})");
            return;
        }
        let started = Instant::now();
        let most_time = state.filling.left(started);
        let filled = Self::fill_texture(gl, target, layout, size, levels, 0, most_time);
        state.filling.spend(started.elapsed());
        if let Err(error) = filled {
            warn!(
                "TexStorage{dimensions}D: {internal_format:?}, {width} by {height} by {depth}, \
                 is not used, because it could not be filled with zeros: {error:?}"
            );
            Self::withdraw_texture(gl, state, target);
        }
    }

    /// Whether GL's limits allow a texture of this size for `target`.
    fn a_texture_may_be_as_large(
        gl: &Gl,
        target: u32,
        width: u32,
        height: u32,
        depth: u32,
    ) -> bool {
        let limit = |name| u32::try_from(unsafe { gl.get_parameter_i32(name) }).unwrap_or(0);
        let (size, layers) = match target {
            gl::TEXTURE_CUBE_MAP => (limit(gl::MAX_CUBE_MAP_TEXTURE_SIZE), 1),
            gl::TEXTURE_3D => {
                let size = limit(gl::MAX_3D_TEXTURE_SIZE);
                (size, size)
            },
            gl::TEXTURE_2D_ARRAY => (
                limit(gl::MAX_TEXTURE_SIZE),
                limit(gl::MAX_ARRAY_TEXTURE_LAYERS),
            ),
            _ => (limit(gl::MAX_TEXTURE_SIZE), 1),
        };
        width <= size && height <= size && depth <= layers
    }

    /// Forget GL's errors, and write each to the log: `before` is what must not take them for its
    /// own. The number is bounded, because a context that is lost can answer with an error for
    /// ever.
    fn clear_errors(gl: &Gl, before: &str) {
        for _ in 0..16 {
            let error = unsafe { gl.get_error() };
            if error == gl::NO_ERROR {
                return;
            }
            warn!("Discarding an older GL error {error:#x} before {before}");
        }
    }

    /// Fill every level and image of the texture that is bound to `target` with `byte`, which is 0
    /// but in the tests. WebGL requires the zeros of a texture that is made without data: a page
    /// would otherwise read what the memory held before.
    ///
    /// The zeros go up in bands of rows, of at most 1 MiB or one row each. The thread is every
    /// page's, so no band is begun once `most_time` is over, and the texture is then not filled.
    fn fill_texture(
        gl: &Gl,
        target: u32,
        layout: TexelLayout,
        size: (u32, u32, u32),
        levels: u32,
        byte: u8,
        most_time: Duration,
    ) -> Result<(), FillError> {
        // Temporarily unbind PIXEL_UNPACK_BUFFER if bound.
        let bound = Self::unbind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER);
        unsafe {
            gl.pixel_store_i32(gl::UNPACK_ALIGNMENT, 1);
            Self::reset_unpack_layout(gl);
        }
        let filled = Self::fill_levels(gl, target, layout, size, levels, byte, most_time);
        Self::rebind_pixel_buffer(gl, gl::PIXEL_UNPACK_BUFFER, bound);
        let error = unsafe { gl.get_error() };
        if error != gl::NO_ERROR {
            Self::clear_errors(gl, "the next command");
            return Err(FillError::Driver(error));
        }
        filled
    }

    fn fill_levels(
        gl: &Gl,
        target: u32,
        layout: TexelLayout,
        (width, height, depth): (u32, u32, u32),
        levels: u32,
        byte: u8,
        most_time: Duration,
    ) -> Result<(), FillError> {
        const MOST_BAND_BYTES: usize = 1024 * 1024;
        let started = Instant::now();
        let mut band = Vec::new();
        for level in 0..levels {
            let level_width = (width >> level).max(1);
            let level_height = (height >> level).max(1);
            let images = match target {
                gl::TEXTURE_CUBE_MAP => 6,
                gl::TEXTURE_3D => (depth >> level).max(1),
                _ => depth,
            };
            // A row of a compressed format is a row of blocks.
            let row_bytes = level_width.div_ceil(layout.side) as usize * layout.bytes;
            let rows = level_height.div_ceil(layout.side);
            let rows_in_band = (MOST_BAND_BYTES / row_bytes).clamp(1, rows as usize);
            if band.len() < rows_in_band * row_bytes {
                band.resize(rows_in_band * row_bytes, byte);
            }
            for image in 0..images {
                for row in (0..rows).step_by(rows_in_band) {
                    if started.elapsed() >= most_time {
                        return Err(FillError::TooLong);
                    }
                    let rows = (rows - row).min(rows_in_band as u32);
                    let y = row * layout.side;
                    let height = (rows * layout.side).min(level_height - y);
                    Self::upload_band(
                        gl,
                        target,
                        layout,
                        (level, image, y),
                        Size2D::new(level_width, height),
                        &band[..rows as usize * row_bytes],
                    );
                }
            }
        }
        Ok(())
    }

    /// One band of [`Self::fill_levels`]: `size` texels of an image of a level, from the row `y`
    /// on.
    fn upload_band(
        gl: &Gl,
        target: u32,
        layout: TexelLayout,
        (level, image, y): (u32, u32, u32),
        size: Size2D<u32>,
        data: &[u8],
    ) {
        let flat_target = if target == gl::TEXTURE_CUBE_MAP {
            gl::TEXTURE_CUBE_MAP_POSITIVE_X + image
        } else {
            target
        };
        let is_deep = matches!(target, gl::TEXTURE_3D | gl::TEXTURE_2D_ARRAY);
        let (level, image, y) = (level as i32, image as i32, y as i32);
        let (width, height, format) = (size.width as i32, size.height as i32, layout.format);
        unsafe {
            match (layout.data_type, is_deep) {
                (Some(data_type), true) => gl.tex_sub_image_3d(
                    target,
                    level,
                    0,
                    y,
                    image,
                    width,
                    height,
                    1,
                    format,
                    data_type,
                    PixelUnpackData::Slice(Some(data)),
                ),
                (Some(data_type), false) => gl.tex_sub_image_2d(
                    flat_target,
                    level,
                    0,
                    y,
                    width,
                    height,
                    format,
                    data_type,
                    PixelUnpackData::Slice(Some(data)),
                ),
                (None, true) => gl.compressed_tex_sub_image_3d(
                    target,
                    level,
                    0,
                    y,
                    image,
                    width,
                    height,
                    1,
                    format,
                    CompressedPixelUnpackData::Slice(data),
                ),
                (None, false) => gl.compressed_tex_sub_image_2d(
                    flat_target,
                    level,
                    0,
                    y,
                    width,
                    height,
                    format,
                    CompressedPixelUnpackData::Slice(data),
                ),
            }
        }
    }

    /// Take the texture that is bound to `target` away from the page, because it was not filled.
    /// It is unbound from every texture unit and taken out of every framebuffer, and
    /// [`GLState::usable_texture`] gives it to no later command. It is not deleted here: GL could
    /// then give its name to another texture, while the page still has this one.
    fn withdraw_texture(gl: &Gl, state: &mut GLState, target: u32) {
        let binding = match target {
            gl::TEXTURE_2D => gl::TEXTURE_BINDING_2D,
            gl::TEXTURE_CUBE_MAP => gl::TEXTURE_BINDING_CUBE_MAP,
            gl::TEXTURE_3D => gl::TEXTURE_BINDING_3D,
            _ => gl::TEXTURE_BINDING_2D_ARRAY,
        };
        unsafe {
            let Some(texture) = gl.get_parameter_texture(binding) else {
                return;
            };
            state.withdrawn_textures.insert(texture);

            let active_unit = gl.get_parameter_i32(gl::ACTIVE_TEXTURE) as u32;
            for unit in 0..gl.get_parameter_i32(gl::MAX_COMBINED_TEXTURE_IMAGE_UNITS) as u32 {
                gl.active_texture(gl::TEXTURE0 + unit);
                if gl.get_parameter_texture(binding) == Some(texture) {
                    gl.bind_texture(target, None);
                }
            }
            gl.active_texture(active_unit);

            let bound = gl.get_parameter_framebuffer(gl::DRAW_FRAMEBUFFER_BINDING);
            let colors = gl.get_parameter_i32(gl::MAX_COLOR_ATTACHMENTS) as u32;
            for framebuffer in &state.framebuffers {
                gl.bind_framebuffer(gl::DRAW_FRAMEBUFFER, Some(*framebuffer));
                for attachment in (0..colors)
                    .map(|color| gl::COLOR_ATTACHMENT0 + color)
                    .chain([gl::DEPTH_ATTACHMENT, gl::STENCIL_ATTACHMENT])
                {
                    let parameter = |name| {
                        gl.get_framebuffer_attachment_parameter_i32(
                            gl::DRAW_FRAMEBUFFER,
                            attachment,
                            name,
                        ) as u32
                    };
                    if parameter(gl::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE) == gl::TEXTURE &&
                        parameter(gl::FRAMEBUFFER_ATTACHMENT_OBJECT_NAME) == texture.0.get()
                    {
                        gl.framebuffer_texture_2d(
                            gl::DRAW_FRAMEBUFFER,
                            attachment,
                            gl::TEXTURE_2D,
                            None,
                            0,
                        );
                    }
                }
            }
            gl.bind_framebuffer(gl::DRAW_FRAMEBUFFER, bound);
        }
        Self::clear_errors(gl, "the next command");
    }

    /// Blit, and write the pixels in `only` and no others. The page's own scissor still counts.
    fn blit_framebuffer(
        gl: &Gl,
        state: &GLState,
        [src_x0, src_y0, src_x1, src_y1]: [i32; 4],
        [dst_x0, dst_y0, dst_x1, dst_y1]: [i32; 4],
        mask: u32,
        filter: u32,
        only: Option<Box2D<i32>>,
    ) {
        let blit = || unsafe {
            gl.blit_framebuffer(
                src_x0, src_y0, src_x1, src_y1, dst_x0, dst_y0, dst_x1, dst_y1, mask, filter,
            )
        };
        let Some(mut pixels) = only else {
            return blit();
        };
        let mut page = [0; 4];
        unsafe { gl.get_parameter_i32_slice(gl::SCISSOR_BOX, &mut page) };
        let [x, y, width, height] = page;
        if state.scissor_test_enabled {
            let end = Point2D::new(x.saturating_add(width), y.saturating_add(height));
            pixels = pixels.intersection_unchecked(&Box2D::new(Point2D::new(x, y), end));
        }
        if pixels.is_empty() {
            return;
        }
        let (min, max) = (pixels.min, pixels.max);
        unsafe {
            gl.enable(gl::SCISSOR_TEST);
            gl.scissor(
                min.x,
                min.y,
                max.x.saturating_sub(min.x),
                max.y.saturating_sub(min.y),
            );
            blit();
            gl.scissor(x, y, width, height);
        }
        state.restore_scissor_invariant(gl);
    }

    /// Clear attachments of the framebuffer that is bound for drawing, which were never written:
    /// the color attachments with these indices, the depth and the stencil. They are cleared
    /// whatever the page has set, and what it has set stays.
    ///
    /// Whether all of them are cleared now. If not, they may hold what was in the memory before.
    fn initialize_framebuffer(
        gl: &Gl,
        state: &GLState,
        colors: &[u32],
        depth: bool,
        stencil: bool,
    ) -> bool {
        // GL clears nothing in a framebuffer that is not complete, and only GL knows whether its
        // own is.
        let status = unsafe { gl.check_framebuffer_status(gl::FRAMEBUFFER) };
        if state.drawing_to_default_framebuffer || status != gl::FRAMEBUFFER_COMPLETE {
            warn!("InitializeFramebuffer: nothing is cleared, the status is {status:#x}");
            return false;
        }
        Self::clear_errors(gl, "InitializeFramebuffer");

        // WebGL 1 has one color attachment, which is always drawn to and never of integers, and
        // no `RASTERIZER_DISCARD`. Its context may not have the calls for the others.
        let is_webgl1 = state.webgl_version == WebGLVersion::WebGL1;
        let bits = [
            (is_webgl1 && !colors.is_empty(), gl::COLOR_BUFFER_BIT),
            (depth, gl::DEPTH_BUFFER_BIT),
            (stencil, gl::STENCIL_BUFFER_BIT),
        ]
        .iter()
        .fold(0, |bits, &(enabled, bit)| {
            bits | if enabled { bit } else { 0 }
        });

        unsafe {
            gl.disable(gl::SCISSOR_TEST);
            gl.color_mask(true, true, true, true);
            gl.clear_color(0., 0., 0., 0.);
            gl.depth_mask(true);
            gl.clear_depth(1.);
            gl.stencil_mask_separate(gl::FRONT, 0xFFFFFFFF);
            gl.stencil_mask_separate(gl::BACK, 0xFFFFFFFF);
            gl.clear_stencil(0);
        }
        let colors_are_cleared = if is_webgl1 {
            unsafe { gl.clear(bits) };
            true
        } else {
            unsafe {
                let discards = gl.is_enabled(gl::RASTERIZER_DISCARD);
                gl.disable(gl::RASTERIZER_DISCARD);
                gl.clear(bits);
                let colors_are_cleared = Self::clear_color_attachments(gl, colors);
                if discards {
                    gl.enable(gl::RASTERIZER_DISCARD);
                }
                colors_are_cleared
            }
        };
        state.restore_invariant(gl);

        let error = unsafe { gl.get_error() };
        if error != gl::NO_ERROR {
            warn!("InitializeFramebuffer: GL reports {error:#x}");
            Self::clear_errors(gl, "the next command");
        }
        colors_are_cleared && error == gl::NO_ERROR
    }

    /// Clear the color attachments with these indices to 0, also those that the page does not
    /// draw to. `glClear` would leave them out, and it is undefined for integers. Whether GL can
    /// draw to each of them.
    fn clear_color_attachments(gl: &Gl, colors: &[u32]) -> bool {
        if colors.is_empty() {
            return true;
        }
        let parameter = |name| unsafe { gl.get_parameter_i32(name) } as u32;
        let count = parameter(gl::MAX_DRAW_BUFFERS);
        if colors.iter().any(|color| *color >= count) {
            return false;
        }
        let of_the_page: Vec<u32> = (0..count)
            .map(|index| parameter(gl::DRAW_BUFFER0 + index))
            .collect();
        let cleared: Vec<u32> = (0..count)
            .map(|index| match colors.contains(&index) {
                true => gl::COLOR_ATTACHMENT0 + index,
                false => gl::NONE,
            })
            .collect();
        unsafe {
            gl.draw_buffers(&cleared);
            for index in (0..count).filter(|index| colors.contains(index)) {
                let component_type = gl.get_framebuffer_attachment_parameter_i32(
                    gl::FRAMEBUFFER,
                    gl::COLOR_ATTACHMENT0 + index,
                    gl::FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE,
                ) as u32;
                match component_type {
                    gl::INT => gl.clear_buffer_i32_slice(gl::COLOR, index, &[0; 4]),
                    gl::UNSIGNED_INT => gl.clear_buffer_u32_slice(gl::COLOR, index, &[0; 4]),
                    _ => gl.clear_buffer_f32_slice(gl::COLOR, index, &[0.; 4]),
                }
            }
            gl.draw_buffers(&of_the_page);
        }
        true
    }

    fn program_link_info(gl: &Gl, program: WebGLProgramId) -> ProgramLinkInfo {
        let linked = unsafe { gl.get_program_link_status(program.glow()) };
        if !linked {
            return ProgramLinkInfo {
                linked: false,
                active_attribs: vec![].into(),
                active_uniforms: vec![].into(),
                active_uniform_blocks: vec![].into(),
                transform_feedback_length: Default::default(),
                transform_feedback_mode: Default::default(),
            };
        }
        let num_active_attribs =
            unsafe { gl.get_program_parameter_i32(program.glow(), gl::ACTIVE_ATTRIBUTES) };
        let active_attribs = (0..num_active_attribs as u32)
            .filter_map(|i| {
                let active_attribute = unsafe { gl.get_active_attribute(program.glow(), i) }?;
                let name = &active_attribute.name;
                let location = if name.starts_with("gl_") {
                    None
                } else {
                    unsafe { gl.get_attrib_location(program.glow(), name) }
                };
                Some(ActiveAttribInfo {
                    name: from_name_in_compiled_shader(name),
                    size: active_attribute.size,
                    type_: active_attribute.atype,
                    location,
                })
            })
            .collect::<Vec<_>>()
            .into();

        let num_active_uniforms =
            unsafe { gl.get_program_parameter_i32(program.glow(), gl::ACTIVE_UNIFORMS) };
        let active_uniforms = (0..num_active_uniforms as u32)
            .filter_map(|i| {
                let active_uniform = unsafe { gl.get_active_uniform(program.glow(), i) }?;
                let is_array = active_uniform.name.ends_with("[0]");
                let active_uniform_name = active_uniform
                    .name
                    .strip_suffix("[0]")
                    .unwrap_or_else(|| &active_uniform.name);
                Some(ActiveUniformInfo {
                    base_name: from_name_in_compiled_shader(active_uniform_name).into(),
                    size: if is_array {
                        Some(active_uniform.size)
                    } else {
                        None
                    },
                    type_: active_uniform.utype,
                })
            })
            .collect::<Vec<_>>()
            .into();

        let num_active_uniform_blocks =
            unsafe { gl.get_program_parameter_i32(program.glow(), gl::ACTIVE_UNIFORM_BLOCKS) };
        let active_uniform_blocks = (0..num_active_uniform_blocks as u32)
            .map(|i| {
                let name = unsafe { gl.get_active_uniform_block_name(program.glow(), i) };
                let parameter = |name| unsafe {
                    gl.get_active_uniform_block_parameter_i32(program.glow(), i, name)
                };
                ActiveUniformBlockInfo {
                    name,
                    size: parameter(gl::UNIFORM_BLOCK_DATA_SIZE),
                    binding: parameter(gl::UNIFORM_BLOCK_BINDING).max(0).unsigned_abs(),
                }
            })
            .collect::<Vec<_>>()
            .into();

        let transform_feedback_length = unsafe {
            gl.get_program_parameter_i32(program.glow(), gl::TRANSFORM_FEEDBACK_VARYINGS)
        };
        let transform_feedback_mode = unsafe {
            gl.get_program_parameter_i32(program.glow(), gl::TRANSFORM_FEEDBACK_BUFFER_MODE)
        };

        ProgramLinkInfo {
            linked: true,
            active_attribs,
            active_uniforms,
            active_uniform_blocks,
            transform_feedback_length,
            transform_feedback_mode,
        }
    }

    fn finish(gl: &Gl, chan: &GenericSender<()>) {
        unsafe { gl.finish() };
        chan.send_or_warn(());
    }

    fn shader_precision_format(
        gl: &Gl,
        shader_type: u32,
        precision_type: u32,
        chan: &GenericSender<(i32, i32, i32)>,
    ) {
        let ShaderPrecisionFormat {
            range_min,
            range_max,
            precision,
        } = unsafe {
            gl.get_shader_precision_format(shader_type, precision_type)
                .unwrap_or_else(|| {
                    ShaderPrecisionFormat::common_desktop_hardware(
                        precision_type,
                        gl.version().is_embedded,
                    )
                })
        };
        chan.send_or_warn((range_min, range_max, precision));
    }

    /// This is an implementation of `getSupportedExtensions()` from
    /// <https://registry.khronos.org/webgl/specs/latest/1.0/#5.14>
    fn get_extensions(gl: &Gl, result_sender: &GenericSender<String>) {
        let _ = result_sender.send(gl.supported_extensions().iter().join(" "));
    }

    /// <https://www.khronos.org/registry/webgl/specs/latest/1.0/#5.14.6>
    fn get_framebuffer_attachment_parameter(
        gl: &Gl,
        target: u32,
        attachment: u32,
        pname: u32,
        chan: &GenericSender<i32>,
    ) {
        let parameter =
            unsafe { gl.get_framebuffer_attachment_parameter_i32(target, attachment, pname) };
        chan.send_or_warn(parameter);
    }

    /// Reads one component size of a draw framebuffer attachment, or 0 when
    /// nothing is attached, as OpenGL ES 3.0.6 §4.4.5 defines the `*_BITS` values.
    fn read_draw_framebuffer_bits(gl: &Gl, attachment: u32, pname: u32) -> i32 {
        unsafe {
            let object_type = gl.get_framebuffer_attachment_parameter_i32(
                gl::DRAW_FRAMEBUFFER,
                attachment,
                gl::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE,
            );
            if object_type as u32 == gl::NONE {
                return 0;
            }
            gl.get_framebuffer_attachment_parameter_i32(gl::DRAW_FRAMEBUFFER, attachment, pname)
        }
    }

    /// <https://www.khronos.org/registry/webgl/specs/latest/1.0/#5.14.7>
    fn get_renderbuffer_parameter(gl: &Gl, target: u32, pname: u32, chan: &GenericSender<i32>) {
        let parameter = unsafe { gl.get_renderbuffer_parameter_i32(target, pname) };
        chan.send_or_warn(parameter);
    }

    fn uniform_location(
        gl: &Gl,
        program_id: WebGLProgramId,
        name: &str,
        chan: &GenericSender<Option<i32>>,
    ) {
        let location = unsafe {
            gl.get_uniform_location(program_id.glow(), &to_name_in_compiled_shader(name))
        };
        // (#34300): replace this with WebGLUniformId
        chan.send_or_warn(location.map(|l| l.0 as i32));
    }

    /// The driver's own words for why a program did not link go to the browser's log. A page is
    /// not told them: their wording can tell which driver it is (issue #1757).
    fn log_link_failure(gl: &Gl, program_id: WebGLProgramId) {
        let log = unsafe { gl.get_program_info_log(program_id.glow()) };
        warn!("LinkProgram failed, the driver says: {log}");
    }

    fn create_framebuffer(gl: &Gl, chan: &GenericSender<Option<WebGLFramebufferId>>) {
        let framebuffer = unsafe { gl.create_framebuffer() }
            .ok()
            .map(WebGLFramebufferId::from_glow);
        chan.send_or_warn(framebuffer);
    }

    fn create_renderbuffer(gl: &Gl, chan: &GenericSender<Option<WebGLRenderbufferId>>) {
        let renderbuffer = unsafe { gl.create_renderbuffer() }
            .ok()
            .map(WebGLRenderbufferId::from_glow);
        chan.send_or_warn(renderbuffer);
    }

    fn create_texture(gl: &Gl, chan: &GenericSender<Option<WebGLTextureId>>) {
        let texture = unsafe { gl.create_texture() }
            .ok()
            .map(WebGLTextureId::from_glow);
        chan.send_or_warn(texture);
    }

    fn create_program(gl: &Gl, state: &mut GLState, chan: &GenericSender<Option<WebGLProgramId>>) {
        let program = unsafe { gl.create_program() }
            .ok()
            .map(WebGLProgramId::from_glow);
        if let Some(program) = program {
            state.draws.program_created(program);
        }
        chan.send_or_warn(program);
    }

    /// WebGL has vertex and fragment shaders only (#1158). Desktop GL has more kinds, and the
    /// script never asks for one of them.
    fn create_shader(
        gl: &Gl,
        state: &mut GLState,
        shader_type: u32,
        chan: &GenericSender<Option<WebGLShaderId>>,
    ) {
        let shader = if matches!(shader_type, gl::VERTEX_SHADER | gl::FRAGMENT_SHADER) {
            let shader = unsafe { gl.create_shader(shader_type) }.ok();
            if let Some(shader) = shader {
                state.shaders.created(shader, shader_type, |shader| unsafe {
                    gl.is_shader(shader)
                });
            }
            shader.map(WebGLShaderId::from_glow)
        } else {
            warn!("CreateShader: {shader_type:#x} is no kind of shader that WebGL has");
            None
        };
        chan.send_or_warn(shader);
    }

    fn create_vertex_array(gl: &Gl) -> Option<WebGLVertexArrayId> {
        let vao = unsafe { gl.create_vertex_array() }
            .ok()
            .map(WebGLVertexArrayId::from_glow);
        if vao.is_none() {
            let code = unsafe { gl.get_error() };
            warn!("Failed to create vertex array with error code {:x}", code);
        }
        vao
    }

    #[inline]
    fn bind_framebuffer(
        gl: &Gl,
        target: u32,
        request: WebGLFramebufferBindingRequest,
        ctx: &Context,
        device: &Device,
        state: &mut GLState,
    ) {
        let id = match request {
            WebGLFramebufferBindingRequest::Explicit(id) => Some(id.glow()),
            WebGLFramebufferBindingRequest::Default => {
                device
                    .context_surface_info(ctx)
                    .unwrap()
                    .expect("No surface attached!")
                    .framebuffer_object
            },
        };

        debug!("WebGLImpl::bind_framebuffer: {:?}", id);
        if let WebGLFramebufferBindingRequest::Explicit(id) = request {
            state.framebuffers.insert(id.glow());
        }
        unsafe { gl.bind_framebuffer(target, id) };

        if (target == gl::FRAMEBUFFER) || (target == gl::DRAW_FRAMEBUFFER) {
            state.drawing_to_default_framebuffer =
                request == WebGLFramebufferBindingRequest::Default;
            state.restore_invariant(gl);
        }
    }

    /// Maps a WebGL default framebuffer color buffer to its GL name: when the surface is backed
    /// by a framebuffer object, GL rejects `BACK` and uses `COLOR_ATTACHMENT0` for the color
    /// buffer.
    fn default_framebuffer_color_buffer(buffer: u32, ctx: &Context, device: &Device) -> u32 {
        if buffer != gl::BACK {
            return buffer;
        }
        let surface_info = device
            .context_surface_info(ctx)
            .expect("WebGL commands run with their context current")
            .expect("WebGL contexts are created with a surface attached");
        match surface_info.framebuffer_object {
            Some(_) => gl::COLOR_ATTACHMENT0,
            None => gl::BACK,
        }
    }

    /// Compile what ANGLE made of a page's shader. If that is nothing, the driver gets a source
    /// that is not valid, so that the shader does not keep one that it had before.
    fn compile_shader(gl: &Gl, shader_id: WebGLShaderId, translated: Option<&str>) {
        if translated.is_none() {
            warn!("CompileShader: there is no translation");
        }
        let translated = translated.unwrap_or("#error");
        debug!("Shader translated: {translated}");
        unsafe {
            gl.shader_source(shader_id.glow(), translated);
            gl.compile_shader(shader_id.glow());
        }
    }
}

/// ANGLE adds a `_u` prefix to variable names:
///
/// <https://chromium.googlesource.com/angle/angle/+/855d964bd0d05f6b2cb303f625506cf53d37e94f>
///
/// To avoid hard-coding this we would need to use the `sh::GetAttributes` and `sh::GetUniforms`
/// API to look up the `x.name` and `x.mappedName` members.
const ANGLE_NAME_PREFIX: &str = "_u";

/// Adds `_u` prefix to variable names
fn to_name_in_compiled_shader(s: &str) -> String {
    map_dot_separated(s, |s, mapped| {
        mapped.push_str(ANGLE_NAME_PREFIX);
        mapped.push_str(s);
    })
}

/// Removes `_u` prefix from variable names
fn from_name_in_compiled_shader(s: &str) -> String {
    map_dot_separated(s, |s, mapped| {
        mapped.push_str(if let Some(stripped) = s.strip_prefix(ANGLE_NAME_PREFIX) {
            stripped
        } else {
            s
        })
    })
}

fn map_dot_separated<F: Fn(&str, &mut String)>(s: &str, f: F) -> String {
    let mut iter = s.split('.');
    let mut mapped = String::new();
    f(iter.next().unwrap(), &mut mapped);
    for s in iter {
        mapped.push('.');
        f(s, &mut mapped);
    }
    mapped
}

/// Prepares the pixels of an upload (alpha, conversion of an image, flip), or `None` if they
/// cannot be made into what the upload names. The inputs come from a content process: a request
/// that the conversion does not have (`Unmultiply` of data that is no image, a format that is not
/// rgba8 or bgra8, an image whose length is no multiple of four, a (format, type) pair that the
/// conversion lacks, an alignment that GL does not take, data shorter than the rows of the
/// flip) was a panic, which ends the thread for every context that it serves (check 36).
#[expect(clippy::too_many_arguments)]
fn prepare_pixels(
    format: TexFormat,
    data_type: TexDataType,
    size: Size2D<u32>,
    unpacking_alignment: u32,
    alpha_treatment: Option<AlphaTreatment>,
    y_axis_treatment: YAxisTreatment,
    pixel_format: Option<PixelFormat>,
    mut pixels: Cow<[u8]>,
) -> Option<Cow<[u8]>> {
    if pixel_format.is_some() &&
        (!matches!(pixel_format, Some(PixelFormat::BGRA8 | PixelFormat::RGBA8)) ||
            !pixels.len().is_multiple_of(4))
    {
        return None;
    }
    match alpha_treatment {
        Some(AlphaTreatment::Premultiply) => {
            if pixel_format.is_some() {
                premultiply_inplace(TexFormat::RGBA, TexDataType::UnsignedByte, pixels.to_mut());
            } else {
                if matches!(
                    (format, data_type),
                    (TexFormat::RGBA, TexDataType::UnsignedByte)
                ) && !pixels.len().is_multiple_of(4)
                {
                    return None;
                }
                premultiply_inplace(format, data_type, pixels.to_mut());
            }
        },
        Some(AlphaTreatment::Unmultiply) => {
            // Only an image is unmultiplied: it is the one that was premultiplied.
            pixel_format?;
            unmultiply_inplace::<false>(pixels.to_mut());
        },
        None => {},
    }

    if let Some(pixel_format) = pixel_format {
        pixels = image_to_tex_image_data(pixel_format, format, data_type, pixels)?;
    }

    if y_axis_treatment == YAxisTreatment::Flipped {
        // FINISHME: Apply alpha conversion and Y-axis flipping in a single pass.
        pixels = flip_pixels_y(
            format,
            data_type,
            size.width as usize,
            size.height as usize,
            unpacking_alignment as usize,
            pixels,
        )?;
    }

    Some(pixels)
}

/// Translates an image in rgba8 (red in the first byte) format to
/// the format that was requested of TexImage.
fn image_to_tex_image_data<'a>(
    pixel_format: PixelFormat,
    format: TexFormat,
    data_type: TexDataType,
    mut pixels: Cow<'a, [u8]>,
) -> Option<Cow<'a, [u8]>> {
    // hint for vector allocation sizing.
    let pixel_count = pixels.len() / 4;

    match pixel_format {
        PixelFormat::BGRA8 => pixels::rgba8_byte_swap_colors_inplace(pixels.to_mut()),
        PixelFormat::RGBA8 => {},
        // `prepare_pixels` refused the others already.
        _ => return None,
    }

    Some(match (format, data_type) {
        (TexFormat::RGBA, TexDataType::UnsignedByte) |
        (TexFormat::RGBAInteger, TexDataType::UnsignedByte) => pixels,
        (TexFormat::RGB, TexDataType::UnsignedByte) |
        (TexFormat::RGBInteger, TexDataType::UnsignedByte) => {
            let mut pixels = pixels.into_owned();
            for i in 0..pixel_count {
                let rgb = {
                    let rgb = &pixels[i * 4..i * 4 + 3];
                    [rgb[0], rgb[1], rgb[2]]
                };
                pixels[i * 3..i * 3 + 3].copy_from_slice(&rgb);
            }
            pixels.truncate(pixel_count * 3);
            Cow::Owned(pixels)
        },
        (TexFormat::Alpha, TexDataType::UnsignedByte) => {
            let mut pixels = pixels.into_owned();
            for i in 0..pixel_count {
                let p = pixels[i * 4 + 3];
                pixels[i] = p;
            }
            pixels.truncate(pixel_count);
            Cow::Owned(pixels)
        },
        (TexFormat::Luminance, TexDataType::UnsignedByte) |
        (TexFormat::Red, TexDataType::UnsignedByte) |
        (TexFormat::RedInteger, TexDataType::UnsignedByte) => {
            let mut pixels = pixels.into_owned();
            for i in 0..pixel_count {
                let p = pixels[i * 4];
                pixels[i] = p;
            }
            pixels.truncate(pixel_count);
            Cow::Owned(pixels)
        },
        (TexFormat::LuminanceAlpha, TexDataType::UnsignedByte) => {
            let mut pixels = pixels.into_owned();
            for i in 0..pixel_count {
                let (lum, a) = {
                    let rgba = &pixels[i * 4..i * 4 + 4];
                    (rgba[0], rgba[3])
                };
                pixels[i * 2] = lum;
                pixels[i * 2 + 1] = a;
            }
            pixels.truncate(pixel_count * 2);
            Cow::Owned(pixels)
        },
        (TexFormat::RG, TexDataType::UnsignedByte) |
        (TexFormat::RGInteger, TexDataType::UnsignedByte) => {
            let mut pixels = pixels.into_owned();
            for i in 0..pixel_count {
                let (r, g) = {
                    let rgba = &pixels[i * 4..i * 4 + 4];
                    (rgba[0], rgba[1])
                };
                pixels[i * 2] = r;
                pixels[i * 2 + 1] = g;
            }
            pixels.truncate(pixel_count * 2);
            Cow::Owned(pixels)
        },
        (TexFormat::RGBA, TexDataType::UnsignedShort4444) => {
            let mut pixels = pixels.into_owned();
            for i in 0..pixel_count {
                let p = {
                    let rgba = &pixels[i * 4..i * 4 + 4];
                    ((rgba[0] as u16 & 0xf0) << 8) |
                        ((rgba[1] as u16 & 0xf0) << 4) |
                        (rgba[2] as u16 & 0xf0) |
                        ((rgba[3] as u16 & 0xf0) >> 4)
                };
                NativeEndian::write_u16(&mut pixels[i * 2..i * 2 + 2], p);
            }
            pixels.truncate(pixel_count * 2);
            Cow::Owned(pixels)
        },
        (TexFormat::RGBA, TexDataType::UnsignedShort5551) => {
            let mut pixels = pixels.into_owned();
            for i in 0..pixel_count {
                let p = {
                    let rgba = &pixels[i * 4..i * 4 + 4];
                    ((rgba[0] as u16 & 0xf8) << 8) |
                        ((rgba[1] as u16 & 0xf8) << 3) |
                        ((rgba[2] as u16 & 0xf8) >> 2) |
                        ((rgba[3] as u16) >> 7)
                };
                NativeEndian::write_u16(&mut pixels[i * 2..i * 2 + 2], p);
            }
            pixels.truncate(pixel_count * 2);
            Cow::Owned(pixels)
        },
        (TexFormat::RGB, TexDataType::UnsignedShort565) => {
            let mut pixels = pixels.into_owned();
            for i in 0..pixel_count {
                let p = {
                    let rgb = &pixels[i * 4..i * 4 + 3];
                    ((rgb[0] as u16 & 0xf8) << 8) |
                        ((rgb[1] as u16 & 0xfc) << 3) |
                        ((rgb[2] as u16 & 0xf8) >> 3)
                };
                NativeEndian::write_u16(&mut pixels[i * 2..i * 2 + 2], p);
            }
            pixels.truncate(pixel_count * 2);
            Cow::Owned(pixels)
        },
        // The packed `_REV` types hold the first component in the lowest bits.
        (TexFormat::RGBA, TexDataType::UnsignedInt2101010Rev) => {
            for rgba8 in pixels.to_mut().chunks_mut(4) {
                let p = rescale_unorm8(rgba8[0], 10) |
                    (rescale_unorm8(rgba8[1], 10) << 10) |
                    (rescale_unorm8(rgba8[2], 10) << 20) |
                    (rescale_unorm8(rgba8[3], 2) << 30);
                NativeEndian::write_u32(rgba8, p);
            }
            pixels
        },
        (TexFormat::RGB, TexDataType::UnsignedInt10f11f11fRev) => {
            for rgba8 in pixels.to_mut().chunks_mut(4) {
                let p = unorm8_to_ufloat_bits(rgba8[0], 6) |
                    (unorm8_to_ufloat_bits(rgba8[1], 6) << 11) |
                    (unorm8_to_ufloat_bits(rgba8[2], 5) << 22);
                NativeEndian::write_u32(rgba8, p);
            }
            pixels
        },
        (TexFormat::RGBA, TexDataType::Float) => {
            let mut rgbaf32 = Vec::<u8>::with_capacity(pixel_count * 16);
            for rgba8 in pixels.chunks(4) {
                rgbaf32
                    .write_f32::<NativeEndian>(unorm8_to_float(rgba8[0]))
                    .unwrap();
                rgbaf32
                    .write_f32::<NativeEndian>(unorm8_to_float(rgba8[1]))
                    .unwrap();
                rgbaf32
                    .write_f32::<NativeEndian>(unorm8_to_float(rgba8[2]))
                    .unwrap();
                rgbaf32
                    .write_f32::<NativeEndian>(unorm8_to_float(rgba8[3]))
                    .unwrap();
            }
            Cow::Owned(rgbaf32)
        },

        (TexFormat::RGB, TexDataType::Float) => {
            let mut rgbf32 = Vec::<u8>::with_capacity(pixel_count * 12);
            for rgba8 in pixels.chunks(4) {
                rgbf32
                    .write_f32::<NativeEndian>(unorm8_to_float(rgba8[0]))
                    .unwrap();
                rgbf32
                    .write_f32::<NativeEndian>(unorm8_to_float(rgba8[1]))
                    .unwrap();
                rgbf32
                    .write_f32::<NativeEndian>(unorm8_to_float(rgba8[2]))
                    .unwrap();
            }
            Cow::Owned(rgbf32)
        },

        (TexFormat::Alpha, TexDataType::Float) => {
            for rgba8 in pixels.to_mut().chunks_mut(4) {
                let p = unorm8_to_float(rgba8[3]);
                NativeEndian::write_f32(rgba8, p);
            }
            pixels
        },

        (TexFormat::Luminance, TexDataType::Float) | (TexFormat::Red, TexDataType::Float) => {
            for rgba8 in pixels.to_mut().chunks_mut(4) {
                let p = unorm8_to_float(rgba8[0]);
                NativeEndian::write_f32(rgba8, p);
            }
            pixels
        },

        (TexFormat::LuminanceAlpha, TexDataType::Float) => {
            let mut data = Vec::<u8>::with_capacity(pixel_count * 8);
            for rgba8 in pixels.chunks(4) {
                data.write_f32::<NativeEndian>(unorm8_to_float(rgba8[0]))
                    .unwrap();
                data.write_f32::<NativeEndian>(unorm8_to_float(rgba8[3]))
                    .unwrap();
            }
            Cow::Owned(data)
        },

        (TexFormat::RG, TexDataType::Float) => {
            let mut data = Vec::<u8>::with_capacity(pixel_count * 8);
            for rgba8 in pixels.chunks(4) {
                data.write_f32::<NativeEndian>(unorm8_to_float(rgba8[0]))
                    .expect("Writing to a Vec cannot fail");
                data.write_f32::<NativeEndian>(unorm8_to_float(rgba8[1]))
                    .expect("Writing to a Vec cannot fail");
            }
            Cow::Owned(data)
        },

        (TexFormat::RGBA, TexDataType::HalfFloat) => {
            let mut rgbaf16 = Vec::<u8>::with_capacity(pixel_count * 8);
            for rgba8 in pixels.chunks(4) {
                rgbaf16
                    .write_u16::<NativeEndian>(f16::from_f32(unorm8_to_float(rgba8[0])).to_bits())
                    .unwrap();
                rgbaf16
                    .write_u16::<NativeEndian>(f16::from_f32(unorm8_to_float(rgba8[1])).to_bits())
                    .unwrap();
                rgbaf16
                    .write_u16::<NativeEndian>(f16::from_f32(unorm8_to_float(rgba8[2])).to_bits())
                    .unwrap();
                rgbaf16
                    .write_u16::<NativeEndian>(f16::from_f32(unorm8_to_float(rgba8[3])).to_bits())
                    .unwrap();
            }
            Cow::Owned(rgbaf16)
        },

        (TexFormat::RGB, TexDataType::HalfFloat) => {
            let mut rgbf16 = Vec::<u8>::with_capacity(pixel_count * 6);
            for rgba8 in pixels.chunks(4) {
                rgbf16
                    .write_u16::<NativeEndian>(f16::from_f32(unorm8_to_float(rgba8[0])).to_bits())
                    .unwrap();
                rgbf16
                    .write_u16::<NativeEndian>(f16::from_f32(unorm8_to_float(rgba8[1])).to_bits())
                    .unwrap();
                rgbf16
                    .write_u16::<NativeEndian>(f16::from_f32(unorm8_to_float(rgba8[2])).to_bits())
                    .unwrap();
            }
            Cow::Owned(rgbf16)
        },
        (TexFormat::Alpha, TexDataType::HalfFloat) => {
            let mut pixels = pixels.into_owned();
            for i in 0..pixel_count {
                let p = f16::from_f32(unorm8_to_float(pixels[i * 4 + 3])).to_bits();
                NativeEndian::write_u16(&mut pixels[i * 2..i * 2 + 2], p);
            }
            pixels.truncate(pixel_count * 2);
            Cow::Owned(pixels)
        },
        (TexFormat::Luminance, TexDataType::HalfFloat) |
        (TexFormat::Red, TexDataType::HalfFloat) => {
            let mut pixels = pixels.into_owned();
            for i in 0..pixel_count {
                let p = f16::from_f32(unorm8_to_float(pixels[i * 4])).to_bits();
                NativeEndian::write_u16(&mut pixels[i * 2..i * 2 + 2], p);
            }
            pixels.truncate(pixel_count * 2);
            Cow::Owned(pixels)
        },
        (TexFormat::LuminanceAlpha, TexDataType::HalfFloat) => {
            for rgba8 in pixels.to_mut().chunks_mut(4) {
                let lum = f16::from_f32(unorm8_to_float(rgba8[0])).to_bits();
                let a = f16::from_f32(unorm8_to_float(rgba8[3])).to_bits();
                NativeEndian::write_u16(&mut rgba8[0..2], lum);
                NativeEndian::write_u16(&mut rgba8[2..4], a);
            }
            pixels
        },
        (TexFormat::RG, TexDataType::HalfFloat) => {
            for rgba8 in pixels.to_mut().chunks_mut(4) {
                let r = f16::from_f32(unorm8_to_float(rgba8[0])).to_bits();
                let g = f16::from_f32(unorm8_to_float(rgba8[1])).to_bits();
                NativeEndian::write_u16(&mut rgba8[0..2], r);
                NativeEndian::write_u16(&mut rgba8[2..4], g);
            }
            pixels
        },

        // Validation should have ensured that we only hit the above cases, but the pair is
        // the process's to name: the upload is refused (check 36).
        _ => return None,
    })
}

/// Converts an 8-bit normalized value to a float in `0.0..=1.0`.
fn unorm8_to_float(value: u8) -> f32 {
    value as f32 / u8::MAX as f32
}

/// Rescales an 8-bit normalized value to `bits` bits, rounded to nearest.
fn rescale_unorm8(value: u8, bits: u32) -> u32 {
    let max = u8::MAX as u32;
    (value as u32 * ((1 << bits) - 1) + max / 2) / max
}

/// Encodes an 8-bit normalized value as an unsigned float with the half-float exponent and
/// `mantissa_bits` mantissa bits, rounded to nearest.
fn unorm8_to_ufloat_bits(value: u8, mantissa_bits: u32) -> u32 {
    let half = f16::from_f32(unorm8_to_float(value)).to_bits() as u32;
    let dropped_bits = f16::MANTISSA_DIGITS - 1 - mantissa_bits;
    (half + (1 << (dropped_bits - 1))) >> dropped_bits
}

fn premultiply_inplace(format: TexFormat, data_type: TexDataType, pixels: &mut [u8]) {
    match (format, data_type) {
        (TexFormat::RGBA, TexDataType::UnsignedByte) => {
            pixels::rgba8_premultiply_inplace(pixels);
        },
        (TexFormat::LuminanceAlpha, TexDataType::UnsignedByte) => {
            for la in pixels.as_chunks_mut::<2>().0 {
                la[0] = pixels::multiply_u8_color(la[0], la[1]);
            }
        },
        (TexFormat::RGBA, TexDataType::UnsignedShort5551) => {
            for rgba in pixels.as_chunks_mut::<2>().0 {
                if NativeEndian::read_u16(rgba) & 1 == 0 {
                    NativeEndian::write_u16(rgba, 0);
                }
            }
        },
        (TexFormat::RGBA, TexDataType::UnsignedShort4444) => {
            for rgba in pixels.as_chunks_mut::<2>().0 {
                let pix = NativeEndian::read_u16(rgba);
                let extend_to_8_bits = |val| (val | (val << 4)) as u8;
                let r = extend_to_8_bits((pix >> 12) & 0x0f);
                let g = extend_to_8_bits((pix >> 8) & 0x0f);
                let b = extend_to_8_bits((pix >> 4) & 0x0f);
                let a = extend_to_8_bits(pix & 0x0f);
                NativeEndian::write_u16(
                    rgba,
                    (((pixels::multiply_u8_color(r, a) & 0xf0) as u16) << 8) |
                        (((pixels::multiply_u8_color(g, a) & 0xf0) as u16) << 4) |
                        ((pixels::multiply_u8_color(b, a) & 0xf0) as u16) |
                        ((a & 0x0f) as u16),
                );
            }
        },
        // Other formats don't have alpha, so return their data untouched.
        _ => {},
    }
}

/// Flips the pixels on the Y axis, reusing the buffer if it is owned already, or `None` if the
/// rows do not fit in the data, or the alignment is not one that GL takes: the sizes are the
/// process's to name (check 36). Upstream's version indexes the data instead, which ends the
/// thread for every context that it serves.
fn flip_pixels_y<'a>(
    format: TexFormat,
    data_type: TexDataType,
    width: usize,
    height: usize,
    unpacking_alignment: usize,
    pixels: Cow<'a, [u8]>,
) -> Option<Cow<'a, [u8]>> {
    if !matches!(unpacking_alignment, 1 | 2 | 4 | 8) {
        return None;
    }
    let row_bytes = width.checked_mul(bytes_per_pixel(format, data_type) as usize)?;
    // Nothing to move (a row of no bytes, or no rows: none are read, whatever their number).
    if row_bytes == 0 || height == 0 {
        return Some(Cow::Owned(Vec::new()));
    }
    let stride = row_bytes.checked_next_multiple_of(unpacking_alignment)?;
    let row_padding = stride - row_bytes;
    // The data must hold every row; it may omit the padding after the last one. This is checked
    // before anything is allocated or looped over for the `height` that the process named.
    let needed = (height - 1).checked_mul(stride)?.checked_add(row_bytes)?;
    if pixels.len() < needed {
        return None;
    }
    let flipped_len = height.checked_mul(stride)?;

    Some(match pixels {
        Cow::Owned(mut pixels) => {
            pixels.resize(flipped_len, 0);

            for row in 0..height / 2 {
                let top_start = row * stride;
                let bottom_start = (height - 1 - row) * stride;
                let (before_bottom, from_bottom) = pixels.split_at_mut(bottom_start);
                // Swap only the pixel data so padding bytes stay in place.
                let top = &mut before_bottom[top_start..top_start + row_bytes];
                let bottom = &mut from_bottom[..row_bytes];
                top.swap_with_slice(bottom);
            }

            Cow::Owned(pixels)
        },
        Cow::Borrowed(pixels) => {
            let mut flipped = Vec::with_capacity(flipped_len);

            for source_row in (0..height).rev() {
                let start = source_row * stride;
                flipped.extend_from_slice(&pixels[start..start + row_bytes]);
                flipped.resize(flipped.len() + row_padding, 0);
            }

            Cow::Owned(flipped)
        },
    })
}

/// `glPrimitiveRestartIndex` of `context`, if its GL has it. Desktop GL does since 3.1.
fn set_restart_index(device: &Device, context: &Context) -> Option<SetRestartIndex> {
    let address = device.get_proc_address(context, "glPrimitiveRestartIndex");
    // An address of null is `None`, and GL's function of this name has this type.
    unsafe { std::mem::transmute::<*const std::ffi::c_void, Option<SetRestartIndex>>(address) }
}

// Clamp a size to the current GL context's max viewport
fn clamp_viewport(gl: &Gl, size: Size2D<u32>) -> Size2D<u32> {
    let mut max_viewport = [i32::MAX, i32::MAX];
    let mut max_renderbuffer = [i32::MAX];

    unsafe {
        gl.get_parameter_i32_slice(gl::MAX_VIEWPORT_DIMS, &mut max_viewport);
        gl.get_parameter_i32_slice(gl::MAX_RENDERBUFFER_SIZE, &mut max_renderbuffer);
    }
    Size2D::new(
        size.width
            .min(max_viewport[0] as u32)
            .min(max_renderbuffer[0] as u32)
            .max(1),
        size.height
            .min(max_viewport[1] as u32)
            .min(max_renderbuffer[0] as u32)
            .max(1),
    )
}

trait ToSurfmanVersion {
    fn to_surfman_version(self, api_type: GlType) -> GLVersion;
}

impl ToSurfmanVersion for WebGLVersion {
    fn to_surfman_version(self, api_type: GlType) -> GLVersion {
        if api_type == GlType::Gles {
            return GLVersion::new(3, 0);
        }
        match self {
            // We make use of GL_PACK_PIXEL_BUFFER, which needs at least GL2.1
            // We make use of compatibility mode, which needs at most GL3.0
            WebGLVersion::WebGL1 => GLVersion::new(2, 1),
            // The WebGL2 conformance tests use std140 layout, which needs at GL3.1
            WebGLVersion::WebGL2 => GLVersion::new(3, 2),
        }
    }
}

trait SurfmanContextAttributeFlagsConvert {
    fn to_surfman_context_attribute_flags(
        &self,
        webgl_version: WebGLVersion,
        api_type: GlType,
    ) -> ContextAttributeFlags;
}

impl SurfmanContextAttributeFlagsConvert for GLContextAttributes {
    fn to_surfman_context_attribute_flags(
        &self,
        webgl_version: WebGLVersion,
        api_type: GlType,
    ) -> ContextAttributeFlags {
        let mut flags = ContextAttributeFlags::empty();
        flags.set(ContextAttributeFlags::ALPHA, self.alpha);
        flags.set(ContextAttributeFlags::DEPTH, self.depth);
        flags.set(ContextAttributeFlags::STENCIL, self.stencil);
        if (webgl_version == WebGLVersion::WebGL1) && (api_type == GlType::Gl) {
            flags.set(ContextAttributeFlags::COMPATIBILITY_PROFILE, true);
        }
        flags
    }
}

struct FramebufferRebindingInfo {
    read_framebuffer: Option<gl::Framebuffer>,
    draw_framebuffer: Option<gl::Framebuffer>,
    surface_framebuffer: Option<gl::Framebuffer>,
    viewport: [GLint; 4],
}

impl FramebufferRebindingInfo {
    /// Snapshot the current READ/DRAW framebuffer bindings, surface FBO, and viewport rectngle.
    fn detect(device: &Device, context: &Context, gl: &Gl) -> FramebufferRebindingInfo {
        unsafe {
            let read_framebuffer = gl.get_parameter_framebuffer(gl::READ_FRAMEBUFFER_BINDING);
            let draw_framebuffer = gl.get_parameter_framebuffer(gl::DRAW_FRAMEBUFFER_BINDING);
            let surface_framebuffer = device
                .context_surface_info(context)
                .unwrap()
                .unwrap()
                .framebuffer_object;

            let mut viewport = [0; 4];
            gl.get_parameter_i32_slice(gl::VIEWPORT, &mut viewport);

            FramebufferRebindingInfo {
                read_framebuffer,
                draw_framebuffer,
                surface_framebuffer,
                viewport,
            }
        }
    }

    /// Restore the saved framebuffer bindings and viewport rectngle.
    /// Remap old surface FBO binding to the current surface FBO.
    fn apply(self, device: &Device, context: &Context, gl: &Gl) {
        let current_surface_framebuffer = device
            .context_surface_info(context)
            .unwrap()
            .unwrap()
            .framebuffer_object;
        // If previously bound to surface FBO, bind to current one.
        // Don't change Offscreen FBO.
        let remap = |framebuffer| {
            if framebuffer == self.surface_framebuffer {
                current_surface_framebuffer
            } else {
                framebuffer
            }
        };

        unsafe {
            gl.bind_framebuffer(gl::READ_FRAMEBUFFER, remap(self.read_framebuffer));
            gl.bind_framebuffer(gl::DRAW_FRAMEBUFFER, remap(self.draw_framebuffer));
            gl.viewport(
                self.viewport[0],
                self.viewport[1],
                self.viewport[2],
                self.viewport[3],
            );
        }
    }
}

/// The most bytes that a `ReadPixels` makes the thread allocate: the largest drawing buffer that a
/// process may have (8192 by 8192 pixels) with 16 bytes a pixel. The script reads a rectangle
/// that lies in the drawing buffer; one that a process that has been taken over sends has no
/// such bound.
const MOST_READ_PIXELS_BYTES: usize = 8192 * 8192 * 16;

/// How many bytes `ReadPixels` of `size` pixels in `format` and `pixel_type` writes, or none if
/// the format or the type is not one that `ReadPixels` takes, or the size is more than a drawing
/// buffer holds (the script validates both; the thread must not rely on it).
fn read_pixels_len(format: u32, pixel_type: u32, size: Size2D<u32>) -> Option<usize> {
    let bytes_per_pixel = read_pixels_bytes_per_pixel(format, pixel_type)?;
    let pixels = u64::from(size.width).checked_mul(u64::from(size.height))?;
    let len = usize::try_from(pixels).ok()?.checked_mul(bytes_per_pixel)?;
    (len <= MOST_READ_PIXELS_BYTES).then_some(len)
}

/// Returns the bytes per pixel of a `readPixels` format and type, including the integer
/// formats and the packed types that glow's size helpers reject; none for a format or a type
/// that `readPixels` does not take (the thread does not rely on the script having checked).
fn read_pixels_bytes_per_pixel(format: u32, pixel_type: u32) -> Option<usize> {
    let components = match format {
        gl::RED | gl::RED_INTEGER | gl::ALPHA | gl::LUMINANCE => 1,
        gl::RG | gl::RG_INTEGER | gl::LUMINANCE_ALPHA => 2,
        gl::RGB | gl::RGB_INTEGER => 3,
        gl::RGBA | gl::RGBA_INTEGER => 4,
        _ => return None,
    };
    match pixel_type {
        gl::UNSIGNED_SHORT_4_4_4_4 | gl::UNSIGNED_SHORT_5_5_5_1 | gl::UNSIGNED_SHORT_5_6_5 => {
            Some(2)
        },
        gl::UNSIGNED_INT_2_10_10_10_REV |
        gl::UNSIGNED_INT_10F_11F_11F_REV |
        gl::UNSIGNED_INT_5_9_9_9_REV => Some(4),
        gl::BYTE | gl::UNSIGNED_BYTE => Some(components),
        gl::SHORT | gl::UNSIGNED_SHORT | gl::HALF_FLOAT => Some(components * 2),
        gl::INT | gl::UNSIGNED_INT | gl::FLOAT => Some(components * 4),
        _ => None,
    }
}

/// How GL lays out the pixels that it writes (its pack state).
#[derive(Clone, Copy)]
struct PackLayout {
    alignment: u64,
    /// The pixels from one row to the next, or 0 for the width of what is read.
    row_length: u64,
    skip_rows: u64,
    skip_pixels: u64,
}

/// How many bytes from the offset on `ReadPixels` of `size` pixels reaches with `layout`, or none
/// for a size that is negative or a sum that cannot be. The last row is not padded.
fn packed_pixels_len(size: Size2D<i32>, bytes_per_pixel: usize, layout: PackLayout) -> Option<u64> {
    let width = u64::try_from(size.width).ok()?;
    let height = u64::try_from(size.height).ok()?;
    if width == 0 || height == 0 {
        return Some(0);
    }
    let bytes_per_pixel = u64::try_from(bytes_per_pixel).ok()?;
    let row_length = if layout.row_length == 0 {
        width
    } else {
        layout.row_length
    };
    let stride = row_length
        .checked_mul(bytes_per_pixel)?
        .checked_next_multiple_of(layout.alignment)?;
    let rows_before_the_last = layout.skip_rows.checked_add(height - 1)?;
    let last_row = layout
        .skip_pixels
        .checked_add(width)?
        .checked_mul(bytes_per_pixel)?;
    rows_before_the_last
        .checked_mul(stride)?
        .checked_add(last_row)
}

/// The most values that a uniform of any type has: those of a 4 by 4 matrix.
const MOST_UNIFORM_VALUES: usize = 16;

/// The first `N` values of a uniform that `get` has GL write. GL is not told how much room there
/// is, and writes as many values as the uniform has, not as many as the command asks for. So the
/// room is always that of the largest uniform.
fn uniform_values<T: Copy + Default, const N: usize>(get: impl FnOnce(&mut [T])) -> [T; N] {
    const { assert!(N <= MOST_UNIFORM_VALUES) };
    let mut room = [T::default(); MOST_UNIFORM_VALUES];
    get(&mut room);
    std::array::from_fn(|index| room[index])
}

/// The time limit of a `ClientWaitSync` as `glow` takes it, or `None` if it is longer than the page
/// is told that it may be. `glow` takes an `i32` and hands the driver a `u64`: a number cut down
/// to 32 bits with the top one set would become a wait without end, for every page
/// (docs/design/process-broker.md, F39 (h)).
fn client_wait_timeout(nanoseconds: u64) -> Option<i32> {
    if u128::from(nanoseconds) > MAX_CLIENT_WAIT_TIMEOUT_WEBGL.as_nanos() {
        return None;
    }
    i32::try_from(nanoseconds).ok()
}

#[cfg(test)]
mod tests {
    use paint_api::{ImageUpdate, PaintMessage};
    use servo_canvas_traits::webgl::{TexDataType, TexFormat};
    use webrender_api::IdNamespace;

    use super::*;

    /// A context has one second of filling at once, and then a quarter of the time that passes.
    #[test]
    fn the_budget_for_new_textures_comes_back_with_the_time() {
        let start = Instant::now();
        let at = |milliseconds| start + Duration::from_millis(milliseconds);
        let mut budget = FillingBudget::new(start);
        assert_eq!(budget.left(at(0)), Duration::from_millis(1000));
        budget.spend(Duration::from_millis(900));
        assert_eq!(budget.left(at(0)), Duration::from_millis(100));
        budget.spend(Duration::from_millis(300));
        assert_eq!(budget.left(at(0)), Duration::ZERO);
        assert_eq!(budget.left(at(400)), Duration::from_millis(100));
        assert_eq!(budget.left(at(400)), Duration::from_millis(100), "once");
        assert_eq!(budget.left(at(800)), Duration::from_millis(200));
        assert_eq!(
            budget.left(at(60_000)),
            MOST_FILLING_TIME,
            "no more is saved"
        );
    }

    /// Each pixel is looked at by itself, for all small rectangles in one direction.
    #[test]
    fn a_blit_leaves_the_pixels_out_that_have_no_source() {
        let size = 3;
        let ends = || (-3..=6).flat_map(|from| (-3..=6).map(move |to| (from, to)));
        for (source, destination) in ends().cartesian_product(ends()) {
            let (source_len, len) = (source.1 - source.0, destination.1 - destination.0);
            if source_len == 0 || len == 0 {
                continue;
            }
            let has_a_source = |pixel: i32| {
                let along = (f64::from(pixel - destination.0) + 0.5) / f64::from(len);
                // The numbers are small, so this is exact enough to be rounded to 1/1000.
                let from = f64::from(source.0) + along * f64::from(source_len);
                let from = (from * 1000.).round() / 1000.;
                from >= 0. && from < f64::from(size)
            };
            let all = destination.0.min(destination.1)..destination.0.max(destination.1);
            let expected: Vec<i32> = all.clone().filter(|pixel| has_a_source(*pixel)).collect();
            // The other direction is wholly inside.
            let only = webgl::blit_pixels_with_a_source(
                [source.0, 0, source.1, 3],
                [destination.0, 0, destination.1, 3],
                (size, size),
            );
            let (left, right) = only.map_or((all.start, all.end), |only| (only.min.x, only.max.x));
            let found: Vec<i32> = (left..right).collect();
            assert_eq!(found, expected, "{source:?} to {destination:?}");
            assert_eq!(only.is_none(), expected.len() == all.len());

            let turned = webgl::blit_pixels_with_a_source(
                [0, source.0, 3, source.1],
                [0, destination.0, 3, destination.1],
                (size, size),
            );
            let turned = turned.map(|only| (only.min.y, only.max.y));
            assert_eq!(turned, only.map(|only| (only.min.x, only.max.x)));
        }
        // The largest numbers do not overflow.
        let (min, max) = (i32::MIN, i32::MAX);
        let only = webgl::blit_pixels_with_a_source([min, 0, max, 8], [0, 0, 8, 8], (8, 8));
        assert!(only.is_some_and(|only| only.is_empty()));
        let only = webgl::blit_pixels_with_a_source([0, 0, max, 8], [min, 0, max, 8], (8, 8));
        assert_eq!(only.map(|only| only.max.x - only.min.x), Some(16));
    }

    /// A context that is given a second image key gets an image for it, because the next swap of
    /// buffers updates that image, and WebRender panics for one that it does not have (#953).
    #[test]
    fn each_image_key_of_a_context_gets_an_image() {
        let (sender, updates) = crossbeam_channel::unbounded();
        let paint_api = CrossProcessPaintApi::dummy_with_callback(Some(Box::new(move |message| {
            let PaintMessage::UpdateImages(_, updates) = message else {
                return;
            };
            for update in updates {
                let _ = sender.send(match update {
                    ImageUpdate::AddImage(key, ..) => ("add", key),
                    ImageUpdate::DeleteImage(key) => ("delete", key),
                    _ => unreachable!("neither added nor deleted"),
                });
            }
        })));
        let mut info = WebGLContextInfo {
            image_key: None,
            size: Size2D::new(4, 4),
            alpha: true,
            image_buffer_kind: ImageBufferKind::Texture2D,
        };
        let [first, second] = [1, 2].map(|key| ImageKey::new(IdNamespace(1), key));
        for key in [first, second] {
            let data = SerializableImageData::Raw(GenericSharedMemory::from_byte(0, 64));
            info.set_image_key(&paint_api, key, data);
        }
        let next = || {
            updates
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("an update")
        };
        assert_eq!(next(), ("add", first));
        assert_eq!(next(), ("delete", first));
        assert_eq!(next(), ("add", second));
    }

    /// Check 34 (#858): the driver is given the number that the process sent, or none.
    #[test]
    fn check_34_the_time_limit_of_a_wait_keeps_its_value_or_is_refused() {
        assert_eq!(client_wait_timeout(0), Some(0));
        for refused in [
            1,
            1_000_000_000,
            0x7FFF_FFFF,
            0x8000_0000,
            0xFFFF_FFFF,
            0x1_0000_0000,
            u64::MAX,
        ] {
            assert_eq!(client_wait_timeout(refused), None, "{refused} ns");
        }
    }

    /// Check 34 (#910): GL writes as many values as the uniform has, so the room that it is
    /// given does not depend on how many the command asks for.
    #[test]
    fn check_34_the_room_for_a_uniform_is_that_of_the_largest() {
        fn room<const N: usize>() -> usize {
            let mut room = 0;
            let _: [f32; N] = uniform_values(|values| room = values.len());
            room
        }
        assert_eq!(
            [room::<1>(), room::<2>(), room::<3>(), room::<4>()],
            [16; 4]
        );
        assert_eq!(
            [room::<6>(), room::<8>(), room::<9>(), room::<12>()],
            [16; 4]
        );
        assert_eq!(room::<16>(), 16);
        // The answer is the first of them.
        let values: [i32; 3] = uniform_values(|values| {
            for (index, value) in values.iter_mut().enumerate() {
                *value = index as i32 + 1;
            }
        });
        assert_eq!(values, [1, 2, 3]);
    }

    /// Check 34 (#910): how far a read of pixels reaches, with every part of the pack state.
    #[test]
    fn check_34_the_length_of_a_read_of_pixels_counts_the_pack_state() {
        let layout = |alignment, row_length, skip_rows, skip_pixels| PackLayout {
            alignment,
            row_length,
            skip_rows,
            skip_pixels,
        };
        let plain = layout(4, 0, 0, 0);
        let len = |width, height, bytes_per_pixel, layout| {
            packed_pixels_len(Size2D::new(width, height), bytes_per_pixel, layout)
        };
        assert_eq!(len(64, 64, 4, plain), Some(16_384));
        // Rows of 9 bytes, 12 apart, or 16; the last one is not padded.
        assert_eq!(len(3, 3, 3, plain), Some(2 * 12 + 9));
        assert_eq!(len(3, 3, 3, layout(8, 0, 0, 0)), Some(2 * 16 + 9));
        assert_eq!(len(3, 3, 3, layout(1, 0, 0, 0)), Some(27));
        // Rows that are 128 pixels apart; two rows and five pixels skipped.
        assert_eq!(
            len(64, 64, 4, layout(4, 128, 0, 0)),
            Some(63 * 128 * 4 + 256)
        );
        assert_eq!(
            len(64, 64, 4, layout(4, 0, 2, 5)),
            Some(65 * 256 + (5 + 64) * 4)
        );
        // Nothing is read; a size that is none; an alignment that is none; more than can be.
        assert_eq!(len(0, 64, 4, layout(4, 128, 2, 5)), Some(0));
        assert_eq!(len(64, 0, 4, layout(4, 128, 2, 5)), Some(0));
        assert_eq!(len(-1, 64, 4, plain), None);
        assert_eq!(len(64, -1, 4, plain), None);
        assert_eq!(len(64, 64, 4, layout(0, 0, 0, 0)), None);
        assert_eq!(len(64, 64, 4, layout(4, u64::MAX, 0, 0)), None);
        assert_eq!(len(64, 64, 4, layout(4, 0, u64::MAX, 0)), None);
    }

    /// `prepare_pixels` of a 2 by 2 upload with `len` bytes, aligned to 4 unless said.
    fn prepare(
        format: TexFormat,
        data_type: TexDataType,
        alpha: Option<AlphaTreatment>,
        y_axis: YAxisTreatment,
        pixel_format: Option<PixelFormat>,
        len: usize,
    ) -> Option<Vec<u8>> {
        prepare_aligned(format, data_type, alpha, y_axis, pixel_format, len, 4)
    }

    fn prepare_aligned(
        format: TexFormat,
        data_type: TexDataType,
        alpha: Option<AlphaTreatment>,
        y_axis: YAxisTreatment,
        pixel_format: Option<PixelFormat>,
        len: usize,
        alignment: u32,
    ) -> Option<Vec<u8>> {
        prepare_pixels(
            format,
            data_type,
            Size2D::new(2, 2),
            alignment,
            alpha,
            y_axis,
            pixel_format,
            Cow::Owned(vec![200; len]),
        )
        .map(Cow::into_owned)
    }

    /// Check 36 (#400, F39 (d)): what an upload asks of `prepare_pixels` is a process's to ask.
    /// `Unmultiply` of data that is no image, an image that is not rgba8 or bgra8 or whose length
    /// is no multiple of four, a (format, type) pair that the conversion lacks, and rows that the
    /// data does not hold were panics (`assert!`, `unimplemented!`, `unreachable!`, a slice
    /// index) in the one thread that every context of every page shares. They are refused.
    #[test]
    fn check_36_an_upload_that_the_preparation_does_not_have_is_refused() {
        use AlphaTreatment::{Premultiply, Unmultiply};
        use YAxisTreatment::{AsIs, Flipped};

        // The controls.
        let rgba = |alpha, y_axis, pixel_format, len| {
            prepare(
                TexFormat::RGBA,
                TexDataType::UnsignedByte,
                alpha,
                y_axis,
                pixel_format,
                len,
            )
        };
        assert_eq!(rgba(None, AsIs, None, 16).map(|p| p.len()), Some(16));
        assert!(rgba(Some(Premultiply), Flipped, None, 16).is_some());
        assert!(rgba(Some(Unmultiply), AsIs, Some(PixelFormat::RGBA8), 16).is_some());
        assert!(rgba(Some(Premultiply), Flipped, Some(PixelFormat::BGRA8), 16).is_some());

        // `Unmultiply` is for an image, the one that was premultiplied.
        assert!(rgba(Some(Unmultiply), AsIs, None, 16).is_none());
        assert!(rgba(Some(Unmultiply), Flipped, None, 0).is_none());

        // An image that is not rgba8 or bgra8, or whose length is not a whole pixel.
        for pixel_format in [PixelFormat::K8, PixelFormat::KA8, PixelFormat::RGB8] {
            for alpha in [None, Some(Premultiply), Some(Unmultiply)] {
                assert!(
                    rgba(alpha, AsIs, Some(pixel_format), 16).is_none(),
                    "{pixel_format:?}"
                );
            }
        }
        for pixel_format in [PixelFormat::RGBA8, PixelFormat::BGRA8] {
            for len in [1, 3, 15, 17] {
                for alpha in [None, Some(Premultiply), Some(Unmultiply)] {
                    assert!(
                        rgba(alpha, AsIs, Some(pixel_format), len).is_none(),
                        "{pixel_format:?} of {len} bytes"
                    );
                }
            }
        }

        // The pairs that the conversion of an image has, and some that it lacks.
        let image_as = |format, data_type| {
            prepare(format, data_type, None, AsIs, Some(PixelFormat::RGBA8), 16)
        };
        for (format, data_type) in [
            (TexFormat::RGBA, TexDataType::UnsignedByte),
            (TexFormat::RGB, TexDataType::UnsignedShort565),
            (TexFormat::RGBA, TexDataType::UnsignedShort4444),
            (TexFormat::RGBA, TexDataType::Float),
            (TexFormat::LuminanceAlpha, TexDataType::HalfFloat),
            (TexFormat::Red, TexDataType::UnsignedByte),
        ] {
            assert!(
                image_as(format, data_type).is_some(),
                "{format:?} {data_type:?}"
            );
        }
        for (format, data_type) in [
            (TexFormat::DepthComponent, TexDataType::UnsignedShort),
            (TexFormat::DepthComponent, TexDataType::UnsignedInt),
            (TexFormat::RGBA, TexDataType::Byte),
            (TexFormat::RGBA, TexDataType::UnsignedShort565),
            (TexFormat::RGB, TexDataType::UnsignedShort4444),
            (TexFormat::RGBA, TexDataType::Float32UnsignedInt248Rev),
            (TexFormat::RG, TexDataType::UnsignedShort5551),
        ] {
            assert!(
                image_as(format, data_type).is_none(),
                "{format:?} {data_type:?}"
            );
        }

        // Data that is no image, premultiplied: a length that is not a whole texel.
        let premultiplied =
            |format, data_type, len| prepare(format, data_type, Some(Premultiply), AsIs, None, len);
        assert!(premultiplied(TexFormat::RGBA, TexDataType::UnsignedByte, 15).is_none());
        for data_type in [
            TexDataType::UnsignedShort5551,
            TexDataType::UnsignedShort4444,
        ] {
            assert!(premultiplied(TexFormat::RGBA, data_type, 15).is_some());
        }
        assert!(premultiplied(TexFormat::LuminanceAlpha, TexDataType::UnsignedByte, 15).is_some());

        // The flip: an alignment that GL does not take, rows that the data does not hold,
        // sizes that overflow.
        let flipped = |len, alignment| {
            prepare_aligned(
                TexFormat::RGBA,
                TexDataType::UnsignedByte,
                None,
                Flipped,
                None,
                len,
                alignment,
            )
        };
        assert_eq!(flipped(16, 4).map(|p| p.len()), Some(16));
        for alignment in [0, 3, 5, 6, 16, 1 << 31, u32::MAX] {
            assert!(flipped(16, alignment).is_none(), "alignment {alignment}");
        }
        assert!(flipped(15, 4).is_none());
        assert!(flipped(0, 4).is_none());
        for size in [
            Size2D::new(u32::MAX, u32::MAX),
            Size2D::new(u32::MAX, 2),
            Size2D::new(2, u32::MAX),
            Size2D::new(65_535, 65_535),
        ] {
            let pixels = prepare_pixels(
                TexFormat::RGBA,
                TexDataType::UnsignedByte,
                size,
                4,
                None,
                Flipped,
                None,
                Cow::Owned(vec![1; 16]),
            );
            assert!(pixels.is_none(), "size {size:?}");
        }
        // A row of no bytes has no rows to read, whatever their number: nothing is looped over
        // (four billion rounds would hold the one thread that every context shares). The call
        // is made in a thread of its own, so that a loop that is made is a failure, not a hang.
        let (done, answered) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let nothing = prepare_pixels(
                TexFormat::RGBA,
                TexDataType::UnsignedByte,
                Size2D::new(0, u32::MAX),
                4,
                None,
                Flipped,
                None,
                Cow::Owned(Vec::new()),
            );
            let _ = done.send(nothing.map(Cow::into_owned));
        });
        let nothing = answered
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("a row of no bytes was looped over for every row that the process named");
        assert_eq!(nothing, Some(Vec::new()));
        // The flip itself: two rows of two pixels change places.
        let rows: Vec<u8> = (0..16).collect();
        let pixels = prepare_pixels(
            TexFormat::RGBA,
            TexDataType::UnsignedByte,
            Size2D::new(2, 2),
            4,
            None,
            Flipped,
            None,
            Cow::Owned(rows),
        );
        assert_eq!(
            pixels.map(Cow::into_owned),
            Some(vec![8, 9, 10, 11, 12, 13, 14, 15, 0, 1, 2, 3, 4, 5, 6, 7])
        );
    }

    /// Check 36: the flip has a branch for pixels that it owns and one for pixels that it
    /// borrows. Both refuse data that does not hold every row, and both give the same rows, with
    /// or without the padding after the last one.
    #[test]
    fn check_36_the_flip_refuses_short_data_owned_and_borrowed() {
        // Three rows of one RGB pixel: 3 bytes and 1 of padding, for an alignment of 4.
        let data = [1, 2, 3, 99, 4, 5, 6, 99, 7, 8, 9, 99];
        let flip = |pixels| {
            flip_pixels_y(TexFormat::RGB, TexDataType::UnsignedByte, 1, 3, 4, pixels)
                .map(Cow::into_owned)
        };
        for len in 0..=data.len() {
            let owned = flip(Cow::Owned(data[..len].to_vec()));
            let borrowed = flip(Cow::Borrowed(&data[..len]));
            // The last row needs its 3 bytes, not its padding.
            assert_eq!(owned.is_some(), len >= 11, "owned, {len} bytes");
            assert_eq!(borrowed.is_some(), len >= 11, "borrowed, {len} bytes");
            for flipped in [owned, borrowed].into_iter().flatten() {
                assert_eq!(flipped.len(), 12);
                assert_eq!(flipped[0..3], [7, 8, 9]);
                assert_eq!(flipped[4..7], [4, 5, 6]);
                assert_eq!(flipped[8..11], [1, 2, 3]);
            }
        }
        assert_eq!(flip(Cow::Owned(vec![0; 40])).map(|p| p.len()), Some(12));

        // An alignment that GL does not take is refused for itself, also when the data would hold
        // every row that it gives.
        for alignment in [0, 1, 2, 3, 4, 5, 6, 7, 8, 16, 32] {
            let flipped = flip_pixels_y(
                TexFormat::RGB,
                TexDataType::UnsignedByte,
                1,
                3,
                alignment,
                Cow::Owned(vec![0; 256]),
            );
            let taken = [1, 2, 4, 8].contains(&alignment);
            assert_eq!(flipped.is_some(), taken, "alignment {alignment}");
        }
    }

    #[test]
    fn test_bytes_per_pixel() {
        // Standard uncompressed formats
        assert_eq!(
            bytes_per_pixel(TexFormat::RGBA, TexDataType::UnsignedByte),
            4
        );
        assert_eq!(
            bytes_per_pixel(TexFormat::RGB, TexDataType::UnsignedByte),
            3
        );
        assert_eq!(bytes_per_pixel(TexFormat::RG, TexDataType::UnsignedByte), 2);
        assert_eq!(
            bytes_per_pixel(TexFormat::Red, TexDataType::UnsignedByte),
            1
        );
        assert_eq!(bytes_per_pixel(TexFormat::RGBA, TexDataType::Float), 16);
        assert_eq!(bytes_per_pixel(TexFormat::RGBA, TexDataType::HalfFloat), 8);
        assert_eq!(
            bytes_per_pixel(TexFormat::DepthComponent, TexDataType::UnsignedShort),
            2
        );
        assert_eq!(
            bytes_per_pixel(TexFormat::DepthComponent, TexDataType::UnsignedInt),
            4
        );
        assert_eq!(
            bytes_per_pixel(TexFormat::DepthComponent, TexDataType::Float),
            4
        );

        // Packed types
        assert_eq!(
            bytes_per_pixel(TexFormat::RGB, TexDataType::UnsignedShort565),
            2
        );
        assert_eq!(
            bytes_per_pixel(TexFormat::RGBA, TexDataType::UnsignedShort4444),
            2
        );
        assert_eq!(
            bytes_per_pixel(TexFormat::RGBA, TexDataType::UnsignedShort5551),
            2
        );
        assert_eq!(
            bytes_per_pixel(TexFormat::RGB, TexDataType::UnsignedInt10f11f11fRev),
            4
        );
        assert_eq!(
            bytes_per_pixel(TexFormat::RGBA, TexDataType::UnsignedInt2101010Rev),
            4
        );
        assert_eq!(
            bytes_per_pixel(TexFormat::RGB, TexDataType::UnsignedInt5999Rev),
            4
        );
        assert_eq!(
            bytes_per_pixel(TexFormat::DepthStencil, TexDataType::UnsignedInt248),
            4
        );
        assert_eq!(
            bytes_per_pixel(
                TexFormat::DepthStencil,
                TexDataType::Float32UnsignedInt248Rev
            ),
            8
        );
    }

    #[test]
    fn test_image_to_tex_image_data_packed_rev() {
        let rgba8 = vec![255, 0, 128, 255];
        let packed = |format, data_type| {
            let bytes = image_to_tex_image_data(
                PixelFormat::RGBA8,
                format,
                data_type,
                rgba8.clone().into(),
            )
            .expect("the conversion has this pair");
            NativeEndian::read_u32(&bytes)
        };

        assert_eq!(
            packed(TexFormat::RGBA, TexDataType::UnsignedInt2101010Rev),
            1023 | (514 << 20) | (3 << 30)
        );
        // 255 and 128 encode as 1.0 and 0.5: exponent 15 and 14, mantissa 0.
        assert_eq!(
            packed(TexFormat::RGB, TexDataType::UnsignedInt10f11f11fRev),
            (15 << 6) | ((14 << 5) << 22)
        );
    }

    #[test]
    fn test_sized_internal_formats_resolution() {
        let test_formats = [
            (TexFormat::R8, TexFormat::Red, TexDataType::UnsignedByte, 1),
            (TexFormat::R8SNorm, TexFormat::Red, TexDataType::Byte, 1),
            (TexFormat::R16f, TexFormat::Red, TexDataType::HalfFloat, 2),
            (TexFormat::R32f, TexFormat::Red, TexDataType::Float, 4),
            (
                TexFormat::R8ui,
                TexFormat::RedInteger,
                TexDataType::UnsignedByte,
                1,
            ),
            (TexFormat::R8i, TexFormat::RedInteger, TexDataType::Byte, 1),
            (TexFormat::RG8, TexFormat::RG, TexDataType::UnsignedByte, 2),
            (TexFormat::RG16f, TexFormat::RG, TexDataType::HalfFloat, 4),
            (TexFormat::RG32f, TexFormat::RG, TexDataType::Float, 8),
            (
                TexFormat::RGB8,
                TexFormat::RGB,
                TexDataType::UnsignedByte,
                3,
            ),
            (
                TexFormat::SRGB8,
                TexFormat::RGB,
                TexDataType::UnsignedByte,
                3,
            ),
            (
                TexFormat::RGB565,
                TexFormat::RGB,
                TexDataType::UnsignedByte,
                3,
            ),
            (
                TexFormat::R11fG11fB10f,
                TexFormat::RGB,
                TexDataType::UnsignedInt10f11f11fRev,
                4,
            ),
            (
                TexFormat::RGB9E5,
                TexFormat::RGB,
                TexDataType::UnsignedInt5999Rev,
                4,
            ),
            (TexFormat::RGB16f, TexFormat::RGB, TexDataType::HalfFloat, 6),
            (TexFormat::RGB32f, TexFormat::RGB, TexDataType::Float, 12),
            (
                TexFormat::RGBA8,
                TexFormat::RGBA,
                TexDataType::UnsignedByte,
                4,
            ),
            (
                TexFormat::SRGB8Alpha8,
                TexFormat::RGBA,
                TexDataType::UnsignedByte,
                4,
            ),
            (
                TexFormat::RGB5A1,
                TexFormat::RGBA,
                TexDataType::UnsignedByte,
                4,
            ),
            (
                TexFormat::RGBA4,
                TexFormat::RGBA,
                TexDataType::UnsignedByte,
                4,
            ),
            (
                TexFormat::RGB10A2,
                TexFormat::RGBA,
                TexDataType::UnsignedInt2101010Rev,
                4,
            ),
            (
                TexFormat::RGBA16f,
                TexFormat::RGBA,
                TexDataType::HalfFloat,
                8,
            ),
            (TexFormat::RGBA32f, TexFormat::RGBA, TexDataType::Float, 16),
            (
                TexFormat::RGBA8ui,
                TexFormat::RGBAInteger,
                TexDataType::UnsignedByte,
                4,
            ),
            (
                TexFormat::RGB10A2ui,
                TexFormat::RGBAInteger,
                TexDataType::UnsignedInt2101010Rev,
                4,
            ),
            (
                TexFormat::RGBA16ui,
                TexFormat::RGBAInteger,
                TexDataType::UnsignedShort,
                8,
            ),
            (
                TexFormat::RGBA32ui,
                TexFormat::RGBAInteger,
                TexDataType::UnsignedInt,
                16,
            ),
            (
                TexFormat::DepthComponent16,
                TexFormat::DepthComponent,
                TexDataType::UnsignedShort,
                2,
            ),
            (
                TexFormat::DepthComponent24,
                TexFormat::DepthComponent,
                TexDataType::UnsignedInt,
                4,
            ),
            (
                TexFormat::DepthComponent32f,
                TexFormat::DepthComponent,
                TexDataType::Float,
                4,
            ),
            (
                TexFormat::Depth24Stencil8,
                TexFormat::DepthStencil,
                TexDataType::UnsignedInt248,
                4,
            ),
            (
                TexFormat::Depth32fStencil8,
                TexFormat::DepthStencil,
                TexDataType::Float32UnsignedInt248Rev,
                8,
            ),
        ];

        for (sized, expected_unsized, expected_type, expected_bpp) in test_formats {
            let unsized_format = sized.to_unsized();
            assert_eq!(
                unsized_format, expected_unsized,
                "Unsized format mismatch for {:?}",
                sized
            );
            let first_type = *sized
                .compatible_data_types()
                .first()
                .expect("Compatible data type missing");
            assert_eq!(
                first_type, expected_type,
                "Data type mismatch for {:?}",
                sized
            );
            let bpp = bytes_per_pixel(unsized_format, first_type);
            assert_eq!(bpp, expected_bpp, "Bpp mismatch for {:?}", sized);
        }
    }

    #[test]
    fn test_image_to_tex_image_data_float_range() {
        let formats = [
            TexFormat::RGBA,
            TexFormat::RGB,
            TexFormat::RG,
            TexFormat::Red,
            TexFormat::Luminance,
            TexFormat::Alpha,
            TexFormat::LuminanceAlpha,
        ];
        let white = || vec![u8::MAX; 4];
        for format in formats {
            let float = image_to_tex_image_data(
                PixelFormat::RGBA8,
                format,
                TexDataType::Float,
                white().into(),
            )
            .expect("the conversion");
            assert!(
                float
                    .chunks(4)
                    .all(|bytes| NativeEndian::read_f32(bytes) == 1.0),
                "{format:?} FLOAT"
            );
            let half = image_to_tex_image_data(
                PixelFormat::RGBA8,
                format,
                TexDataType::HalfFloat,
                white().into(),
            )
            .expect("the conversion");
            assert!(
                half.chunks(2)
                    .all(|bytes| f16::from_bits(NativeEndian::read_u16(bytes)) == f16::ONE),
                "{format:?} HALF_FLOAT"
            );
        }
    }

    /// A thread that the test calls directly, with one painter on the software renderer.
    fn thread_of_a_test() -> (
        WebGLThread,
        GenericSender<WebGLMsg>,
        SwapChains<WebGLContextId, Device>,
    ) {
        use paint_api::PainterSurfmanDetails;
        use servo_base::generic_channel::channel;
        use servo_base::id::TEST_PAINTER_ID;

        let connection = surfman::Connection::new().expect("a connection");
        let adapter = connection
            .create_software_adapter()
            .expect("a software adapter");
        let painters = PainterSurfmanDetailsMap::default();
        painters.insert(
            TEST_PAINTER_ID,
            PainterSurfmanDetails {
                connection,
                adapter,
            },
        );
        let (sender, receiver) = channel().expect("a channel");
        let thread_sender = sender.clone();
        let swap_chains = SwapChains::new();
        #[cfg(feature = "webxr")]
        let webxr_init = crate::webxr::WebXRBridgeInit::new(sender.clone());
        let thread = WebGLThread::new(WebGLThreadInit {
            no_more_contexts: Default::default(),
            paint_api: CrossProcessPaintApi::dummy(),
            external_image_id_manager: WebRenderExternalImageIdManager::default(),
            sender,
            receiver,
            webrender_swap_chains: swap_chains.clone(),
            painter_surfman_details_map: painters,
            busy_webgl_context_map: Default::default(),
            tell_of_lost: Box::new(|_| {}),
            #[cfg(feature = "webxr")]
            webxr_init,
        });
        (thread, thread_sender, swap_chains)
    }

    /// What a reset of a real card then gives cannot be seen with Mesa's software renderer,
    /// which has none. What can be seen is that the driver took the request: for both
    /// versions of WebGL, and for a context that is restored.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_webgl_context_is_told_of_a_reset_of_its_device() {
        use servo_base::id::{TEST_PAINTER_ID, TEST_WEBVIEW_ID};

        const RESET_NOTIFICATION_STRATEGY: u32 = 0x8256;
        const LOSE_CONTEXT_ON_RESET: i32 = 0x8252;

        let (mut thread, thread_sender, _) = thread_of_a_test();
        let strategy = |thread: &mut WebGLThread, context_id| {
            let data = thread
                .make_current_if_needed(context_id)
                .expect("the context");
            unsafe { data.gl.get_parameter_i32(RESET_NOTIFICATION_STRATEGY) }
        };
        for version in [WebGLVersion::WebGL1, WebGLVersion::WebGL2] {
            let (context_id, ..) = thread
                .create_webgl_context(
                    None,
                    TEST_WEBVIEW_ID,
                    version,
                    Size2D::new(4, 4),
                    GLContextAttributes {
                        alpha: true,
                        depth: true,
                        stencil: true,
                        antialias: false,
                        premultiplied_alpha: true,
                        preserve_drawing_buffer: false,
                    },
                )
                .expect("a context");
            assert_eq!(
                strategy(&mut thread, context_id),
                LOSE_CONTEXT_ON_RESET,
                "{version:?}"
            );

            thread.lose_contexts(TEST_PAINTER_ID, &WebGLChan(thread_sender.clone()));
            assert_eq!(thread.restore_webgl_context(context_id), Ok(()));
            assert_eq!(
                strategy(&mut thread, context_id),
                LOSE_CONTEXT_ON_RESET,
                "{version:?}, restored"
            );
            assert_eq!(thread.remove_webgl_context(context_id), Ok(()));
        }
    }

    /// A step that fails after surfman has made its context ends that request only: the
    /// context is destroyed (surfman panics on the drop of one that is not, which would end
    /// the thread for every page) and the next context is made.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_context_that_cannot_be_made_ends_its_own_request_only() {
        use servo_base::id::{TEST_PAINTER_ID, TEST_WEBVIEW_ID};

        let (mut thread, thread_sender, swap_chains) = thread_of_a_test();
        // Larger than the size that the context is first made with, so that the swap chain
        // is resized too.
        let create = |thread: &mut WebGLThread| {
            thread.create_webgl_context(
                None,
                TEST_WEBVIEW_ID,
                WebGLVersion::WebGL1,
                Size2D::new(SAFE_VIEWPORT_DIMS[0] + 1, 4),
                GLContextAttributes {
                    alpha: true,
                    depth: true,
                    stencil: true,
                    antialias: false,
                    premultiplied_alpha: true,
                    preserve_drawing_buffer: false,
                },
            )
        };

        // Another page's context, current when the next one is asked for: a failed request
        // must leave its surface alone. GL names start low in each context.
        let (other_id, ..) = create(&mut thread).expect("another context");
        let other_framebuffer = |thread: &mut WebGLThread| {
            // Made current again: a failed request leaves another one, or none.
            thread.bound_context_id = None;
            let data = thread
                .make_current_if_needed(other_id)
                .expect("the other context");
            let framebuffer = data
                .device
                .context_surface_info(&data.ctx)
                .expect("its surface information")
                .expect("its surface")
                .framebuffer_object
                .expect("its framebuffer");
            (data.gl.clone(), framebuffer)
        };

        for step in [
            SetUpStep::CreateSurface,
            SetUpStep::BindSurface,
            SetUpStep::MakeCurrent,
            SetUpStep::CreateSwapChain,
            SetUpStep::GetSwapChain,
            SetUpStep::ResizeSwapChain,
            SetUpStep::MakeCurrentAgain,
            SetUpStep::SurfaceInfo,
        ] {
            let (gl, framebuffer) = other_framebuffer(&mut thread);
            assert!(unsafe { gl.is_framebuffer(framebuffer) }, "{step:?}");
            thread.failing_step = Some(step);
            assert!(create(&mut thread).is_err(), "{step:?}");
            assert_eq!(thread.contexts.len(), 1, "{step:?}");
            let (gl, framebuffer) = other_framebuffer(&mut thread);
            assert!(
                unsafe { gl.is_framebuffer(framebuffer) },
                "{step:?} deleted the other context's framebuffer"
            );
            assert_eq!(unsafe { gl.get_error() }, gl::NO_ERROR, "{step:?}");

            thread.failing_step = None;
            let (context_id, ..) = create(&mut thread).expect("a context after a failed one");
            // Ids go up by one: the one before this was the failed request's.
            assert!(
                swap_chains.get(WebGLContextId(context_id.0 - 1)).is_none(),
                "{step:?} left a swap chain"
            );
            assert_eq!(thread.remove_webgl_context(context_id), Ok(()));
        }

        // The same when a lost context is restored: it stays lost, and can be restored.
        let (lost_id, ..) = create(&mut thread).expect("a context to lose");
        thread.lose_contexts(TEST_PAINTER_ID, &WebGLChan(thread_sender));
        thread.failing_step = Some(SetUpStep::SurfaceInfo);
        assert!(thread.restore_webgl_context(lost_id).is_err());
        assert!(thread.lost_contexts.contains_key(&lost_id));
        assert!(swap_chains.get(lost_id).is_none(), "a swap chain stayed");
        thread.failing_step = None;
        assert_eq!(thread.restore_webgl_context(lost_id), Ok(()));
        assert_eq!(thread.remove_webgl_context(lost_id), Ok(()));
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn small_context(thread: &mut WebGLThread) -> Result<WebGLContextId, String> {
        thread
            .create_webgl_context(
                None,
                servo_base::id::TEST_WEBVIEW_ID,
                WebGLVersion::WebGL1,
                Size2D::new(4, 4),
                GLContextAttributes {
                    alpha: true,
                    depth: false,
                    stencil: false,
                    antialias: false,
                    premultiplied_alpha: true,
                    preserve_drawing_buffer: false,
                },
            )
            .map(|(id, ..)| id)
    }

    /// surfman destroys the context that it cannot make current: its drop would panic.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn a_new_context_that_cannot_be_made_current_ends_its_own_request_only() {
        use surfman::test_failures::{DriverCall as SurfmanCall, fail_next};

        let (mut thread, ..) = thread_of_a_test();
        let other = small_context(&mut thread).expect("another context");
        // On Linux the context is asked for again without reset notification: that answers
        // one failure, and two end the request.
        let asks = if cfg!(target_os = "linux") { 2 } else { 1 };
        if asks == 2 {
            fail_next(SurfmanCall::MakeNewContextCurrent, 1);
            let second = small_context(&mut thread).expect("the second ask");
            assert_eq!(thread.remove_webgl_context(second), Ok(()));
        }
        fail_next(SurfmanCall::MakeNewContextCurrent, asks);
        let error = small_context(&mut thread).expect_err("the call failed");
        assert!(error.contains("MakeCurrentFailed"), "{error}");
        assert_eq!(thread.contexts.len(), 1);
        assert!(thread.make_current_if_needed(other).is_ok());
        let next = small_context(&mut thread).expect("the next context");
        assert_eq!(thread.remove_webgl_context(next), Ok(()));
        assert_eq!(thread.remove_webgl_context(other), Ok(()));
    }

    /// ANGLE's pbuffer that cannot be made is an error, not an assert.
    #[cfg(target_os = "windows")]
    #[test]
    fn a_pbuffer_that_cannot_be_made_is_an_error() {
        use surfman::test_failures::{DriverCall as SurfmanCall, fail_next};

        let (mut thread, ..) = thread_of_a_test();
        fail_next(SurfmanCall::CreatePbufferSurface, 1);
        let error = small_context(&mut thread).expect_err("the call failed");
        assert!(error.contains("SurfaceCreationFailed"), "{error}");
        assert!(thread.contexts.is_empty());
        let next = small_context(&mut thread).expect("the next context");
        assert_eq!(thread.remove_webgl_context(next), Ok(()));
    }

    /// A reset status that is made up: `GL_GUILTY_CONTEXT_RESET`. Mesa's software renderer
    /// has no reset of its own.
    #[cfg(target_os = "linux")]
    extern "system" fn a_reset() -> u32 {
        0x8253
    }

    /// `GL_INNOCENT_CONTEXT_RESET`: a reset that another context brought about.
    #[cfg(target_os = "linux")]
    extern "system" fn a_reset_of_another() -> u32 {
        0x8254
    }

    /// Has the next read of this context's reset status find a reset.
    #[cfg(target_os = "linux")]
    fn make_up_a_reset(thread: &mut WebGLThread, context_id: WebGLContextId) {
        make_up_a_status(thread, context_id, a_reset);
    }

    #[cfg(target_os = "linux")]
    fn make_up_a_status(thread: &mut WebGLThread, context_id: WebGLContextId, status: ResetStatus) {
        let data = thread.contexts.get_mut(&context_id).expect("the context");
        assert!(data.reset_status.is_some(), "Mesa gives the function");
        data.reset_status = Some(status);
    }

    /// Gives the context a GL in which the function `name` is `stub`.
    #[cfg(target_os = "linux")]
    fn replace_gl_function(
        thread: &mut WebGLThread,
        context_id: WebGLContextId,
        name: &str,
        stub: *const std::ffi::c_void,
    ) {
        // glow asks the current context for its version.
        assert!(thread.make_current_if_needed(context_id).is_ok());
        let data = thread.contexts.get_mut(&context_id).expect("the context");
        // SAFETY: the functions of this context, and a stub with the signature of the call.
        data.gl = Rc::new(unsafe {
            Gl::from_loader_function(|symbol| {
                if symbol == name {
                    stub
                } else {
                    data.device.get_proc_address(&data.ctx, symbol)
                }
            })
        });
    }

    /// A reset may hit one context of WebGL alone, of which the engine sees nothing. The thread
    /// reads it: the context is lost, its page is told and may restore it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_context_that_met_a_reset_is_lost_and_can_be_restored() {
        use servo_base::id::TEST_WEBVIEW_ID;

        let (mut thread, _sender, swap_chains) = thread_of_a_test();
        let told = record_told(&mut thread);
        let other = small_context(&mut thread).expect("another context");

        // One that stays current is asked again only after the interval.
        let id = small_context(&mut thread).expect("a context");
        make_up_a_reset(&mut thread, id);
        let read = |thread: &WebGLThread, at| thread.contexts[&id].status_read.set(Some(at));
        read(&thread, Instant::now() + Duration::from_secs(60));
        assert!(thread.make_current_if_needed(id).is_ok(), "just read");
        read(&thread, Instant::now() - RESET_STATUS_INTERVAL);
        assert!(thread.make_current_if_needed(id).is_err());
        assert!(thread.lost_contexts.contains_key(&id));
        assert!(swap_chains.get(id).is_none(), "a swap chain stayed");
        assert_eq!(*told.lock(), vec![(TEST_WEBVIEW_ID, id.0)]);
        assert!(thread.make_current_if_needed(other).is_ok());
        assert_eq!(thread.restore_webgl_context(id), Ok(()));
        assert!(thread.make_current_if_needed(id).is_ok());

        // One that is made current is asked at once, also by a swap.
        told.lock().clear();
        assert!(thread.make_current_if_needed(other).is_ok());
        make_up_a_reset(&mut thread, id);
        thread.handle_swap_buffers(None, vec![id], 0);
        assert!(thread.lost_contexts.contains_key(&id));
        assert_eq!(*told.lock(), vec![(TEST_WEBVIEW_ID, id.0)]);

        assert_eq!(thread.remove_webgl_context(id), Ok(()));
        assert_eq!(thread.remove_webgl_context(other), Ok(()));
    }

    /// A page can bring a reset about, restore its context and do it again, while the engine
    /// sees nothing: the thread counts them. One reset that several contexts met counts once.
    #[cfg(target_os = "linux")]
    #[test]
    fn resets_that_come_back_end_webgl() {
        let (mut thread, ..) = thread_of_a_test();
        let first = small_context(&mut thread).expect("a context");
        let second = small_context(&mut thread).expect("another");
        for id in [first, second] {
            make_up_a_status(&mut thread, id, a_reset_of_another);
            thread.bound_context_id = None;
            assert!(thread.make_current_if_needed(id).is_err());
        }
        assert_eq!(thread.resets.len(), 1);

        for reset in 2..=MOST_RESETS + 1 {
            assert_eq!(thread.restore_webgl_context(first), Ok(()), "{reset}");
            make_up_a_reset(&mut thread, first);
            thread.bound_context_id = None;
            assert!(thread.make_current_if_needed(first).is_err());
            assert_eq!(thread.resets.len(), reset);
        }
        assert_eq!(
            thread.restore_webgl_context(first),
            Err(TOO_MANY_LOSSES.to_owned())
        );
    }

    /// A page may have many contexts and bring a reset about with one after the other: each
    /// that the driver blames counts, however long the context has been there.
    #[cfg(target_os = "linux")]
    #[test]
    fn each_context_that_is_blamed_for_a_reset_counts() {
        let (mut thread, ..) = thread_of_a_test();
        let first = small_context(&mut thread).expect("a context");
        let second = small_context(&mut thread).expect("another");
        for (id, resets) in [(first, 1), (second, 2)] {
            make_up_a_reset(&mut thread, id);
            thread.bound_context_id = None;
            assert!(thread.make_current_if_needed(id).is_err());
            assert_eq!(thread.resets.len(), resets);
        }
    }

    /// A swap or a new object may fail because of a reset that has not been read yet: it is
    /// read then, and counted.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_reset_behind_a_failed_call_is_counted() {
        use servo_base::generic_channel::channel;
        use servo_base::id::TEST_WEBVIEW_ID;

        let (mut thread, ..) = thread_of_a_test();
        let told = record_told(&mut thread);
        let swapping = small_context(&mut thread).expect("a context");
        let creating = small_context(&mut thread).expect("another");
        let just_read = |thread: &mut WebGLThread, id| {
            assert!(thread.make_current_if_needed(id).is_ok());
            make_up_a_reset(thread, id);
            thread.contexts[&id]
                .status_read
                .set(Some(Instant::now() + Duration::from_secs(60)));
        };

        just_read(&mut thread, swapping);
        thread.failing_swap = Some(SwapStep::Swap);
        thread.handle_swap_buffers(None, vec![swapping], 0);
        thread.failing_swap = None;
        assert!(thread.lost_contexts.contains_key(&swapping));
        assert_eq!(thread.resets.len(), 1);
        assert_eq!(*told.lock(), vec![(TEST_WEBVIEW_ID, swapping.0)]);

        told.lock().clear();
        replace_gl_function(
            &mut thread,
            creating,
            "glGenQueries",
            gives_no_name as *const std::ffi::c_void,
        );
        just_read(&mut thread, creating);
        let (sender, _receiver) = channel().expect("a channel");
        let command = WebGLCommand::GenerateQuery(sender);
        thread.handle_webgl_command(creating, command, WebGLCommandBacktrace {});
        assert!(thread.lost_contexts.contains_key(&creating));
        assert_eq!(thread.resets.len(), 2);
        assert_eq!(*told.lock(), vec![(TEST_WEBVIEW_ID, creating.0)]);
    }

    /// `glGetString` as after a reset: nothing. The version is what glow asks for first.
    #[cfg(target_os = "linux")]
    extern "system" fn gives_no_string(name: u32) -> *const u8 {
        match name {
            gl::VERSION => c"3.3".as_ptr().cast(),
            _ => std::ptr::null(),
        }
    }

    /// A page may ask for the name of the card after a reset that has not been read yet.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_name_of_the_card_is_not_asked_of_the_driver_again() {
        use servo_base::generic_channel::channel;

        let (mut thread, ..) = thread_of_a_test();
        let id = small_context(&mut thread).expect("a context");
        let name = |thread: &mut WebGLThread| {
            let (sender, receiver) = channel().expect("a channel");
            let command =
                WebGLCommand::GetParameterString(webgl::ParameterString::UnmaskedRenderer, sender);
            thread.handle_webgl_command(id, command, WebGLCommandBacktrace {});
            receiver.recv().expect("an answer")
        };
        assert_eq!(name(&mut thread), "Software Renderer");
        replace_gl_function(
            &mut thread,
            id,
            "glGetString",
            gives_no_string as *const std::ffi::c_void,
        );
        assert_eq!(name(&mut thread), "Software Renderer");
        assert_eq!(thread.remove_webgl_context(id), Ok(()));
    }

    /// `glFenceSync` as after a reset: no fence.
    #[cfg(target_os = "linux")]
    extern "system" fn gives_no_fence(_condition: u32, _flags: u32) -> *const std::ffi::c_void {
        std::ptr::null()
    }

    /// `glGenQueries` and `glGenSamplers` as after a reset: no name is written.
    #[cfg(target_os = "linux")]
    extern "system" fn gives_no_name(_count: i32, _names: *mut u32) {}

    /// After a reset the driver creates nothing. That ends neither the thread nor the answer to
    /// another context, and the context that got nothing is lost.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_object_that_is_not_created_loses_its_context() {
        use servo_base::generic_channel::channel;
        use servo_base::id::TEST_WEBVIEW_ID;

        let (mut thread, ..) = thread_of_a_test();
        let told = record_told(&mut thread);
        let id = thread
            .create_webgl_context(
                None,
                TEST_WEBVIEW_ID,
                WebGLVersion::WebGL2,
                Size2D::new(4, 4),
                GLContextAttributes {
                    alpha: true,
                    depth: false,
                    stencil: false,
                    antialias: false,
                    premultiplied_alpha: true,
                    preserve_drawing_buffer: false,
                },
            )
            .expect("a context")
            .0;
        let no_name = gives_no_name as *const std::ffi::c_void;
        let no_fence = gives_no_fence as *const std::ffi::c_void;
        for (name, stub) in [
            ("glGenQueries", no_name),
            ("glGenSamplers", no_name),
            ("glFenceSync", no_fence),
        ] {
            told.lock().clear();
            replace_gl_function(&mut thread, id, name, stub);

            let answered = if name == "glFenceSync" {
                let (sender, receiver) = channel().expect("a channel");
                let command = WebGLCommand::FenceSync(sender);
                thread.handle_webgl_command(id, command, WebGLCommandBacktrace {});
                receiver.try_recv().is_ok()
            } else if name == "glGenQueries" {
                let (sender, receiver) = channel().expect("a channel");
                let command = WebGLCommand::GenerateQuery(sender);
                thread.handle_webgl_command(id, command, WebGLCommandBacktrace {});
                receiver.try_recv().is_ok()
            } else {
                let (sender, receiver) = channel().expect("a channel");
                let command = WebGLCommand::GenerateSampler(sender);
                thread.handle_webgl_command(id, command, WebGLCommandBacktrace {});
                receiver.try_recv().is_ok()
            };
            assert!(!answered, "{name}");
            assert!(thread.lost_contexts.contains_key(&id), "{name}");
            assert_eq!(*told.lock(), vec![(TEST_WEBVIEW_ID, id.0)], "{name}");
            assert_eq!(thread.restore_webgl_context(id), Ok(()), "{name}");
        }
        assert_eq!(thread.remove_webgl_context(id), Ok(()));
    }

    /// A surface that the driver does not create is an error, not a panic: of a new context,
    /// of a swap and of a resize.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_surface_that_is_not_created_ends_nothing() {
        use servo_base::generic_channel::channel;
        use servo_base::id::TEST_WEBVIEW_ID;
        use surfman::test_failures::{DriverCall as SurfmanCall, fail_next};

        let (mut thread, ..) = thread_of_a_test();
        let told = record_told(&mut thread);

        fail_next(SurfmanCall::CreateSurfaceObjects, 1);
        let error = small_context(&mut thread).expect_err("no surface");
        assert!(error.contains("SurfaceCreationFailed"), "{error}");
        assert!(thread.contexts.is_empty());

        let id = small_context(&mut thread).expect("a context");
        fail_next(SurfmanCall::CreateSurfaceObjects, 1);
        thread.handle_swap_buffers(None, vec![id], 0);
        assert!(thread.lost_contexts.contains_key(&id));
        assert_eq!(*told.lock(), vec![(TEST_WEBVIEW_ID, id.0)]);
        assert_eq!(thread.restore_webgl_context(id), Ok(()));

        let resize = |thread: &mut WebGLThread, width| {
            let (size, _receiver) = channel().expect("a channel");
            thread.resize_webgl_context(id, Size2D::new(width, 4), size)
        };
        // Not a reset: the context stays.
        fail_next(SurfmanCall::CreateSurfaceObjects, 1);
        assert!(resize(&mut thread, 8).is_err());
        assert!(thread.make_current_if_needed(id).is_ok());
        assert_eq!(resize(&mut thread, 8), Ok(()));

        // A reset: it is lost, and restored in the size that was asked for.
        make_up_a_reset(&mut thread, id);
        thread.contexts[&id]
            .status_read
            .set(Some(Instant::now() + Duration::from_secs(60)));
        fail_next(SurfmanCall::CreateSurfaceObjects, 1);
        assert!(resize(&mut thread, 16).is_err());
        assert_eq!(
            thread.lost_contexts[&id].resized_to,
            Some(Size2D::new(16, 4))
        );
        assert_eq!(thread.restore_webgl_context(id), Ok(()));
        assert_eq!(thread.cached_context_info[&id].size.width, 16);
        assert_eq!(thread.remove_webgl_context(id), Ok(()));
    }
    /// Keeps what the thread tells the pages.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn record_told(thread: &mut WebGLThread) -> Arc<parking_lot::Mutex<Vec<(WebViewId, u64)>>> {
        let told = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let record = told.clone();
        thread.tell_of_lost = Box::new(move |lost| record.lock().extend(lost));
        told
    }

    /// A context that the driver does not make current is lost: its page is told, and it can
    /// be restored.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn a_context_that_cannot_be_made_current_is_lost() {
        use servo_base::id::{TEST_PAINTER_ID, TEST_WEBVIEW_ID};

        let (mut thread, thread_sender, swap_chains) = thread_of_a_test();
        let webgl_chan = WebGLChan(thread_sender);
        let told = record_told(&mut thread);
        let other = small_context(&mut thread).expect("another context");
        for mutably in [false, true] {
            told.lock().clear();
            let id = small_context(&mut thread).expect("a context");
            thread.bound_context_id = None;
            thread.failing_call.set(Some(DriverCall::MakeCurrent));
            let failed = if mutably {
                thread.make_current_if_needed_mut(id).is_err()
            } else {
                thread.make_current_if_needed(id).is_err()
            };
            assert!(failed, "mutably: {mutably}");
            assert!(!thread.contexts.contains_key(&id));
            assert!(thread.lost_contexts.contains_key(&id));
            assert!(swap_chains.get(id).is_none(), "a swap chain stayed");
            assert!(thread.make_current_if_needed(id).is_err(), "still lost");
            assert!(thread.make_current_if_needed(other).is_ok());
            assert_eq!(*told.lock(), vec![(TEST_WEBVIEW_ID, id.0)]);

            assert_eq!(thread.restore_webgl_context(id), Ok(()));
            assert!(thread.make_current_if_needed(id).is_ok());
            assert_eq!(thread.remove_webgl_context(id), Ok(()));
        }

        // A swap, which asked for the context with `expect`.
        let id = small_context(&mut thread).expect("a context");
        thread.bound_context_id = None;
        thread.failing_call.set(Some(DriverCall::MakeCurrent));
        told.lock().clear();
        thread.handle_swap_buffers(None, vec![id], 0);
        assert!(thread.lost_contexts.contains_key(&id));
        assert_eq!(*told.lock(), vec![(TEST_WEBVIEW_ID, id.0)]);
        assert_eq!(
            thread.lose_contexts(TEST_PAINTER_ID, &webgl_chan),
            vec![(TEST_WEBVIEW_ID, other.0)]
        );
        told.lock().clear();

        // The same call at the end of a restore leaves the context lost.
        thread.failing_call.set(Some(DriverCall::MakeCurrent));
        assert!(thread.restore_webgl_context(id).is_err());
        assert!(thread.lost_contexts.contains_key(&id));
        assert_eq!(thread.restore_webgl_context(id), Ok(()));

        // And at the end of making a context, which the page then never gets.
        thread.failing_call.set(Some(DriverCall::MakeCurrent));
        assert!(small_context(&mut thread).is_err());
        assert_eq!(thread.contexts.len(), 1);
        assert_eq!(thread.lost_contexts.len(), 1, "only `other`");
        assert_eq!(thread.cached_context_info.len(), 2);
        assert!(told.lock().is_empty(), "of a restore or a new context");
        // surfman panics on the drop of a context that is left.
        assert_eq!(thread.remove_webgl_context(id), Ok(()));
    }

    /// WebRender gives a picture back to the swap chain that it took it from: a context that
    /// is lost in between keeps its chain until then.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn a_context_lost_while_webrender_holds_its_picture_keeps_its_swap_chain() {
        let (mut thread, thread_sender, swap_chains) = thread_of_a_test();
        let webgl_chan = WebGLChan(thread_sender);
        let busy = thread.busy_webgl_context_map.clone();
        let told = record_told(&mut thread);
        let lose_while_busy = |thread: &mut WebGLThread| {
            let id = small_context(thread).expect("a context");
            busy.write().insert(id, 1);
            thread.bound_context_id = None;
            thread.failing_call.set(Some(DriverCall::MakeCurrent));
            assert!(thread.make_current_if_needed(id).is_err());
            assert!(swap_chains.get(id).is_some(), "the chain is gone");
            assert!(told.lock().is_empty(), "told while it is held");
            id
        };
        let given_back = |thread: &mut WebGLThread, id| {
            busy.write().insert(id, 0);
            thread.handle_msg(WebGLMsg::FinishedRenderingToContext(id), &webgl_chan);
            assert!(swap_chains.get(id).is_none(), "the chain stayed");
            assert!(thread.held_contexts.is_empty());
        };

        let id = lose_while_busy(&mut thread);
        assert!(thread.lost_contexts.contains_key(&id));
        thread.handle_msg(WebGLMsg::FinishedRenderingToContext(id), &webgl_chan);
        assert!(swap_chains.get(id).is_some(), "it is still busy");
        assert!(thread.restore_webgl_context(id).is_err());
        assert!(swap_chains.get(id).is_some(), "a refused restore took it");
        given_back(&mut thread, id);
        assert_eq!(*told.lock(), vec![(servo_base::id::TEST_WEBVIEW_ID, id.0)]);
        told.lock().clear();
        assert_eq!(thread.restore_webgl_context(id), Ok(()));
        assert_eq!(thread.remove_webgl_context(id), Ok(()));

        // The page removes it meanwhile.
        let id = lose_while_busy(&mut thread);
        assert_eq!(thread.remove_webgl_context(id), Ok(()));
        assert!(thread.lost_contexts.is_empty());
        assert!(thread.cached_context_info.is_empty());
        assert!(swap_chains.get(id).is_some(), "the removal took it");
        assert_eq!(busy.read().get(&id), Some(&1), "the count is gone");
        given_back(&mut thread, id);
        assert!(told.lock().is_empty(), "the page had removed it");

        // Its painter is lost meanwhile.
        let id = lose_while_busy(&mut thread);
        thread.lose_contexts(servo_base::id::TEST_PAINTER_ID, &webgl_chan);
        assert!(swap_chains.get(id).is_none(), "the chain stayed");
        assert!(thread.held_contexts.is_empty());
        assert_eq!(thread.remove_webgl_context(id), Ok(()));

        // The thread ends meanwhile: surfman panics on the drop of a context that is left.
        let id = lose_while_busy(&mut thread);
        assert!(thread.handle_msg(WebGLMsg::Exit, &webgl_chan));
        assert!(swap_chains.get(id).is_none(), "the chain stayed");
    }

    /// News of a loss that arrive after a restore would mark the context as lost for good.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn a_lost_context_is_named_once() {
        use servo_base::id::{TEST_PAINTER_ID, TEST_WEBVIEW_ID};

        let (mut thread, thread_sender, _) = thread_of_a_test();
        let webgl_chan = WebGLChan(thread_sender);
        let id = small_context(&mut thread).expect("a context");
        assert_eq!(
            thread.lose_contexts(TEST_PAINTER_ID, &webgl_chan),
            vec![(TEST_WEBVIEW_ID, id.0)]
        );
        assert_eq!(thread.lose_contexts(TEST_PAINTER_ID, &webgl_chan), vec![]);
        // Also not after a restore that fails.
        thread.failing_call.set(Some(DriverCall::MakeCurrent));
        assert!(thread.restore_webgl_context(id).is_err());
        assert_eq!(thread.lose_contexts(TEST_PAINTER_ID, &webgl_chan), vec![]);
        // A new loss is a new one.
        assert_eq!(thread.restore_webgl_context(id), Ok(()));
        assert_eq!(
            thread.lose_contexts(TEST_PAINTER_ID, &webgl_chan),
            vec![(TEST_WEBVIEW_ID, id.0)]
        );
        assert_eq!(thread.remove_webgl_context(id), Ok(()));
    }

    /// Removing a context does not end the thread when a call of the driver fails: the context
    /// is forgotten, and the answer is an error.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn a_context_is_removed_when_a_call_of_the_driver_fails() {
        let (mut thread, ..) = thread_of_a_test();
        let told = record_told(&mut thread);
        for call in [
            DriverCall::MakeCurrent,
            DriverCall::DestroySwapChain,
            DriverCall::DestroyContext,
        ] {
            for marked_for_deletion in [false, true] {
                let id = small_context(&mut thread).expect("a context");
                thread
                    .contexts
                    .get_mut(&id)
                    .expect("it")
                    .marked_for_deletion = marked_for_deletion;
                thread.bound_context_id = None;
                thread.failing_call.set(Some(call));
                let removed = thread.remove_webgl_context(id);
                assert!(removed.is_err(), "{call:?}");
                assert_eq!(thread.failing_call.get(), None, "{call:?}");
                assert!(thread.contexts.is_empty(), "{call:?}");
                assert!(thread.lost_contexts.is_empty(), "{call:?}");
                assert!(thread.cached_context_info.is_empty(), "{call:?}");
                assert!(told.lock().is_empty(), "{call:?}");
            }
        }
        let next = small_context(&mut thread).expect("the next context");
        assert_eq!(thread.remove_webgl_context(next), Ok(()));
    }

    /// A swap or a clearing that fails (made up here) loses that one context and tells its
    /// page. A context whose picture WebRender holds is freed, and its page told, only when
    /// WebRender gives the picture back.
    #[test]
    fn a_swap_that_fails_loses_its_context_only() {
        use servo_base::generic_channel::channel;
        use servo_base::id::TEST_WEBVIEW_ID;
        use servo_canvas_traits::webgl::WebGLCommandBacktrace;

        let (mut thread, thread_sender, swap_chains) = thread_of_a_test();
        let webgl_chan = WebGLChan(thread_sender);
        let told = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let record = told.clone();
        thread.tell_of_lost = Box::new(move |lost| record.lock().extend(lost));
        let create = |thread: &mut WebGLThread| {
            thread
                .create_webgl_context(
                    None,
                    TEST_WEBVIEW_ID,
                    WebGLVersion::WebGL1,
                    Size2D::new(4, 4),
                    GLContextAttributes {
                        alpha: true,
                        depth: true,
                        stencil: true,
                        antialias: false,
                        premultiplied_alpha: true,
                        preserve_drawing_buffer: true,
                    },
                )
                .expect("a context")
                .0
        };
        let swap = |thread: &mut WebGLThread, id| {
            thread.handle_swap_buffers(None, vec![id], 0);
        };
        let answers = |thread: &mut WebGLThread, id| {
            let (sender, receiver) = channel().expect("a channel");
            thread.handle_webgl_command(
                id,
                WebGLCommand::GetContextAttributes(sender),
                WebGLCommandBacktrace {},
            );
            receiver.recv().is_ok()
        };
        let other = create(&mut thread);

        for step in [SwapStep::Swap, SwapStep::Clear] {
            for held_by_webrender in [false, true] {
                let case = format!("{step:?}, held: {held_by_webrender}");
                let failing = create(&mut thread);
                if held_by_webrender {
                    thread.busy_webgl_context_map.write().insert(failing, 1);
                }
                told.lock().clear();

                thread.failing_swap = Some(step);
                swap(&mut thread, failing);
                thread.failing_swap = None;

                assert!(!answers(&mut thread, failing), "{case}");
                // A swap that was queued before the page heard of it.
                swap(&mut thread, failing);
                if held_by_webrender {
                    assert!(told.lock().is_empty(), "{case}");
                    assert!(thread.restore_webgl_context(failing).is_err(), "{case}");
                    assert!(swap_chains.get(failing).is_some(), "{case}");
                    thread.busy_webgl_context_map.write().insert(failing, 0);
                    thread.handle_finished_rendering_to_context(failing);
                }
                assert_eq!(*told.lock(), vec![(TEST_WEBVIEW_ID, failing.0)], "{case}");
                assert!(swap_chains.get(failing).is_none(), "{case}");
                assert!(!thread.contexts.contains_key(&failing), "{case}");

                swap(&mut thread, other);
                assert!(answers(&mut thread, other), "{case}");
                assert_eq!(told.lock().len(), 1, "{case}");

                assert_eq!(thread.restore_webgl_context(failing), Ok(()), "{case}");
                swap(&mut thread, failing);
                assert!(answers(&mut thread, failing), "{case}");
                assert_eq!(told.lock().len(), 1, "{case}");
                assert_eq!(thread.remove_webgl_context(failing), Ok(()));
            }
        }

        // Removed by the page while WebRender holds it: freed once, and nothing to restore.
        let failing = create(&mut thread);
        thread.busy_webgl_context_map.write().insert(failing, 1);
        thread.failing_swap = Some(SwapStep::Swap);
        swap(&mut thread, failing);
        thread.failing_swap = None;
        assert_eq!(thread.remove_webgl_context(failing), Ok(()));
        thread.busy_webgl_context_map.write().insert(failing, 0);
        thread.handle_finished_rendering_to_context(failing);
        assert!(swap_chains.get(failing).is_none());
        assert!(!thread.contexts.contains_key(&failing));
        assert!(!thread.lost_contexts.contains_key(&failing));

        // Told when it is freed, and not named again by a loss of its painter.
        let failing = create(&mut thread);
        thread.busy_webgl_context_map.write().insert(failing, 1);
        thread.failing_swap = Some(SwapStep::Swap);
        swap(&mut thread, failing);
        thread.failing_swap = None;
        thread.busy_webgl_context_map.write().insert(failing, 0);
        told.lock().clear();
        thread.handle_finished_rendering_to_context(failing);
        assert_eq!(*told.lock(), vec![(TEST_WEBVIEW_ID, failing.0)]);
        assert_eq!(
            thread.lose_contexts(servo_base::id::TEST_PAINTER_ID, &webgl_chan),
            vec![(TEST_WEBVIEW_ID, other.0)]
        );
        assert_eq!(told.lock().len(), 1);
        assert_eq!(thread.remove_webgl_context(failing), Ok(()));
        assert_eq!(thread.remove_webgl_context(other), Ok(()));
    }

    /// ANGLE refuses a surface larger than any device makes with an error, where surfman
    /// asserted. A window surface is not tried here: ANGLE reads through a window pointer that
    /// it is given, so a made-up one is not refused.
    #[cfg(windows)]
    #[test]
    fn a_surface_that_angle_refuses_is_an_error() {
        let connection = surfman::Connection::new().expect("a connection");
        let adapter = connection
            .create_software_adapter()
            .expect("a software adapter");
        let device = connection.create_device(&adapter).expect("a device");
        // A build of this crate alone draws with WGL, which is not what Sisu ships.
        let surfman::GLApi::GLES = connection.gl_api() else {
            return;
        };
        let (mut context, _) = create_gl_context(
            &device,
            WebGLVersion::WebGL1.to_surfman_version(GlType::Gles),
            ContextAttributeFlags::ALPHA,
        )
        .expect("a context");

        let size = Size2D::new(1 << 20, 1 << 20);
        let surface = device.create_surface(
            &context,
            SurfaceAccess::GPUOnly,
            SurfaceType::Generic { size },
        );
        assert!(surface.is_err(), "a surface of {size:?}");
        device.destroy_context(&mut context).expect("destroyed");
    }

    /// A swap and a new image for a context that is lost do not ask its device, which is gone:
    /// the thread goes on, for this page and for every other.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_swap_and_an_image_key_for_a_lost_context_leave_the_thread_running() {
        use paint_api::PainterSurfmanDetails;
        use servo_base::generic_channel::channel;
        use servo_base::id::{TEST_PAINTER_ID, TEST_WEBVIEW_ID};
        use servo_canvas_traits::webgl::WebGLCommandBacktrace;

        let connection = surfman::Connection::new().expect("a connection");
        let adapter = connection
            .create_software_adapter()
            .expect("a software adapter");
        let painters = PainterSurfmanDetailsMap::default();
        painters.insert(
            TEST_PAINTER_ID,
            PainterSurfmanDetails {
                connection,
                adapter,
            },
        );
        let comm = crate::WebGLComm::new(
            CrossProcessPaintApi::dummy(),
            WebRenderExternalImageIdManager::default(),
            painters,
            |_| {},
        );
        let threads = comm.webgl_threads;
        let busy = comm.busy_webgl_context_map;
        let no_more_contexts = comm.no_more_contexts;
        let send = |msg| threads.0.send(msg).expect("the thread is there");

        let create = || {
            let (sender, receiver) = channel().expect("a channel");
            send(WebGLMsg::CreateContext(
                TEST_WEBVIEW_ID,
                WebGLVersion::WebGL1,
                Size2D::new(4, 4),
                GLContextAttributes {
                    alpha: true,
                    depth: false,
                    stencil: false,
                    antialias: false,
                    premultiplied_alpha: true,
                    preserve_drawing_buffer: false,
                },
                sender,
            ));
            let created = receiver.recv().expect("the thread answers");
            created.expect("a context").sender.context_id()
        };

        let lost = create();
        send(WebGLMsg::SetImageKey(
            lost,
            ImageKey::new(IdNamespace(1), 1),
        ));
        let (sender, receiver) = channel().expect("a channel");
        send(WebGLMsg::ClearPainterResources(
            TEST_PAINTER_ID,
            true,
            sender,
        ));
        assert_eq!(
            receiver.recv().expect("the thread answers"),
            vec![(TEST_WEBVIEW_ID, lost.0)]
        );

        send(WebGLMsg::SwapBuffers(vec![lost], None, 0));
        send(WebGLMsg::SetImageKey(
            lost,
            ImageKey::new(IdNamespace(1), 2),
        ));

        let new = create();
        let command = |command| {
            send(WebGLMsg::WebGLCommand(
                new,
                command,
                WebGLCommandBacktrace {},
            ))
        };
        command(WebGLCommand::ClearColor(1., 0., 0., 1.));
        command(WebGLCommand::Clear(gl::COLOR_BUFFER_BIT));
        let (sender, receiver) = channel().expect("a channel");
        command(WebGLCommand::ReadPixels(
            euclid::default::Rect::new(euclid::default::Point2D::new(0, 0), Size2D::new(1, 1)),
            gl::RGBA,
            gl::UNSIGNED_BYTE,
            sender,
        ));
        let (pixels, _) = receiver.recv().expect("the thread answers");
        assert_eq!(&pixels[..], &[255, 0, 0, 255]);

        let restore = |id| {
            let (sender, receiver) = channel().expect("a channel");
            send(WebGLMsg::RestoreContext(id, sender));
            receiver.recv().expect("the thread answers")
        };
        assert!(restore(new).is_err(), "a context that is not lost");
        // A resize while lost is what the context is restored at.
        let (sender, receiver) = channel().expect("a channel");
        let (size_sender, _size_receiver) = channel().expect("a channel");
        send(WebGLMsg::ResizeContext(
            lost,
            Size2D::new(2, 3),
            sender,
            size_sender,
        ));
        assert!(
            receiver.recv().expect("the thread answers").is_err(),
            "lost"
        );
        assert_eq!(restore(lost), Ok(()));
        assert!(restore(lost).is_err(), "restored already");
        let (sender, receiver) = channel().expect("a channel");
        send(WebGLMsg::WebGLCommand(
            lost,
            WebGLCommand::GetParameterInt4(
                servo_canvas_traits::webgl::ParameterInt4::Viewport,
                sender,
            ),
            WebGLCommandBacktrace {},
        ));
        assert_eq!(receiver.recv().expect("the thread answers"), [0, 0, 2, 3]);

        // Contexts that WebRender holds a picture of when they are lost: one that the page
        // removed before the loss, and one that it removes after.
        let removed_before = create();
        let removed_after = create();
        busy.write().insert(removed_before, 1);
        busy.write().insert(removed_after, 1);
        send(WebGLMsg::RemoveContext(removed_before));
        let (sender, receiver) = channel().expect("a channel");
        send(WebGLMsg::ClearPainterResources(
            TEST_PAINTER_ID,
            true,
            sender,
        ));
        receiver.recv().expect("the thread answers");
        send(WebGLMsg::RemoveContext(removed_after));
        assert!(restore(removed_before).is_err(), "removed before the loss");
        assert!(restore(removed_after).is_err(), "removed after the loss");
        assert!(!busy.read().contains_key(&removed_before));
        assert!(!busy.read().contains_key(&removed_after));

        no_more_contexts.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(restore(lost).is_err(), "too many losses");
        let (sender, receiver) = channel().expect("a channel");
        send(WebGLMsg::CreateContext(
            TEST_WEBVIEW_ID,
            WebGLVersion::WebGL1,
            Size2D::new(4, 4),
            GLContextAttributes {
                alpha: true,
                depth: false,
                stencil: false,
                antialias: false,
                premultiplied_alpha: true,
                preserve_drawing_buffer: false,
            },
            sender,
        ));
        assert!(receiver.recv().expect("the thread answers").is_err());

        send(WebGLMsg::Exit);
        comm.join_handle.join().expect("the thread ends well");
    }

    // ---------------------------------------------------------------------------------------
    // What a content process that was taken over can make GL do with the first process's memory
    // (check 34, F34 of docs/design/process-broker.md). These run the commands on a real GL
    // context, Mesa's software renderer, in this process: an old head dies of SIGSEGV in the
    // test binary, which is how the first process died.

    #[cfg(target_os = "linux")]
    mod on_a_context {
        use servo_base::generic_channel::{GenericSharedMemory, channel};
        use servo_canvas_traits::webgl::{WebGLBufferId, WebGLCommandBacktrace};
        use surfman::Connection;

        use super::*;

        /// A GL context made as the thread makes one, current on this thread, with a drawing
        /// buffer of 64 by 64 pixels.
        struct SoftwareContext {
            device: Device,
            context: Context,
            gl: Gl,
            state: GLState,
            attributes: GLContextAttributes,
        }

        impl SoftwareContext {
            fn new(webgl_version: WebGLVersion) -> SoftwareContext {
                let connection = Connection::new().expect("a connection");
                let adapter = connection
                    .create_software_adapter()
                    .expect("a software adapter");
                let device = connection.create_device(&adapter).expect("a device");
                let api_type = match connection.gl_api() {
                    surfman::GLApi::GL => GlType::Gl,
                    surfman::GLApi::GLES => GlType::Gles,
                };
                let attributes = GLContextAttributes {
                    alpha: true,
                    depth: true,
                    stencil: true,
                    antialias: false,
                    premultiplied_alpha: true,
                    preserve_drawing_buffer: false,
                };
                let requested_flags =
                    attributes.to_surfman_context_attribute_flags(webgl_version, api_type);
                let descriptor = device
                    .create_context_descriptor(&ContextAttributes {
                        version: webgl_version.to_surfman_version(api_type),
                        flags: requested_flags,
                    })
                    .expect("a context descriptor");
                let mut context = device
                    .create_context(&descriptor, None)
                    .expect("a GL context");
                let surface = device
                    .create_surface(
                        &context,
                        SurfaceAccess::GPUOnly,
                        SurfaceType::Generic {
                            size: Size2D::new(64, 64),
                        },
                    )
                    .expect("a surface");
                device
                    .bind_surface_to_context(&mut context, surface)
                    .map_err(|(error, _)| error)
                    .expect("a bound surface");
                device
                    .make_context_current(&context)
                    .expect("a current context");
                let gl = unsafe {
                    glow::Context::from_loader_function(|name| {
                        device.get_proc_address(&context, name)
                    })
                };
                let framebuffer = device
                    .context_surface_info(&context)
                    .expect("surface info")
                    .expect("a surface")
                    .framebuffer_object;
                unsafe {
                    gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer);
                    gl.viewport(0, 0, 64, 64);
                }
                let default_vao = WebGLImpl::create_vertex_array(&gl).map(|vao| {
                    unsafe { gl.bind_vertex_array(Some(vao.glow())) };
                    vao.glow()
                });
                let limits = GLLimits::detect(&gl, webgl_version);
                let draws = DrawState::new(
                    &gl,
                    webgl_version,
                    &limits,
                    default_vao,
                    set_restart_index(&device, &context),
                );
                let shaders = Shaders::new(
                    webgl_version,
                    api_type,
                    WebGLThread::get_glsl_version(&gl),
                    limits,
                );
                SoftwareContext {
                    device,
                    context,
                    gl,
                    state: GLState {
                        webgl_version,
                        requested_flags,
                        draws,
                        shaders,
                        ..Default::default()
                    },
                    attributes,
                }
            }

            fn apply(&mut self, command: WebGLCommand) {
                WebGLImpl::apply(
                    &self.device,
                    &self.context,
                    &self.gl,
                    &mut self.state,
                    &self.attributes,
                    command,
                    WebGLCommandBacktrace {},
                );
            }

            /// A buffer holding `bytes`, bound to `target`.
            fn buffer(&mut self, target: u32, bytes: &[u8]) {
                let (sender, receiver) = channel().expect("a channel");
                self.apply(WebGLCommand::CreateBuffer(sender));
                let id = receiver.recv().expect("an answer").expect("a buffer");
                self.apply(WebGLCommand::BindBuffer(target, Some(id)));
                let data = GenericSharedMemory::from_vec(bytes.to_vec());
                self.apply(WebGLCommand::BufferData(
                    target,
                    data.into(),
                    gl::STATIC_DRAW,
                ));
            }

            /// `ReadPixels` of the whole drawing buffer: the bytes the thread read.
            fn read_pixels(&mut self) -> usize {
                let (sender, receiver) = channel().expect("a channel");
                self.apply(WebGLCommand::ReadPixels(
                    euclid::default::Rect::new(
                        euclid::default::Point2D::new(0, 0),
                        Size2D::new(64, 64),
                    ),
                    gl::RGBA,
                    gl::UNSIGNED_BYTE,
                    sender,
                ));
                receiver.recv().expect("the pixels").0.len()
            }

            /// The first error that the driver reported since this was last asked. In a debug
            /// build `WebGLImpl::apply` reads GL's error at its end, which clears it, so that one
            /// comes from the state. GL still has the error of a command that returned early, or
            /// of a call that a test made itself.
            fn error(&mut self) -> u32 {
                let pending = unsafe { self.gl.get_error() };
                self.state.first_error.take().unwrap_or(pending)
            }

            /// A program that draws every fragment red from the vertices of attribute 0 (two
            /// floats), put in use.
            fn use_a_program(&mut self) {
                self.use_program(
                    "attribute vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }",
                    "void main() { gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }",
                    &["p"],
                );
            }

            /// Compile the sources of a new program, and link it with `attributes` at the
            /// locations 0, 1, 2...
            fn program(
                &mut self,
                vertex: &str,
                fragment: &str,
                attributes: &[&str],
            ) -> WebGLProgramId {
                let (sender, receiver) = channel().expect("a channel");
                self.apply(WebGLCommand::CreateProgram(sender));
                let id = receiver.recv().expect("an answer").expect("a program");
                for (kind, source) in [(gl::VERTEX_SHADER, vertex), (gl::FRAGMENT_SHADER, fragment)]
                {
                    unsafe {
                        let shader = self.gl.create_shader(kind).expect("a shader");
                        self.gl.shader_source(shader, source);
                        self.gl.compile_shader(shader);
                        assert!(self.gl.get_shader_compile_status(shader), "{source}");
                        self.gl.attach_shader(id.glow(), shader);
                    }
                }
                for (index, name) in (0..).zip(attributes) {
                    unsafe { self.gl.bind_attrib_location(id.glow(), index, name) };
                }
                assert!(self.link(id));
                id
            }

            /// A shader made by the thread, and compiled by it from what a page would send.
            fn shader(&mut self, kind: u32, source: &str) -> WebGLShaderId {
                let (sender, receiver) = channel().expect("a channel");
                self.apply(WebGLCommand::CreateShader(kind, sender));
                let id = receiver.recv().expect("an answer").expect("a shader");
                self.apply(WebGLCommand::CompileShader(
                    id,
                    source.to_owned(),
                    ShaderExtensions::default(),
                ));
                id
            }

            fn link(&mut self, id: WebGLProgramId) -> bool {
                let (sender, receiver) = channel().expect("a channel");
                self.apply(WebGLCommand::LinkProgram(id, sender));
                receiver.recv().expect("an answer").linked
            }

            fn use_program(
                &mut self,
                vertex: &str,
                fragment: &str,
                attributes: &[&str],
            ) -> WebGLProgramId {
                let id = self.program(vertex, fragment, attributes);
                self.apply(WebGLCommand::UseProgram(Some(id)));
                id
            }

            /// Whether a draw of the first three vertices is let through to GL.
            fn allows_a_draw(&mut self) -> bool {
                let vertices = Vertices::Range {
                    mode: gl::TRIANGLES,
                    first: 0,
                    count: 3,
                };
                self.state.draws.allows(&self.gl, vertices, 1)
            }

            /// Clear the drawing buffer to transparent black.
            fn clear(&mut self) {
                unsafe {
                    self.gl.clear_color(0., 0., 0., 0.);
                    self.gl.clear(gl::COLOR_BUFFER_BIT);
                }
            }

            /// Whether anything was drawn since `clear`.
            fn drawn(&mut self) -> bool {
                let (sender, receiver) = channel().expect("a channel");
                self.apply(WebGLCommand::ReadPixels(
                    euclid::default::Rect::new(
                        euclid::default::Point2D::new(0, 0),
                        Size2D::new(64, 64),
                    ),
                    gl::RGBA,
                    gl::UNSIGNED_BYTE,
                    sender,
                ));
                receiver
                    .recv()
                    .expect("the pixels")
                    .0
                    .iter()
                    .any(|b| *b != 0)
            }

            /// The three vertices of a triangle that covers the middle, in a buffer bound to
            /// ARRAY_BUFFER and used for attribute 0, which is enabled.
            fn triangle(&mut self) {
                let vertices: Vec<u8> = [-1.0f32, -1.0, 1.0, -1.0, 0.0, 1.0]
                    .iter()
                    .flat_map(|value| value.to_ne_bytes())
                    .collect();
                self.buffer(gl::ARRAY_BUFFER, &vertices);
                self.apply(WebGLCommand::VertexAttribPointer(
                    0,
                    2,
                    gl::FLOAT,
                    false,
                    0,
                    0,
                ));
                self.apply(WebGLCommand::EnableVertexAttribArray(0));
            }
        }

        impl Drop for SoftwareContext {
            fn drop(&mut self) {
                let _ = self.device.destroy_context(&mut self.context);
            }
        }

        /// The other tests here ask for the error once, after many commands: an error of any of
        /// them must still be there, also when commands without one came after it.
        #[test]
        fn an_error_that_the_driver_reports_is_seen_by_the_tests() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            assert_eq!(context.error(), gl::NO_ERROR, "the control");
            // No capability has this number.
            context.apply(WebGLCommand::Enable(0x1234));
            context.apply(WebGLCommand::Enable(gl::BLEND));
            assert_eq!(context.error(), gl::INVALID_ENUM);
            assert_eq!(context.error(), gl::NO_ERROR, "it is told once");
        }

        /// The read into memory is sized `width * height * bytes per pixel`, whatever pack state
        /// the process has set: 16,384 bytes for 64 by 64 RGBA, where a row length of 65,536 would
        /// make GL write 16 MiB.
        #[test]
        fn check_34_a_read_of_pixels_ignores_the_pack_state_that_the_process_set() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            assert_eq!(context.read_pixels(), 16_384, "the control");
            for (name, value) in [
                (gl::PACK_ROW_LENGTH, 65_536),
                (gl::PACK_SKIP_ROWS, 30),
                (gl::PACK_SKIP_PIXELS, 30),
            ] {
                context.apply(WebGLCommand::PixelStorei(name, value));
                assert_eq!(context.read_pixels(), 16_384, "pack state {name:#x}");
            }
            for (name, value) in [
                (gl::PACK_ROW_LENGTH, 65_536),
                (gl::PACK_SKIP_ROWS, 65_536),
                (gl::PACK_SKIP_PIXELS, 65_536),
            ] {
                context.apply(WebGLCommand::PixelStorei(name, value));
            }
            assert_eq!(context.read_pixels(), 16_384, "all three");
            assert_eq!(context.error(), gl::NO_ERROR);
        }

        /// An upload reads as many bytes as the size names, so what it names that the data does
        /// not hold is refused, and the unpack state that the process set is not used.
        #[test]
        fn check_34_an_upload_does_not_read_past_its_data() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            let upload = |size: u32, bytes: usize| WebGLCommand::TexImage2D {
                target: gl::TEXTURE_2D,
                level: 0,
                internal_format: TexFormat::RGBA,
                size: Size2D::new(size, size),
                format: TexFormat::RGBA,
                data_type: TexDataType::UnsignedByte,
                effective_data_type: gl::UNSIGNED_BYTE,
                unpacking_alignment: 4,
                alpha_treatment: None,
                y_axis_treatment: YAxisTreatment::AsIs,
                pixel_format: None,
                data: GenericSharedMemory::from_vec(vec![7; bytes]).into(),
            };
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::CreateTexture(sender));
            let texture = receiver.recv().expect("an answer").expect("a texture");
            context.apply(WebGLCommand::BindTexture(gl::TEXTURE_2D, Some(texture)));
            // The data of 64 by 64 is 16,384 bytes. With a row length of 65,536 GL would read 16
            // MiB from it.
            for (name, value) in [
                (gl::UNPACK_ROW_LENGTH, 65_536),
                (gl::UNPACK_IMAGE_HEIGHT, 65_536),
                (gl::UNPACK_SKIP_ROWS, 60),
                (gl::UNPACK_SKIP_PIXELS, 60),
            ] {
                context.apply(WebGLCommand::PixelStorei(name, value));
            }
            context.apply(upload(64, 16_384));
            // Short data is not uploaded (and does not crash the thread); an unknown type neither.
            context.apply(upload(64, 16_383));
            context.apply(upload(64, 0));
            context.apply(upload(65_535, 16_384));
            assert_eq!(context.error(), gl::NO_ERROR);
            assert_eq!(context.read_pixels(), 16_384);
        }

        /// A `ClientWaitSync` that asks whether the fence is signalled reaches GL; one that would
        /// wait does not. The fence is signalled, so that a wait that is made answers at once, and
        /// with another answer than a refusal.
        #[test]
        fn check_34_a_wait_for_a_fence_is_no_longer_than_the_page_is_told() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::FenceSync(sender));
            let sync = receiver.recv().expect("a fence");
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::Finish(sender));
            receiver.recv().expect("an answer");

            let mut wait = |timeout| {
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::ClientWaitSync(sync, 0, timeout, sender));
                receiver.recv().expect("an answer")
            };
            assert_eq!(wait(0), gl::ALREADY_SIGNALED);
            for timeout in [
                1,
                1_000_000_000,
                0x8000_0000,
                0xFFFF_FFFF,
                0x1_0000_0000,
                u64::MAX,
            ] {
                assert_eq!(wait(timeout), gl::WAIT_FAILED, "{timeout} ns");
            }
        }

        /// A sync is known by a number that the thread hands out, for its own context only. A number
        /// that stands for no sync is answered without the driver, which would take it for an
        /// address.
        #[test]
        fn check_34_a_number_that_is_no_sync_does_not_reach_gl() {
            fn id(number: u64) -> WebGLSyncId {
                WebGLSyncId::maybe_new(number).expect("not zero")
            }
            fn fence(context: &mut SoftwareContext) -> WebGLSyncId {
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::FenceSync(sender));
                receiver.recv().expect("a fence")
            }
            fn is_sync(context: &mut SoftwareContext, number: u64) -> bool {
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::IsSync(id(number), sender));
                receiver.recv().expect("an answer")
            }
            fn wait(context: &mut SoftwareContext, number: u64) -> u32 {
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::ClientWaitSync(id(number), 0, 0, sender));
                receiver.recv().expect("an answer")
            }
            fn status(context: &mut SoftwareContext, number: u64) -> u32 {
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::GetSyncParameter(
                    id(number),
                    gl::SYNC_STATUS,
                    sender,
                ));
                receiver.recv().expect("an answer")
            }

            let mut first = SoftwareContext::new(WebGLVersion::WebGL2);
            assert_eq!(fence(&mut first), id(1));
            assert_eq!(fence(&mut first), id(2));

            // No sync has this number. The answers alone do not show that the driver was not
            // asked: it may look the number up too, and `apply` clears GL's error. So the test
            // looks at the table as well.
            assert!(first.state.syncs.get(id(3)).is_none());
            assert!(!is_sync(&mut first, 3));
            assert_eq!(wait(&mut first, 3), gl::WAIT_FAILED);
            assert_eq!(status(&mut first, 3), 0);
            first.apply(WebGLCommand::WaitSync(id(3), 0, -1));
            first.apply(WebGLCommand::DeleteSync(id(3)));

            // The control: a number that was handed out reaches GL.
            let (sender, receiver) = channel().expect("a channel");
            first.apply(WebGLCommand::Finish(sender));
            receiver.recv().expect("an answer");
            assert!(is_sync(&mut first, 1));
            assert_eq!(wait(&mut first, 1), gl::ALREADY_SIGNALED);
            assert_eq!(status(&mut first, 1), gl::SIGNALED);

            // Another context, while the syncs of the first one live.
            let mut second = SoftwareContext::new(WebGLVersion::WebGL2);
            assert!(!is_sync(&mut second, 1));
            assert_eq!(fence(&mut second), id(1));
            assert!(is_sync(&mut second, 1));

            first
                .device
                .make_context_current(&first.context)
                .expect("a current context");
            first.apply(WebGLCommand::DeleteSync(id(1)));
            assert!(first.state.syncs.get(id(1)).is_none());
            assert!(!is_sync(&mut first, 1));
            assert_eq!(wait(&mut first, 1), gl::WAIT_FAILED);
            assert!(is_sync(&mut first, 2));
            assert_eq!(fence(&mut first), id(3), "no number is used twice");
        }

        /// A draw that reads from the address that the process names, rather than from a buffer,
        /// does not reach GL; nor does a pointer to such an address. The controls (a draw from
        /// buffers, a pointer at an offset of a buffer) do.
        #[test]
        fn check_34_a_draw_or_a_pointer_without_a_buffer_does_not_reach_gl() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            // Three vertices of two floats in a buffer, three indices in another.
            let vertices: Vec<u8> = [-1.0f32, -1.0, 1.0, -1.0, 0.0, 1.0]
                .iter()
                .flat_map(|value| value.to_ne_bytes())
                .collect();
            let indices: Vec<u8> = [0u16, 1, 2]
                .iter()
                .flat_map(|value| value.to_ne_bytes())
                .collect();
            context.buffer(gl::ARRAY_BUFFER, &vertices);
            context.apply(WebGLCommand::VertexAttribPointer(
                0,
                2,
                gl::FLOAT,
                false,
                0,
                0,
            ));
            context.apply(WebGLCommand::EnableVertexAttribArray(0));
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &indices);
            let draw = |offset: u32| WebGLCommand::DrawElements {
                mode: gl::TRIANGLES,
                count: 3,
                type_: gl::UNSIGNED_SHORT,
                offset,
            };
            let draw_instanced = |offset: u32| WebGLCommand::DrawElementsInstanced {
                mode: gl::TRIANGLES,
                count: 3,
                type_: gl::UNSIGNED_SHORT,
                offset,
                primcount: 1,
            };
            context.use_a_program();
            context.clear();
            context.apply(draw(0));
            assert_eq!(context.error(), gl::NO_ERROR, "the control draws");
            assert!(context.drawn(), "the control draws");
            context.clear();
            context.apply(draw_instanced(0));
            assert!(context.drawn(), "the control draws, instanced");
            // The pointer of the attribute: with no buffer bound to ARRAY_BUFFER, an offset is a
            // client pointer. The attribute keeps its buffer if the pointer is refused, and the
            // draw that follows reads from it.
            context.apply(WebGLCommand::BindBuffer(gl::ARRAY_BUFFER, None));
            context.apply(WebGLCommand::VertexAttribPointer(
                0,
                2,
                gl::FLOAT,
                false,
                0,
                0x7000_0010,
            ));
            context.apply(WebGLCommand::VertexAttribPointer2f(
                0,
                2,
                false,
                0,
                0x7000_0010,
            ));
            context.apply(WebGLCommand::VertexAttribIPointer(
                0,
                2,
                gl::INT,
                0,
                0x7000_0010,
            ));
            context.apply(draw(0));
            context.apply(WebGLCommand::DrawArrays {
                mode: gl::TRIANGLES,
                first: 0,
                count: 3,
            });

            // The indices: with no buffer bound to ELEMENT_ARRAY_BUFFER, the offset is the
            // address that the indices are read from.
            context.apply(WebGLCommand::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, None));
            context.apply(draw(0x10));
            context.apply(draw_instanced(0x10));
            assert_eq!(context.error(), gl::NO_ERROR);
            assert_eq!(context.read_pixels(), 16_384, "the thread is there");
        }

        /// A draw reads from the buffers of the attributes that are enabled, so it is not made
        /// while an enabled attribute has no buffer: in a compatibility context that array is a
        /// client array, read at `first * stride` from the pointer (or from null), an address
        /// that the process chooses. No program in use is refused too (WebGL refuses both at the
        /// script). The pointers with a stride that WebGL does not allow are refused.
        #[test]
        fn check_34_a_draw_with_no_program_or_an_enabled_array_without_a_buffer_is_not_made() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            let draws = |first: u32| {
                [
                    WebGLCommand::DrawArrays {
                        mode: gl::TRIANGLES,
                        first: first as i32,
                        count: 3,
                    },
                    WebGLCommand::DrawArraysInstanced {
                        mode: gl::TRIANGLES,
                        first: first as i32,
                        count: 3,
                        primcount: 1,
                    },
                ]
            };

            // No program in use, the arrays are in buffers: nothing is drawn (the fixed
            // function pipeline would draw from them), and the control with a program does.
            context.triangle();
            context.clear();
            for draw in draws(0) {
                context.apply(draw);
            }
            assert!(!context.drawn(), "no program in use: nothing is drawn");
            context.use_a_program();
            context.clear();
            for draw in draws(0) {
                context.apply(draw);
            }
            assert!(context.drawn(), "the control: a program in use draws");

            // The sequences that the second review gave: an array that is enabled and never had
            // a buffer, and one whose pointer (at offset 0, which is allowed) has none bound; a
            // draw reads at `first * stride`. With a program in use, and with none, whichever of
            // the two rules a draw meets, the thread is still there.
            for with_a_program in [true, false] {
                let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
                if with_a_program {
                    context.use_a_program();
                }
                context.apply(WebGLCommand::EnableVertexAttribArray(0));
                for first in [0x0010_0000, 0x0100_0000, 0x4000_0000] {
                    for draw in draws(first) {
                        context.apply(draw);
                    }
                }
                context.apply(WebGLCommand::BindBuffer(gl::ARRAY_BUFFER, None));
                context.apply(WebGLCommand::VertexAttribPointer(
                    0,
                    4,
                    gl::FLOAT,
                    false,
                    252,
                    0,
                ));
                for first in [0x0010_0000, 0x0100_0000, 0x4000_0000] {
                    for draw in draws(first) {
                        context.apply(draw);
                    }
                }
                context.buffer(
                    gl::ELEMENT_ARRAY_BUFFER,
                    &[0u16, 1, 2]
                        .iter()
                        .flat_map(|value| value.to_ne_bytes())
                        .collect::<Vec<u8>>(),
                );
                for command in [
                    WebGLCommand::DrawElements {
                        mode: gl::TRIANGLES,
                        count: 3,
                        type_: gl::UNSIGNED_SHORT,
                        offset: 0,
                    },
                    WebGLCommand::DrawElementsInstanced {
                        mode: gl::TRIANGLES,
                        count: 3,
                        type_: gl::UNSIGNED_SHORT,
                        offset: 0,
                        primcount: 1,
                    },
                ] {
                    context.apply(command);
                }
                assert_eq!(context.read_pixels(), 16_384, "the thread is there");
            }

            // The rule itself, asked of what the thread knows. With a program in use, a draw is read
            // only from buffers while every enabled array has one, whichever attribute it is; where
            // a draw that reaches Mesa's client arrays does not die (a null pointer is skipped),
            // only this tells the rule from its absence.
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            context.use_a_program();
            context.triangle();
            assert!(
                context.allows_a_draw(),
                "attribute 0 has a buffer, the others are disabled"
            );
            let attributes = unsafe { context.gl.get_parameter_i32(gl::MAX_VERTEX_ATTRIBS) };
            assert!(attributes >= 8, "{attributes} attributes");
            for index in 1..attributes as u32 {
                context.apply(WebGLCommand::EnableVertexAttribArray(index));
                assert!(
                    !context.allows_a_draw(),
                    "attribute {index} is enabled and has no buffer"
                );
                context.apply(WebGLCommand::DisableVertexAttribArray(index));
                assert!(context.allows_a_draw(), "attribute {index} is disabled");
            }
            // Attribute 0 enabled with no buffer (a pointer at offset 0 that has none bound).
            context.apply(WebGLCommand::BindBuffer(gl::ARRAY_BUFFER, None));
            context.apply(WebGLCommand::VertexAttribPointer(
                0,
                2,
                gl::FLOAT,
                false,
                0,
                0,
            ));
            assert!(
                !context.allows_a_draw(),
                "attribute 0 is enabled and has no buffer"
            );
            context.apply(WebGLCommand::DisableVertexAttribArray(0));
            assert!(context.allows_a_draw());

            // Another array that is enabled and has no buffer, while attribute 0 has one.
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            context.use_a_program();
            context.triangle();
            context.apply(WebGLCommand::EnableVertexAttribArray(1));
            context.clear();
            for draw in draws(0x0100_0000) {
                context.apply(draw);
            }
            assert!(
                !context.drawn(),
                "an enabled array without a buffer: no draw"
            );
            context.apply(WebGLCommand::DisableVertexAttribArray(1));
            for draw in draws(0) {
                context.apply(draw);
            }
            assert!(context.drawn(), "the control, with it disabled, draws");

            // A stride that WebGL does not allow (0 to 255) is not set: the pointer keeps the
            // stride it had.
            let stride_of_attribute_0 = |context: &SoftwareContext| {
                let mut value = [0f32; 4];
                unsafe {
                    context.gl.get_vertex_attrib_parameter_f32_slice(
                        0,
                        gl::VERTEX_ATTRIB_ARRAY_STRIDE,
                        &mut value,
                    );
                }
                value[0] as i32
            };
            for (stride, kept) in [(8, 8), (255, 255), (256, 255), (-1, 255), (1 << 20, 255)] {
                context.apply(WebGLCommand::VertexAttribPointer(
                    0,
                    2,
                    gl::FLOAT,
                    false,
                    stride,
                    0,
                ));
                assert_eq!(stride_of_attribute_0(&context), kept, "stride {stride}");
            }
            assert_eq!(context.error(), gl::NO_ERROR);
        }

        // -----------------------------------------------------------------------------------
        // Check 34 (#1064): what a draw reads is in the buffers that it names. These ask the rule,
        // and not only for the pixels.

        fn bytes_of<T: Copy, const N: usize>(values: &[T], bytes: fn(T) -> [u8; N]) -> Vec<u8> {
            values.iter().flat_map(|value| bytes(*value)).collect()
        }

        fn create_buffer(context: &mut SoftwareContext) -> WebGLBufferId {
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::CreateBuffer(sender));
            receiver.recv().expect("an answer").expect("a buffer")
        }

        fn buffer_data(context: &mut SoftwareContext, target: u32, bytes: &[u8]) {
            context.apply(WebGLCommand::BufferData(
                target,
                GenericSharedMemory::from_vec(bytes.to_vec()).into(),
                gl::STATIC_DRAW,
            ));
        }

        fn draw_elements(count: i32, type_: u32, offset: u32) -> WebGLCommand {
            WebGLCommand::DrawElements {
                mode: gl::TRIANGLES,
                count,
                type_,
                offset,
            }
        }

        /// Whether the thread refused a draw since this was last asked.
        fn refused(context: &mut SoftwareContext) -> bool {
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::TakeDrawError(sender));
            receiver.recv().expect("an answer")
        }

        /// Run `command`, and say whether it was a draw that reached GL.
        fn draws(context: &mut SoftwareContext, command: WebGLCommand) -> bool {
            assert!(!refused(context), "nothing was refused before");
            context.apply(command);
            !refused(context)
        }

        /// A context with a program in use and three vertices for attribute 0.
        fn with_a_triangle(version: WebGLVersion) -> SoftwareContext {
            let mut context = SoftwareContext::new(version);
            match version {
                WebGLVersion::WebGL1 => context.use_a_program(),
                WebGLVersion::WebGL2 => {
                    context.use_program(
                        "#version 150\nin vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }",
                        "#version 150\nout vec4 c; void main() { c = vec4(1.0); }",
                        &["p"],
                    );
                },
            }
            context.triangle();
            context
        }

        /// A program that captures a `vec2` and a `float` of each vertex, in use.
        fn use_a_capturing_program(context: &mut SoftwareContext, mode: u32) -> WebGLProgramId {
            let id = context.program(
                "#version 150\nin vec2 p; out vec2 a; out float b; \
                 void main() { a = p; b = p.x; gl_Position = vec4(p, 0.0, 1.0); }",
                "#version 150\nout vec4 c; void main() { c = vec4(1.0); }",
                &["p"],
            );
            unsafe {
                context
                    .gl
                    .transform_feedback_varyings(id.glow(), &["a", "b"], mode);
            }
            assert!(context.link(id));
            context.apply(WebGLCommand::UseProgram(Some(id)));
            id
        }

        /// A new buffer of `len` bytes, bound to the binding `index` of transform feedback.
        fn feedback_buffer(context: &mut SoftwareContext, index: u32, len: usize) -> WebGLBufferId {
            let id = create_buffer(context);
            let target = gl::TRANSFORM_FEEDBACK_BUFFER;
            context.apply(WebGLCommand::BindBuffer(target, Some(id)));
            buffer_data(context, target, &vec![0; len]);
            context.apply(WebGLCommand::BindBufferBase(target, index, Some(id)));
            id
        }

        /// Give the buffer `id` another length.
        fn resize(context: &mut SoftwareContext, id: WebGLBufferId, len: usize) {
            let target = gl::TRANSFORM_FEEDBACK_BUFFER;
            context.apply(WebGLCommand::BindBuffer(target, Some(id)));
            buffer_data(context, target, &vec![0; len]);
        }

        fn points(count: i32) -> WebGLCommand {
            WebGLCommand::DrawArrays {
                mode: gl::POINTS,
                first: 0,
                count,
            }
        }

        fn new_transform_feedback(context: &mut SoftwareContext) -> u32 {
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::CreateTransformFeedback(sender));
            receiver.recv().expect("an object")
        }

        fn bind_transform_feedback(context: &mut SoftwareContext, id: u32) {
            context.apply(WebGLCommand::BindTransformFeedback(
                gl::TRANSFORM_FEEDBACK,
                id,
            ));
        }

        fn begin(context: &mut SoftwareContext, mode: u32) {
            context.apply(WebGLCommand::BeginTransformFeedback(mode));
        }

        fn end(context: &mut SoftwareContext) {
            context.apply(WebGLCommand::EndTransformFeedback());
        }

        #[test]
        fn check_34_transform_feedback_writes_only_what_fits_into_its_buffers() {
            let mut context = with_a_triangle(WebGLVersion::WebGL2);
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 2]);
            let elements = || draw_elements(3, gl::UNSIGNED_BYTE, 0);
            let instanced = |count, primcount| WebGLCommand::DrawArraysInstanced {
                mode: gl::POINTS,
                first: 0,
                count,
                primcount,
            };

            // Separate buffers: 8 bytes of a vertex in one, 4 in the other.
            use_a_capturing_program(&mut context, gl::SEPARATE_ATTRIBS);
            let first = feedback_buffer(&mut context, 0, 3 * 8);
            let second = feedback_buffer(&mut context, 1, 3 * 4);
            begin(&mut context, gl::POINTS);
            assert!(draws(&mut context, points(3)), "the control");
            assert!(!draws(&mut context, points(1)), "they are full");
            end(&mut context);
            assert!(draws(&mut context, elements()), "nothing is written");

            for (id, len) in [(first, 3 * 8), (second, 3 * 4)] {
                resize(&mut context, id, len - 1);
                begin(&mut context, gl::POINTS);
                assert!(!draws(&mut context, points(3)), "a byte short");
                assert!(!draws(&mut context, instanced(1, 3)), "instances");
                assert!(draws(&mut context, instanced(1, 2)));
                assert!(!draws(&mut context, points(1)), "after the draws before");
                end(&mut context);
                resize(&mut context, id, len);
            }

            // The number of vertices does not overflow.
            begin(&mut context, gl::POINTS);
            assert!(!draws(&mut context, instanced(1 << 16, 1 << 16)));
            // No index and no other primitive.
            assert!(!draws(&mut context, elements()));
            assert!(!draws(
                &mut context,
                WebGLCommand::DrawElementsInstanced {
                    mode: gl::POINTS,
                    count: 3,
                    type_: gl::UNSIGNED_BYTE,
                    offset: 0,
                    primcount: 1,
                }
            ));
            assert!(!draws(
                &mut context,
                WebGLCommand::DrawArrays {
                    mode: gl::TRIANGLES,
                    first: 0,
                    count: 3,
                }
            ));

            // A buffer that gets shorter or longer while it is written to.
            resize(&mut context, first, 8);
            assert!(!draws(&mut context, points(2)), "shorter");
            resize(&mut context, first, 100 * 8);
            resize(&mut context, second, 100 * 4);
            assert!(!draws(&mut context, points(4)), "longer than at the begin");

            // While it is paused, nothing is written and every draw is made.
            context.apply(WebGLCommand::PauseTransformFeedback());
            assert!(draws(&mut context, elements()));
            assert!(draws(&mut context, points(3)));
            context.apply(WebGLCommand::ResumeTransformFeedback());
            assert!(!draws(&mut context, elements()), "resumed");
            assert!(draws(&mut context, points(3)), "the pause is not counted");
            end(&mut context);

            // A range of a buffer.
            context.apply(WebGLCommand::BindBufferRange(
                gl::TRANSFORM_FEEDBACK_BUFFER,
                1,
                Some(second),
                4,
                8,
            ));
            begin(&mut context, gl::POINTS);
            assert!(!draws(&mut context, points(3)), "the range holds two");
            assert!(draws(&mut context, points(2)));
            end(&mut context);

            // A buffer that is gone.
            begin(&mut context, gl::POINTS);
            context.apply(WebGLCommand::DeleteBuffer(second));
            assert!(!draws(&mut context, points(1)));
            end(&mut context);

            // One buffer for both: 12 bytes of a vertex. Whole primitives only.
            use_a_capturing_program(&mut context, gl::INTERLEAVED_ATTRIBS);
            feedback_buffer(&mut context, 0, 3 * 12);
            let triangles = |count| WebGLCommand::DrawArrays {
                mode: gl::TRIANGLES,
                first: 0,
                count,
            };
            begin(&mut context, gl::TRIANGLES);
            assert!(draws(&mut context, triangles(2)), "no triangle");
            assert!(draws(&mut context, triangles(3)), "one");
            assert!(!draws(&mut context, triangles(3)), "two");
            end(&mut context);
        }

        /// Each transform feedback object has its own buffers, and its own count of what it has
        /// written.
        #[test]
        fn check_34_each_transform_feedback_object_is_held_to_its_own_buffers() {
            let mut context = with_a_triangle(WebGLVersion::WebGL2);
            // Both now: GL does not set varyings while transform feedback is active.
            let other = use_a_capturing_program(&mut context, gl::INTERLEAVED_ATTRIBS);
            let program = use_a_capturing_program(&mut context, gl::INTERLEAVED_ATTRIBS);
            let bind = bind_transform_feedback;
            let object = new_transform_feedback(&mut context);

            feedback_buffer(&mut context, 0, 2 * 12);
            begin(&mut context, gl::POINTS);
            assert!(draws(&mut context, points(1)));
            // It cannot be left while it is active.
            bind(&mut context, object);
            assert!(!draws(&mut context, points(2)), "still the default one");
            context.apply(WebGLCommand::PauseTransformFeedback());

            bind(&mut context, object);
            feedback_buffer(&mut context, 0, 3 * 12);
            begin(&mut context, gl::POINTS);
            assert!(draws(&mut context, points(3)));
            assert!(!draws(&mut context, points(1)));
            // GL does not delete it now.
            context.apply(WebGLCommand::DeleteTransformFeedback(object));
            assert!(!draws(&mut context, points(1)), "still full");
            end(&mut context);

            bind(&mut context, 0);
            context.apply(WebGLCommand::ResumeTransformFeedback());
            assert!(!draws(&mut context, points(2)), "one is written already");
            assert!(draws(&mut context, points(1)));

            // Another program than it was begun with.
            context.apply(WebGLCommand::PauseTransformFeedback());
            context.apply(WebGLCommand::UseProgram(Some(other)));
            context.apply(WebGLCommand::ResumeTransformFeedback());
            assert!(draws(&mut context, points(3)), "GL has not resumed");
            context.apply(WebGLCommand::UseProgram(Some(program)));
            context.apply(WebGLCommand::ResumeTransformFeedback());
            assert!(!draws(&mut context, points(1)), "full");
            end(&mut context);

            // What a deleted object had bound is forgotten.
            bind(&mut context, object);
            context.apply(WebGLCommand::DeleteTransformFeedback(object));
            assert!(context.state.draws.transform_feedback_is_default());
        }

        /// GL does not link a program that a paused transform feedback uses.
        #[test]
        fn check_34_a_link_that_gl_refuses_changes_nothing() {
            // Two vertices fit by the mode that is linked, and more by the one that is asked for.
            for (linked, asked, first, second) in [
                (
                    gl::SEPARATE_ATTRIBS,
                    gl::INTERLEAVED_ATTRIBS,
                    100 * 12,
                    2 * 4,
                ),
                (
                    gl::INTERLEAVED_ATTRIBS,
                    gl::SEPARATE_ATTRIBS,
                    2 * 12,
                    100 * 4,
                ),
            ] {
                let mut context = with_a_triangle(WebGLVersion::WebGL2);
                let program = use_a_capturing_program(&mut context, linked);
                feedback_buffer(&mut context, 0, 3 * 12);
                feedback_buffer(&mut context, 1, 3 * 4);
                begin(&mut context, gl::POINTS);
                context.apply(WebGLCommand::PauseTransformFeedback());

                let object = new_transform_feedback(&mut context);
                bind_transform_feedback(&mut context, object);
                feedback_buffer(&mut context, 0, first);
                feedback_buffer(&mut context, 1, second);
                unsafe {
                    context
                        .gl
                        .transform_feedback_varyings(program.glow(), &["a", "b"], asked);
                }
                context.link(program);
                context.apply(WebGLCommand::UseProgram(Some(program)));
                begin(&mut context, gl::POINTS);
                assert!(!draws(&mut context, points(3)), "{linked:#x}: as linked");
                assert!(draws(&mut context, points(2)), "{linked:#x}: the control");
                end(&mut context);

                // The link of a new program counts, also if GL gives it the name of the old one.
                context.apply(WebGLCommand::UseProgram(None));
                context.apply(WebGLCommand::DeleteProgram(program));
                use_a_capturing_program(&mut context, asked);
                begin(&mut context, gl::POINTS);
                assert!(draws(&mut context, points(3)), "{asked:#x}: a new program");
                end(&mut context);
            }
        }

        /// The state is told of a link, or of a new program, that has the name of the program of a
        /// paused transform feedback, as if GL had not refused the link or had given the name out
        /// again.
        #[test]
        fn check_34_transform_feedback_does_not_go_on_with_another_program_of_the_same_name() {
            let nothing: fn(&mut SoftwareContext, WebGLProgramId) = |_, _| {};
            let linked: fn(&mut SoftwareContext, WebGLProgramId) = |context, id| {
                let info = WebGLImpl::program_link_info(&context.gl, id);
                assert!(info.linked);
                context.state.draws.program_linked(&context.gl, id, &info);
            };
            let created: fn(&mut SoftwareContext, WebGLProgramId) =
                |context, id| context.state.draws.program_created(id);

            for (name, change, goes_on) in [
                ("the control", nothing, true),
                ("a link", linked, false),
                ("a new program", created, false),
            ] {
                let mut context = with_a_triangle(WebGLVersion::WebGL2);
                let program = use_a_capturing_program(&mut context, gl::INTERLEAVED_ATTRIBS);
                feedback_buffer(&mut context, 0, 3 * 12);
                begin(&mut context, gl::POINTS);
                assert!(draws(&mut context, points(1)), "{name}: before");
                context.apply(WebGLCommand::PauseTransformFeedback());
                change(&mut context, program);
                assert!(draws(&mut context, points(1)), "{name}: while paused");
                context.apply(WebGLCommand::ResumeTransformFeedback());
                assert_eq!(draws(&mut context, points(1)), goes_on, "{name}: resumed");
                end(&mut context);

                // A new begin after a real link counts from the start.
                assert!(context.link(program));
                context.apply(WebGLCommand::UseProgram(Some(program)));
                begin(&mut context, gl::POINTS);
                assert!(draws(&mut context, points(3)), "{name}: begun again");
                assert!(!draws(&mut context, points(1)), "{name}: full");
                end(&mut context);
            }
        }

        #[test]
        fn check_34_transform_feedback_is_not_begun_if_gl_does_not_say_that_it_is_active() {
            let mut context = with_a_triangle(WebGLVersion::WebGL2);
            use_a_capturing_program(&mut context, gl::INTERLEAVED_ATTRIBS);
            feedback_buffer(&mut context, 0, 3 * 12);
            let is_active = |context: &SoftwareContext| unsafe {
                context.gl.get_parameter_bool(gl::TRANSFORM_FEEDBACK_ACTIVE)
            };
            begin(&mut context, gl::POINTS);
            assert!(is_active(&context), "the control");
            end(&mut context);

            context.state.draws.forget_active_feedback();
            begin(&mut context, gl::POINTS);
            assert!(!is_active(&context));
            assert!(draws(&mut context, points(3)), "nothing is written");
        }

        #[test]
        fn check_34_an_indexed_draw_reads_only_vertices_that_are_in_the_buffer() {
            let mut context = with_a_triangle(WebGLVersion::WebGL1);
            let shorts = |values: &[u16]| bytes_of(values, u16::to_ne_bytes);
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &shorts(&[0, 1, 2, 0, 1, 3]));
            context.clear();
            assert!(draws(&mut context, draw_elements(3, gl::UNSIGNED_SHORT, 0)));
            assert!(context.drawn(), "the control draws");
            context.clear();
            assert!(
                !draws(&mut context, draw_elements(3, gl::UNSIGNED_SHORT, 6)),
                "vertex 3 is not in the buffer"
            );
            assert!(!context.drawn());
            assert!(!draws(
                &mut context,
                draw_elements(6, gl::UNSIGNED_SHORT, 0)
            ));
            let instanced = |primcount| WebGLCommand::DrawElementsInstanced {
                mode: gl::TRIANGLES,
                count: 6,
                type_: gl::UNSIGNED_SHORT,
                offset: 0,
                primcount,
            };
            assert!(!draws(&mut context, instanced(1)));
            assert!(
                draws(&mut context, instanced(0)),
                "no instance reads nothing"
            );
            assert!(!draws(&mut context, instanced(-1)));

            // The indices themselves: in the buffer, on a multiple of their size, of a type of
            // theirs.
            for (count, type_, offset) in [
                (6, gl::UNSIGNED_SHORT, 2),
                (1, gl::UNSIGNED_SHORT, 12),
                (1, gl::UNSIGNED_SHORT, 1),
                (1, gl::UNSIGNED_SHORT, u32::MAX - 1),
                (-1, gl::UNSIGNED_SHORT, 0),
                (i32::MAX, gl::UNSIGNED_INT, 0),
                (1, gl::FLOAT, 0),
            ] {
                assert!(
                    !draws(&mut context, draw_elements(count, type_, offset)),
                    "{count} of {type_:#x} at {offset}"
                );
            }

            // Not on a multiple of their size, where every index would be vertex 0.
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &[0; 8]);
            for (type_, offset, expected) in [
                (gl::UNSIGNED_SHORT, 1, false),
                (gl::UNSIGNED_SHORT, 2, true),
                (gl::UNSIGNED_INT, 2, false),
                (gl::UNSIGNED_INT, 4, true),
            ] {
                assert_eq!(
                    draws(&mut context, draw_elements(1, type_, offset)),
                    expected,
                    "{type_:#x} at {offset}"
                );
            }

            // Bytes and 32-bit indices.
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 2, 3]);
            assert!(draws(&mut context, draw_elements(3, gl::UNSIGNED_BYTE, 0)));
            assert!(!draws(&mut context, draw_elements(3, gl::UNSIGNED_BYTE, 1)));
            let ints = bytes_of(&[2, 1, 0, 0x0001_0000], u32::to_ne_bytes);
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &ints);
            assert!(draws(&mut context, draw_elements(3, gl::UNSIGNED_INT, 0)));
            assert!(!draws(&mut context, draw_elements(3, gl::UNSIGNED_INT, 4)));

            // The buffer of the vertices is made shorter; its length counts, and not the one it
            // had when the pointer was set.
            buffer_data(&mut context, gl::ARRAY_BUFFER, &[0; 16]);
            assert!(!draws(&mut context, draw_elements(3, gl::UNSIGNED_INT, 0)));
            assert!(draws(&mut context, draw_elements(2, gl::UNSIGNED_INT, 4)));
        }

        /// The highest index is remembered, and forgotten with every change of the indices.
        #[test]
        fn check_34_a_change_of_the_indices_is_seen() {
            let mut context = with_a_triangle(WebGLVersion::WebGL2);
            let draw = || draw_elements(3, gl::UNSIGNED_BYTE, 0);
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 2, 9]);
            assert!(draws(&mut context, draw()));

            let write = |context: &mut SoftwareContext, offset, byte| {
                context.apply(WebGLCommand::BufferSubData(
                    gl::ELEMENT_ARRAY_BUFFER,
                    offset,
                    GenericSharedMemory::from_vec(vec![byte]).into(),
                ));
            };
            write(&mut context, 2, 3);
            assert!(!draws(&mut context, draw()), "BufferSubData");
            write(&mut context, 2, 2);
            assert!(draws(&mut context, draw()));
            // Outside of the buffer nothing is written, here or by GL.
            write(&mut context, 4, 3);
            write(&mut context, -1, 3);
            assert!(draws(&mut context, draw()));

            buffer_data(&mut context, gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 3]);
            assert!(!draws(&mut context, draw()), "BufferData");
            buffer_data(&mut context, gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 2, 9]);
            assert!(draws(&mut context, draw()));

            // Within one buffer: the 9 over the 2.
            context.apply(WebGLCommand::CopyBufferSubData(
                gl::ELEMENT_ARRAY_BUFFER,
                gl::ELEMENT_ARRAY_BUFFER,
                3,
                2,
                1,
            ));
            assert!(!draws(&mut context, draw()), "CopyBufferSubData");

            // GL refuses the usage and keeps what it had, so nothing is known of the buffer.
            buffer_data(&mut context, gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 9]);
            context.apply(WebGLCommand::BufferData(
                gl::ELEMENT_ARRAY_BUFFER,
                GenericSharedMemory::from_vec(vec![0, 1, 2]).into(),
                0x1234,
            ));
            assert!(!draws(&mut context, draw()), "a BufferData that GL refused");

            // A BufferSubData that GL does not take, as nothing is bound there.
            let indices = create_buffer(&mut context);
            let bind = || WebGLCommand::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, Some(indices));
            context.apply(bind());
            buffer_data(&mut context, gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 9]);
            unsafe { context.gl.bind_buffer(gl::ELEMENT_ARRAY_BUFFER, None) };
            write(&mut context, 2, 2);
            context.apply(bind());
            assert!(!draws(&mut context, draw()), "GL still has the 9");
            write(&mut context, 2, 2);
            assert!(draws(&mut context, draw()));
        }

        /// GL is given offsets as signed 32-bit numbers, so a buffer is no longer than they reach.
        /// The memory is never touched, because the data is refused before GL sees it.
        #[test]
        fn check_34_a_buffer_is_no_longer_than_an_offset_reaches() {
            let mut context = with_a_triangle(WebGLVersion::WebGL2);
            assert!(context.allows_a_draw(), "the control");
            context.apply(WebGLCommand::VertexAttribPointer(
                0,
                2,
                gl::FLOAT,
                false,
                0,
                1 << 31,
            ));
            assert!(context.allows_a_draw(), "the pointer is as it was");
            let data = vec![0u8; 1 << 31];
            let draws = &mut context.state.draws;
            draws.buffer_data(&context.gl, gl::ARRAY_BUFFER, &data, gl::STATIC_DRAW);
            assert!(!context.allows_a_draw());
        }

        /// A buffer of indices is never bound where GL writes into it, nor other data where GL
        /// reads indices, and a number of a buffer is not used twice.
        #[test]
        fn check_34_a_buffer_holds_indices_or_other_data() {
            let mut context = with_a_triangle(WebGLVersion::WebGL2);
            let bound = |context: &SoftwareContext, name| unsafe {
                context.gl.get_parameter_i32(name) != 0
            };
            let indices = create_buffer(&mut context);
            let other = create_buffer(&mut context);
            let copied = create_buffer(&mut context);
            for (target, id) in [
                (gl::ELEMENT_ARRAY_BUFFER, indices),
                (gl::COPY_READ_BUFFER, indices),
                (gl::PIXEL_PACK_BUFFER, other),
                (gl::COPY_WRITE_BUFFER, copied),
            ] {
                context.apply(WebGLCommand::BindBuffer(target, Some(id)));
            }
            assert!(bound(&context, gl::COPY_READ_BUFFER_BINDING));
            buffer_data(&mut context, gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 2]);
            buffer_data(&mut context, gl::COPY_WRITE_BUFFER, &[0, 1, 9]);
            assert!(draws(&mut context, draw_elements(3, gl::UNSIGNED_BYTE, 0)));

            // Other data is not copied into indices.
            context.apply(WebGLCommand::CopyBufferSubData(
                gl::COPY_WRITE_BUFFER,
                gl::COPY_READ_BUFFER,
                0,
                0,
                3,
            ));
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::GetBufferSubData(
                gl::COPY_READ_BUFFER,
                0,
                3,
                sender,
            ));
            assert_eq!(receiver.recv().expect("the indices").to_vec(), [0, 1, 2]);

            context.apply(WebGLCommand::BindBuffer(gl::PIXEL_PACK_BUFFER, None));
            for target in [
                gl::PIXEL_PACK_BUFFER,
                gl::TRANSFORM_FEEDBACK_BUFFER,
                gl::UNIFORM_BUFFER,
            ] {
                context.apply(WebGLCommand::BindBuffer(target, Some(indices)));
            }
            for target in [gl::TRANSFORM_FEEDBACK_BUFFER, gl::UNIFORM_BUFFER] {
                context.apply(WebGLCommand::BindBufferBase(target, 0, Some(indices)));
            }
            assert!(!bound(&context, gl::PIXEL_PACK_BUFFER_BINDING));
            assert!(!bound(&context, gl::TRANSFORM_FEEDBACK_BUFFER_BINDING));
            assert!(!bound(&context, gl::UNIFORM_BUFFER_BINDING));
            context.apply(WebGLCommand::BindBuffer(
                gl::ELEMENT_ARRAY_BUFFER,
                Some(copied),
            ));
            assert!(
                draws(&mut context, draw_elements(3, gl::UNSIGNED_BYTE, 0)),
                "the buffer of indices is still bound"
            );
            context.buffer(gl::TEXTURE_BUFFER, &[0; 4]);
            assert!(!bound(&context, gl::TEXTURE_BUFFER_BINDING));

            context.apply(WebGLCommand::DeleteBuffer(indices));
            assert!(!draws(&mut context, draw_elements(3, gl::UNSIGNED_BYTE, 0)));
            for _ in 0..4 {
                let new = create_buffer(&mut context);
                assert!(![indices, other, copied].contains(&new), "{new:?}");
                context.apply(WebGLCommand::DeleteBuffer(new));
            }
            context.apply(WebGLCommand::BindBuffer(
                gl::ELEMENT_ARRAY_BUFFER,
                Some(indices),
            ));
            assert!(
                !bound(&context, gl::ELEMENT_ARRAY_BUFFER_BINDING),
                "a buffer that is gone"
            );
        }

        /// WebGL 2 starts a new primitive at the highest number of the type of the indices, which
        /// names no vertex. In WebGL 1 it is an index like the others.
        #[test]
        fn check_34_the_restart_index_names_no_vertex_in_webgl_2() {
            let indices = [0, 1, 2, u8::MAX, 0, 1, 2];
            let draw = || draw_elements(7, gl::UNSIGNED_BYTE, 0);
            let mut context = with_a_triangle(WebGLVersion::WebGL2);
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &indices);
            context.clear();
            assert!(draws(&mut context, draw()));
            assert!(context.drawn());
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &[u8::MAX; 7]);
            assert!(draws(&mut context, draw()), "no vertex at all");
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 2, u8::MAX, 0, 1, 3]);
            assert!(!draws(&mut context, draw()), "vertex 3 beside a restart");

            // Another process can disable it: then the index names a vertex.
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &indices);
            context.apply(WebGLCommand::Disable(gl::PRIMITIVE_RESTART_FIXED_INDEX));
            assert!(!draws(&mut context, draw()));

            let mut context = with_a_triangle(WebGLVersion::WebGL1);
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &indices);
            assert!(!draws(&mut context, draw()));
        }

        /// The same on a desktop GL older than 4.3, which is told the number to restart at. That is
        /// the number of the type of each draw's indices, and no draw without it is cut.
        #[test]
        fn check_34_an_older_desktop_gl_starts_a_new_primitive_too() {
            let mut context = with_a_triangle(WebGLVersion::WebGL2);
            let set_index = set_restart_index(&context.device, &context.context);
            let set_index = set_index.expect("glPrimitiveRestartIndex");
            context
                .state
                .draws
                .restart_by_number(&context.gl, set_index);
            // Two corners, and the third one for every other index of 8 and of 16 bits.
            let corners = [-1.0f32, -1.0, 1.0, -1.0].into_iter();
            let vertices: Vec<f32> = corners
                .chain([0.0, 1.0].into_iter().cycle().take(2 * 65_534))
                .collect();
            let array = bytes_of(&vertices, f32::to_ne_bytes);
            buffer_data(&mut context, gl::ARRAY_BUFFER, &array);

            let shorts = |values: &[u16]| bytes_of(values, u16::to_ne_bytes);
            let ints = |values: &[u32]| bytes_of(values, u32::to_ne_bytes);
            // Three indices of a triangle in the first place; is it drawn?
            for (what, type_, indices, is_drawn) in [
                ("8 bits", gl::UNSIGNED_BYTE, vec![0, 1, 2], true),
                (
                    "8 bits, restart",
                    gl::UNSIGNED_BYTE,
                    vec![0, 1, u8::MAX],
                    false,
                ),
                (
                    "16 bits, 255",
                    gl::UNSIGNED_SHORT,
                    shorts(&[0, 1, 255]),
                    true,
                ),
                (
                    "16 bits, restart",
                    gl::UNSIGNED_SHORT,
                    shorts(&[0, 1, u16::MAX]),
                    false,
                ),
                (
                    "32 bits, 65535",
                    gl::UNSIGNED_INT,
                    ints(&[0, 1, 65_535]),
                    true,
                ),
                (
                    "32 bits, restart",
                    gl::UNSIGNED_INT,
                    ints(&[0, 1, u32::MAX]),
                    false,
                ),
            ] {
                context.buffer(gl::ELEMENT_ARRAY_BUFFER, &indices);
                context.clear();
                assert!(draws(&mut context, draw_elements(3, type_, 0)), "{what}");
                assert_eq!(context.drawn(), is_drawn, "{what}");
            }

            // A triangle after the restart, and a vertex beside it that is not there.
            context.buffer(
                gl::ELEMENT_ARRAY_BUFFER,
                &ints(&[0, u32::MAX, 0, 1, 2, u32::MAX, 65_536]),
            );
            context.clear();
            assert!(draws(&mut context, draw_elements(5, gl::UNSIGNED_INT, 0)));
            assert!(context.drawn());
            assert!(!draws(&mut context, draw_elements(7, gl::UNSIGNED_INT, 0)));

            // Restart is off for a draw without indices.
            assert!(draws(&mut context, draw_elements(5, gl::UNSIGNED_INT, 0)));
            assert!(unsafe { context.gl.is_enabled(gl::PRIMITIVE_RESTART) });
            assert!(draws(
                &mut context,
                WebGLCommand::DrawArrays {
                    mode: gl::TRIANGLES,
                    first: 0,
                    count: 3,
                }
            ));
            assert!(!unsafe { context.gl.is_enabled(gl::PRIMITIVE_RESTART) });
        }

        /// The driver has GLSL 4.30, and words in 3.30 that GLSL ES does not have, but the thread
        /// hands it no such source, whoever sends one. A shader that was refused is not compiled.
        #[test]
        fn check_34_only_the_shader_languages_of_webgl_reach_gl() {
            let compiles = |webgl_version, source: &str| {
                let mut context = SoftwareContext::new(webgl_version);
                let id = context.shader(gl::VERTEX_SHADER, source);
                let by_the_thread = unsafe { context.gl.get_shader_compile_status(id.glow()) };
                let by_gl = unsafe {
                    context.gl.shader_source(id.glow(), source);
                    context.gl.compile_shader(id.glow());
                    context.gl.get_shader_compile_status(id.glow())
                };
                (by_the_thread, by_gl)
            };
            let body = "void main() { gl_Position = vec4(1.0); }\n";
            assert_eq!(compiles(WebGLVersion::WebGL1, body), (true, true));
            assert!(compiles(WebGLVersion::WebGL2, &format!("#version 300 es\n{body}")).0);
            for before in [
                "#version 150\n",
                "#version 330\n",
                "#version 330\nnoperspective out float v;\n",
                "#version 430\n",
            ] {
                assert_eq!(
                    compiles(WebGLVersion::WebGL2, &format!("{before}{body}")),
                    (false, true),
                    "{before}"
                );
            }
        }

        /// The driver gets what the thread makes of a source, not the source: ANGLE renames what
        /// a shader declares, and what it does to make a shader safe comes with that.
        #[test]
        fn check_34_the_driver_gets_the_translation_of_the_thread() {
            for (webgl_version, vertex) in [
                (
                    WebGLVersion::WebGL1,
                    "uniform vec4 moved; void main() { gl_Position = moved; }",
                ),
                (
                    WebGLVersion::WebGL2,
                    "#version 300 es\nuniform vec4 moved; void main() { gl_Position = moved; }",
                ),
            ] {
                let mut context = SoftwareContext::new(webgl_version);
                let fragment = match webgl_version {
                    WebGLVersion::WebGL1 => "void main() { gl_FragColor = vec4(1.0); }",
                    WebGLVersion::WebGL2 => {
                        "#version 300 es\nprecision mediump float; out vec4 c; \
                         void main() { c = vec4(1.0); }"
                    },
                };
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::CreateProgram(sender));
                let program = receiver.recv().expect("an answer").expect("a program");
                for (kind, source) in [(gl::VERTEX_SHADER, vertex), (gl::FRAGMENT_SHADER, fragment)]
                {
                    let shader = context.shader(kind, source);
                    context.apply(WebGLCommand::AttachShader(program, shader));
                }
                assert!(context.link(program), "{webgl_version:?}");
                let uniform = unsafe { context.gl.get_active_uniform(program.glow(), 0) };
                assert_eq!(uniform.expect("a uniform").name, "_umoved");
            }
        }

        /// The driver has geometry shaders in the versions that a WebGL 2 shader is translated to.
        #[test]
        fn check_34_only_vertex_and_fragment_shaders_are_made() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            for (kind, expected) in [
                (gl::VERTEX_SHADER, true),
                (gl::FRAGMENT_SHADER, true),
                (gl::GEOMETRY_SHADER, false),
            ] {
                let by_gl = unsafe { context.gl.create_shader(kind) };
                assert!(by_gl.is_ok(), "the driver has {kind:#x}");
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::CreateShader(kind, sender));
                let shader = receiver.recv().expect("an answer");
                assert_eq!(shader.is_some(), expected, "{kind:#x}");
            }
        }

        /// Also where no array is enabled, so that no buffer is too short for the index.
        #[test]
        fn check_34_an_index_is_not_higher_than_the_limit_of_the_driver() {
            let mut context = with_a_triangle(WebGLVersion::WebGL2);
            context.apply(WebGLCommand::DisableVertexAttribArray(0));
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 2, 3, u8::MAX]);
            context.state.draws.set_max_element_index(2);
            assert!(draws(&mut context, draw_elements(3, gl::UNSIGNED_BYTE, 0)));
            assert!(!draws(&mut context, draw_elements(3, gl::UNSIGNED_BYTE, 1)));
            assert!(
                draws(&mut context, draw_elements(1, gl::UNSIGNED_BYTE, 4)),
                "the restart index is no index"
            );
        }

        /// Every attribute that the program reads has the vertices, each column of a matrix and
        /// the ones that advance with the instance too. One that it does not read may be short.
        #[test]
        fn check_34_each_attribute_that_a_draw_reads_is_long_enough() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            context.use_program(
                "#version 150\nin vec2 p; in mat2 m; \
                 void main() { gl_Position = vec4(m * p, 0.0, 1.0); }",
                "#version 150\nout vec4 c; void main() { c = vec4(1.0); }",
                &["p", "m"],
            );
            let arrays = |first, count, primcount| WebGLCommand::DrawArraysInstanced {
                mode: gl::TRIANGLES,
                first,
                count,
                primcount,
            };
            context.triangle();
            // The columns of the matrix are the attributes 1 and 2: 6 floats, so 3 vertices.
            for index in [1, 2] {
                context.apply(WebGLCommand::VertexAttribPointer(
                    index,
                    2,
                    gl::FLOAT,
                    false,
                    0,
                    0,
                ));
                context.apply(WebGLCommand::EnableVertexAttribArray(index));
            }
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 2]);
            let elements = |primcount| WebGLCommand::DrawElementsInstanced {
                mode: gl::TRIANGLES,
                count: 3,
                type_: gl::UNSIGNED_BYTE,
                offset: 0,
                primcount,
            };
            assert!(draws(&mut context, arrays(0, 3, 1)));
            assert!(draws(&mut context, elements(1)));
            for (first, count) in [
                (1, 3),
                (0, 4),
                (3, 1),
                (i32::MAX, i32::MAX),
                (-1, 1),
                (0, -1),
            ] {
                assert!(
                    !draws(&mut context, arrays(first, count, 1)),
                    "{count} from {first}"
                );
            }
            assert!(draws(&mut context, arrays(100, 0, 1)), "nothing is read");
            assert!(!draws(
                &mut context,
                WebGLCommand::DrawArrays {
                    mode: gl::TRIANGLES,
                    first: 0,
                    count: 4,
                }
            ));

            // The second column alone begins later, and so has a vertex less.
            let second_column = |offset, stride| {
                WebGLCommand::VertexAttribPointer(2, 2, gl::FLOAT, false, stride, offset)
            };
            context.apply(second_column(4, 0));
            assert!(!draws(&mut context, arrays(0, 3, 1)));
            assert!(!draws(&mut context, elements(1)));
            assert!(draws(&mut context, arrays(0, 2, 1)));
            context.apply(second_column(4, 4));
            assert!(draws(&mut context, arrays(0, 3, 1)), "4 bytes apart");
            context.apply(second_column(0, 0));

            // One step for each two instances: 3 vertices are 6 instances.
            context.apply(WebGLCommand::VertexAttribDivisor {
                index: 2,
                divisor: 2,
            });
            for (primcount, expected) in [(6, true), (7, false)] {
                assert_eq!(draws(&mut context, arrays(0, 3, primcount)), expected);
                assert_eq!(draws(&mut context, elements(primcount)), expected);
            }

            // Attribute 3 is not read by the program.
            context.apply(WebGLCommand::VertexAttribPointer(
                3,
                4,
                gl::FLOAT,
                false,
                0,
                16,
            ));
            context.apply(WebGLCommand::EnableVertexAttribArray(3));
            assert!(draws(&mut context, arrays(0, 3, 1)));
        }

        /// The buffers and the pointers belong to the vertex array that is bound.
        #[test]
        fn check_34_each_vertex_array_has_its_own_buffers() {
            let mut context = with_a_triangle(WebGLVersion::WebGL2);
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 2]);
            let draw = || draw_elements(3, gl::UNSIGNED_BYTE, 0);
            assert!(draws(&mut context, draw()));
            let bound = |context: &SoftwareContext| unsafe {
                context.gl.get_parameter_i32(gl::VERTEX_ARRAY_BINDING)
            };
            let first = bound(&context);
            assert_ne!(first, 0, "the thread's own, and not GL's");

            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::CreateVertexArray(sender));
            let id = receiver.recv().expect("an answer").expect("a vertex array");
            context.apply(WebGLCommand::BindVertexArray(Some(id)));
            assert!(!draws(&mut context, draw()), "it has no indices");
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &[0, 1, 2]);
            assert!(draws(&mut context, draw()), "no array is enabled");
            context.triangle();
            buffer_data(&mut context, gl::ARRAY_BUFFER, &[0; 8]);
            assert!(!draws(&mut context, draw()), "one vertex");

            context.apply(WebGLCommand::BindVertexArray(None));
            assert!(draws(&mut context, draw()), "the first one is as it was");

            context.apply(WebGLCommand::BindVertexArray(Some(id)));
            assert!(!draws(&mut context, draw()));
            assert_ne!(bound(&context), first);
            context.apply(WebGLCommand::DeleteVertexArray(id));
            assert_eq!(bound(&context), first, "the first one is bound again");
            assert!(draws(&mut context, draw()));
            context.apply(WebGLCommand::BindVertexArray(Some(id)));
            assert_eq!(bound(&context), first, "the other one is gone");
            assert!(draws(&mut context, draw()));
        }

        /// The program in use reads two uniform blocks of 16 bytes each.
        fn with_two_uniform_blocks() -> (SoftwareContext, WebGLProgramId) {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            let program = context.use_program(
                "#version 150\nin vec2 p; layout(std140) uniform A { vec4 a; }; \
                 void main() { gl_Position = vec4(p, 0.0, 1.0) + a; }",
                "#version 150\nlayout(std140) uniform B { vec4 b; }; out vec4 c; \
                 void main() { c = vec4(1.0) + b; }",
                &["p"],
            );
            context.triangle();
            (context, program)
        }

        #[test]
        fn check_34_a_draw_has_a_long_enough_buffer_for_each_uniform_block() {
            let (mut context, program) = with_two_uniform_blocks();
            let draw = || WebGLCommand::DrawArrays {
                mode: gl::TRIANGLES,
                first: 0,
                count: 3,
            };
            let block = i64::from(unsafe {
                context
                    .gl
                    .get_parameter_i32(gl::UNIFORM_BUFFER_OFFSET_ALIGNMENT)
            });
            assert!(!draws(&mut context, draw()), "no buffer");
            // GL has the binding that the thread knows. Mesa takes every range that WebGL allows,
            // so this cannot show a driver that refuses one beyond the buffer (desktop GL before
            // 4.2); it fails where a driver does.
            let same = |context: &SoftwareContext, index| {
                let known = context.state.draws.uniform_binding(index);
                let known = known.map_or([0; 3], |(buffer, offset, size)| {
                    // GL says 0 for the size of a whole buffer.
                    let size = if size == u64::MAX { 0 } else { size };
                    [u64::from(buffer.0.get()), offset, size]
                });
                let in_gl = [
                    gl::UNIFORM_BUFFER_BINDING,
                    gl::UNIFORM_BUFFER_START,
                    gl::UNIFORM_BUFFER_SIZE,
                ]
                .map(|name| unsafe { context.gl.get_parameter_indexed_i32(name, index) as u64 });
                assert_eq!(in_gl, known, "binding {index}");
            };

            // Both blocks read binding 0.
            let first = create_buffer(&mut context);
            let base = |index, id| WebGLCommand::BindBufferBase(gl::UNIFORM_BUFFER, index, id);
            context.apply(base(0, Some(first)));
            same(&context, 0);
            assert!(!draws(&mut context, draw()), "a buffer without data");
            buffer_data(&mut context, gl::UNIFORM_BUFFER, &[0; 15]);
            assert!(!draws(&mut context, draw()), "a byte too short");
            buffer_data(&mut context, gl::UNIFORM_BUFFER, &[0; 16]);
            context.clear();
            assert!(draws(&mut context, draw()));
            assert!(context.drawn(), "the control draws");

            // Block 1 reads binding 2 from now on, which has none.
            context.apply(WebGLCommand::UniformBlockBinding(program, 1, 2));
            assert!(!draws(&mut context, draw()));
            context.apply(base(2, Some(first)));
            assert!(draws(&mut context, draw()));

            // The range that is bound counts, and what of it is still in the buffer.
            let len = usize::try_from(block).expect("small") + 16;
            buffer_data(&mut context, gl::UNIFORM_BUFFER, &vec![0; len]);
            let range = |offset, size| {
                WebGLCommand::BindBufferRange(gl::UNIFORM_BUFFER, 2, Some(first), offset, size)
            };
            for (offset, size, expected) in [
                (0, 16, true),
                (0, 15, false),
                (block, 16, true),
                (block, 1 << 40, true),
                (block * 2, 16, false),
                (0, (1 << 32) + 15, true),
            ] {
                context.apply(range(offset, size));
                same(&context, 2);
                assert_eq!(
                    draws(&mut context, draw()),
                    expected,
                    "{size} bytes at {offset}"
                );
            }
            // What GL refuses leaves the binding as it was: 16 bytes at 0, then 15.
            for (size, expected) in [(16, true), (15, false)] {
                context.apply(range(0, size));
                for refused in [
                    range(1, 16),
                    range(-block, 16),
                    range(0, 0),
                    range(0, -1),
                    range(1 << 32, 16),
                    base(u32::MAX, Some(first)),
                ] {
                    context.apply(refused);
                    same(&context, 2);
                    let bound = unsafe { context.gl.get_parameter_i32(gl::UNIFORM_BUFFER_BINDING) };
                    assert_ne!(bound, 0, "GL and the thread know the same buffer");
                    assert_eq!(draws(&mut context, draw()), expected);
                }
            }
            context.apply(range(block, 16));
            assert!(draws(&mut context, draw()));
            buffer_data(&mut context, gl::UNIFORM_BUFFER, &vec![0; len - 1]);
            assert!(!draws(&mut context, draw()), "the buffer was made shorter");
            buffer_data(&mut context, gl::UNIFORM_BUFFER, &vec![0; len]);
            assert!(draws(&mut context, draw()));

            context.apply(base(2, None));
            same(&context, 2);
            assert!(!draws(&mut context, draw()), "nothing is bound");

            // A buffer that GL does not take, because it was deleted behind the thread's back.
            let other = create_buffer(&mut context);
            context.apply(base(2, Some(other)));
            buffer_data(&mut context, gl::UNIFORM_BUFFER, &[0; 16]);
            assert!(draws(&mut context, draw()));
            let (native, ..) = context.state.draws.uniform_binding(2).expect("a binding");
            unsafe { context.gl.delete_buffer(native) };
            context.apply(base(2, Some(other)));
            same(&context, 2);
            assert!(!draws(&mut context, draw()), "GL refused the binding");

            context.apply(base(2, Some(first)));
            same(&context, 2);
            assert!(draws(&mut context, draw()));
            context.apply(WebGLCommand::DeleteBuffer(first));
            create_buffer(&mut context);
            assert!(!draws(&mut context, draw()), "the buffer is gone");
        }

        /// The rules are those of the program that GL draws with.
        #[test]
        fn check_34_a_draw_is_held_to_the_program_in_use() {
            let (mut context, with_blocks) = with_two_uniform_blocks();
            let draw = || WebGLCommand::DrawArrays {
                mode: gl::TRIANGLES,
                first: 0,
                count: 3,
            };
            assert!(!draws(&mut context, draw()));
            let without = context.program(
                "#version 150\nin vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }",
                "#version 150\nout vec4 c; void main() { c = vec4(1.0); }",
                &["p"],
            );
            assert!(!draws(&mut context, draw()), "it is not in use yet");
            context.apply(WebGLCommand::UseProgram(Some(without)));
            assert!(draws(&mut context, draw()));

            // GL refuses a program that was never linked, and keeps the one in use.
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::CreateProgram(sender));
            let unlinked = receiver.recv().expect("an answer").expect("a program");
            context.apply(WebGLCommand::UseProgram(Some(unlinked)));
            assert!(draws(&mut context, draw()));

            context.apply(WebGLCommand::UseProgram(None));
            assert!(!draws(&mut context, draw()));

            // Linked again with a shader that was never compiled, it draws no more. GL alone would
            // go on with what was linked before.
            context.apply(WebGLCommand::UseProgram(Some(without)));
            assert!(context.link(without));
            assert!(draws(&mut context, draw()));
            unsafe {
                let empty = context.gl.create_shader(gl::FRAGMENT_SHADER);
                context
                    .gl
                    .attach_shader(without.glow(), empty.expect("a shader"));
            }
            assert!(!context.link(without));
            assert!(!draws(&mut context, draw()));
            context.apply(WebGLCommand::UseProgram(Some(with_blocks)));
            assert!(!draws(&mut context, draw()));
        }

        // -----------------------------------------------------------------------------------
        // Check 34 (#910): what a command needs before GL sees it. Mesa refuses much of this
        // itself, so these look at what the command did or at the rule, and not at the error.

        /// Every byte of the buffer that is bound to `target`.
        fn contents(context: &mut SoftwareContext, target: u32, len: usize) -> Vec<u8> {
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::GetBufferSubData(target, 0, len, sender));
            receiver.recv().expect("the contents").to_vec()
        }

        /// A new texture, bound to `target`.
        fn texture(context: &mut SoftwareContext, target: u32) {
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::CreateTexture(sender));
            let texture = receiver.recv().expect("an answer").expect("a texture");
            context.apply(WebGLCommand::BindTexture(target, Some(texture)));
        }

        /// Level 0 of the texture that is bound to `target`, which has `texels` texels.
        fn texels(context: &SoftwareContext, target: u32, texels: usize) -> Vec<u8> {
            let mut bytes = vec![0; texels * 4];
            unsafe {
                context.gl.pixel_store_i32(gl::PACK_ALIGNMENT, 1);
                context.gl.get_tex_image(
                    target,
                    0,
                    gl::RGBA,
                    gl::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(&mut bytes)),
                );
            }
            bytes
        }

        fn fill_red(context: &SoftwareContext) {
            unsafe {
                context.gl.clear_color(1., 0., 0., 1.);
                context.gl.clear(gl::COLOR_BUFFER_BIT);
            }
        }

        fn read_into_buffer(offset: usize) -> WebGLCommand {
            WebGLCommand::ReadPixelsPP(
                euclid::default::Rect::new(
                    euclid::default::Point2D::new(0, 0),
                    Size2D::new(64, 64),
                ),
                gl::RGBA,
                gl::UNSIGNED_BYTE,
                offset,
            )
        }

        /// Pixels are read into the buffer that is bound, and only inside of it. With none bound,
        /// GL would write them to the address that the offset names.
        #[test]
        fn check_34_pixels_are_read_into_a_bound_buffer_only() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            fill_red(&context);
            context.apply(read_into_buffer(0));
            context.apply(read_into_buffer(0x10));
            assert_eq!(context.read_pixels(), 16_384, "the thread is there");

            context.buffer(gl::PIXEL_PACK_BUFFER, &[7; 16_384]);
            context.apply(read_into_buffer(4));
            assert!(
                contents(&mut context, gl::PIXEL_PACK_BUFFER, 16_384) == [7; 16_384],
                "four bytes too many"
            );
            context.apply(read_into_buffer(0));
            assert!(
                contents(&mut context, gl::PIXEL_PACK_BUFFER, 16_384)
                    .chunks(4)
                    .all(|pixel| pixel == [255, 0, 0, 255]),
                "the control: the pixels are in the buffer"
            );

            // The rule itself: Mesa refuses a read past the end of the buffer as well, and another
            // driver may not.
            let offset = |context: &SoftwareContext, width, height, offset| {
                WebGLImpl::offset_for_read_pixels(
                    &context.gl,
                    Size2D::new(width, height),
                    gl::RGBA,
                    gl::UNSIGNED_BYTE,
                    offset,
                )
            };
            assert_eq!(offset(&context, 64, 64, 0), Some(0));
            assert_eq!(offset(&context, 64, 63, 256), Some(256));
            assert_eq!(offset(&context, 0, 0, 16_384), Some(16_384));
            for (width, height, start) in [
                (64, 64, 1),
                (64, 65, 0),
                (64, 63, 257),
                (0, 0, 16_385),
                (-1, 1, 0),
                (1, -1, 0),
                (i32::MAX, i32::MAX, 0),
                (1, 1, usize::MAX),
            ] {
                assert_eq!(
                    offset(&context, width, height, start),
                    None,
                    "{width} by {height} at {start}"
                );
            }
            // Cut down to 32 bits, this one would be 0.
            if let Ok(start) = usize::try_from(1u64 << 32) {
                assert_eq!(offset(&context, 1, 1, start), None);
            }
            assert_eq!(
                WebGLImpl::offset_for_read_pixels(
                    &context.gl,
                    Size2D::new(1, 1),
                    gl::RGBA,
                    0x1234,
                    0
                ),
                None,
                "a type that is none"
            );
            // The pack state is the page's to set, and moves the end of the read.
            for (name, value) in [
                (gl::PACK_ROW_LENGTH, 65),
                (gl::PACK_SKIP_ROWS, 1),
                (gl::PACK_SKIP_PIXELS, 1),
            ] {
                context.apply(WebGLCommand::PixelStorei(name, value));
                assert_eq!(offset(&context, 64, 64, 0), None, "pack state {name:#x}");
                context.apply(WebGLCommand::PixelStorei(name, 0));
                assert_eq!(offset(&context, 64, 64, 0), Some(0));
            }
            context.apply(WebGLCommand::BindBuffer(gl::PIXEL_PACK_BUFFER, None));
            assert_eq!(offset(&context, 1, 1, 0), None, "no buffer is bound");
        }

        /// The same for a texture that is made from the buffer that is bound: with none bound, GL
        /// would read the texels from the address that the offset names.
        #[test]
        fn check_34_a_texture_is_made_from_a_bound_buffer_only() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            let upload = |offset| WebGLCommand::TexImage2DPBO {
                target: gl::TEXTURE_2D,
                level: 0,
                internal_format: TexFormat::RGBA8,
                size: Size2D::new(64, 64),
                format: TexFormat::RGBA,
                effective_data_type: gl::UNSIGNED_BYTE,
                unpacking_alignment: 4,
                offset,
            };
            texture(&mut context, gl::TEXTURE_2D);
            context.apply(upload(0x10));
            assert_eq!(context.read_pixels(), 16_384, "the thread is there");
            context.buffer(gl::PIXEL_UNPACK_BUFFER, &[7; 16_384]);
            context.apply(upload(0));
            assert!(
                texels(&context, gl::TEXTURE_2D, 64 * 64) == [7; 16_384],
                "the control: the texture is made"
            );

            let offset = |context: &SoftwareContext, width, height, alignment, offset| {
                WebGLImpl::offset_for_tex_image(
                    &context.gl,
                    TexFormat::RGBA,
                    gl::UNSIGNED_BYTE,
                    Size2D::new(width, height),
                    alignment,
                    offset,
                )
            };
            assert_eq!(offset(&context, 64, 64, 4, 0), Some(0));
            assert_eq!(offset(&context, 64, 63, 4, 256), Some(256));
            for (width, height, alignment, start) in [
                (64, 64, 4, 1),
                (64, 65, 4, 0),
                (u32::MAX, u32::MAX, 4, 0),
                (64, 64, 3, 0),
                (1, 1, 4, -1),
                (1, 1, 4, i64::MIN),
                (1, 1, 4, i64::MAX),
                (1, 1, 4, 1 << 32),
            ] {
                assert_eq!(
                    offset(&context, width, height, alignment, start),
                    None,
                    "{width} by {height} at {start}, alignment {alignment}"
                );
            }
            context.apply(WebGLCommand::BindBuffer(gl::PIXEL_UNPACK_BUFFER, None));
            assert_eq!(offset(&context, 1, 1, 4, 0), None, "no buffer is bound");
        }

        /// While a buffer is bound, GL takes the address of this process's memory for an offset in
        /// it. So none is bound while GL reads or writes that memory, and it is bound again after.
        #[test]
        fn check_34_no_buffer_is_bound_while_gl_is_given_an_address() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            let bound = |context: &SoftwareContext, name| {
                let id = unsafe { context.gl.get_parameter_i32(name) };
                id != 0
            };
            fill_red(&context);
            context.buffer(gl::PIXEL_PACK_BUFFER, &[0; 16]);
            assert!(context.drawn(), "the pixels are in the memory");
            assert!(bound(&context, gl::PIXEL_PACK_BUFFER_BINDING));
            context.apply(WebGLCommand::BindBuffer(gl::PIXEL_PACK_BUFFER, None));

            let data = |byte, len| GenericSharedMemory::from_vec(vec![byte; len]).into();
            let size = Size2D::new(4, 4);
            texture(&mut context, gl::TEXTURE_2D);
            texture(&mut context, gl::TEXTURE_3D);
            context.buffer(gl::PIXEL_UNPACK_BUFFER, &[0; 16]);
            context.apply(WebGLCommand::TexImage2D {
                target: gl::TEXTURE_2D,
                level: 0,
                internal_format: TexFormat::RGBA8,
                size,
                format: TexFormat::RGBA,
                data_type: TexDataType::UnsignedByte,
                effective_data_type: gl::UNSIGNED_BYTE,
                unpacking_alignment: 4,
                alpha_treatment: None,
                y_axis_treatment: YAxisTreatment::AsIs,
                pixel_format: None,
                data: data(7, 64),
            });
            assert_eq!(texels(&context, gl::TEXTURE_2D, 16), [7; 64], "TexImage2D");
            assert!(bound(&context, gl::PIXEL_UNPACK_BUFFER_BINDING));
            context.apply(WebGLCommand::TexSubImage2D {
                target: gl::TEXTURE_2D,
                level: 0,
                xoffset: 0,
                yoffset: 0,
                size,
                format: TexFormat::RGBA,
                data_type: TexDataType::UnsignedByte,
                effective_data_type: gl::UNSIGNED_BYTE,
                unpacking_alignment: 4,
                alpha_treatment: None,
                y_axis_treatment: YAxisTreatment::AsIs,
                pixel_format: None,
                data: data(8, 64),
            });
            assert_eq!(
                texels(&context, gl::TEXTURE_2D, 16),
                [8; 64],
                "TexSubImage2D"
            );
            assert!(bound(&context, gl::PIXEL_UNPACK_BUFFER_BINDING));
            context.apply(WebGLCommand::TexImage3D {
                target: gl::TEXTURE_3D,
                level: 0,
                internal_format: TexFormat::RGBA8,
                size,
                depth: 2,
                format: TexFormat::RGBA,
                data_type: TexDataType::UnsignedByte,
                effective_data_type: gl::UNSIGNED_BYTE,
                unpacking_alignment: 4,
                alpha_treatment: None,
                y_axis_treatment: YAxisTreatment::AsIs,
                pixel_format: None,
                data: data(9, 128),
            });
            assert_eq!(texels(&context, gl::TEXTURE_3D, 32), [9; 128], "TexImage3D");
            assert!(bound(&context, gl::PIXEL_UNPACK_BUFFER_BINDING));

            // One block of DXT1 with both colors the same: all of its 16 texels have it.
            let block = |low, high| {
                GenericSharedMemory::from_vec(vec![low, high, low, high, 0, 0, 0, 0]).into()
            };
            texture(&mut context, gl::TEXTURE_2D);
            context.apply(WebGLCommand::CompressedTexImage2D {
                target: gl::TEXTURE_2D,
                level: 0,
                internal_format: gl::COMPRESSED_RGB_S3TC_DXT1_EXT,
                size,
                data: block(0x00, 0xF8),
            });
            assert_eq!(
                texels(&context, gl::TEXTURE_2D, 16)[..4],
                [255, 0, 0, 255],
                "CompressedTexImage2D"
            );
            assert!(bound(&context, gl::PIXEL_UNPACK_BUFFER_BINDING));
            context.apply(WebGLCommand::CompressedTexSubImage2D {
                target: gl::TEXTURE_2D,
                level: 0,
                xoffset: 0,
                yoffset: 0,
                size,
                format: gl::COMPRESSED_RGB_S3TC_DXT1_EXT,
                data: block(0x1F, 0x00),
            });
            assert_eq!(
                texels(&context, gl::TEXTURE_2D, 16)[..4],
                [0, 0, 255, 255],
                "CompressedTexSubImage2D"
            );
            assert!(bound(&context, gl::PIXEL_UNPACK_BUFFER_BINDING));
        }

        /// A buffer is bound only to a target that WebGL has.
        #[test]
        fn check_34_a_buffer_is_bound_to_a_target_of_webgl_only() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            let bound = |context: &SoftwareContext, name| {
                let id = unsafe { context.gl.get_parameter_i32(name) };
                id != 0
            };
            context.buffer(gl::COPY_READ_BUFFER, &[0; 16]);
            assert!(bound(&context, gl::COPY_READ_BUFFER_BINDING), "the control");
            context.buffer(gl::TEXTURE_BUFFER, &[0; 16]);
            assert!(!bound(&context, gl::TEXTURE_BUFFER_BINDING));
        }

        /// The indices of a draw lie in the buffer that is bound. (What a draw without a buffer
        /// does is in `check_34_a_draw_or_a_pointer_without_a_buffer_does_not_reach_gl`.)
        #[test]
        fn check_34_the_indices_of_a_draw_lie_in_the_buffer() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            // No attribute is enabled, so only the place of the indices counts.
            context.use_a_program();
            let inside = |context: &mut SoftwareContext, count, type_, offset| {
                let vertices = Vertices::Indexed {
                    count,
                    type_,
                    offset,
                };
                context.state.draws.allows(&context.gl, vertices, 1)
            };
            assert!(!inside(&mut context, 0, gl::UNSIGNED_SHORT, 0));
            context.buffer(gl::ELEMENT_ARRAY_BUFFER, &[0; 12]);
            for (count, type_, offset, expected) in [
                (12, gl::UNSIGNED_BYTE, 0, true),
                (13, gl::UNSIGNED_BYTE, 0, false),
                (6, gl::UNSIGNED_SHORT, 0, true),
                (7, gl::UNSIGNED_SHORT, 0, false),
                (5, gl::UNSIGNED_SHORT, 2, true),
                (6, gl::UNSIGNED_SHORT, 2, false),
                (3, gl::UNSIGNED_INT, 0, true),
                (4, gl::UNSIGNED_INT, 0, false),
                (0, gl::UNSIGNED_INT, 12, true),
                (1, gl::UNSIGNED_BYTE, u32::MAX, false),
                (i32::MAX, gl::UNSIGNED_INT, 0, false),
                (-1, gl::UNSIGNED_BYTE, 0, false),
                (1, gl::FLOAT, 0, false),
            ] {
                assert_eq!(
                    inside(&mut context, count, type_, offset),
                    expected,
                    "{count} of {type_:#x} at {offset}"
                );
            }
        }

        /// The process names the location of a uniform and the command that reads it, and GL
        /// writes as many values as the uniform has. Every command is asked of a uniform with one
        /// value and of the largest one; the answer is the first of its values.
        #[test]
        fn check_34_a_uniform_is_read_with_room_for_all_of_its_values() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            let program = unsafe {
                let gl = &context.gl;
                let program = gl.create_program().expect("a program");
                for (kind, source) in [
                    (
                        gl::VERTEX_SHADER,
                        "#version 150\nuniform mat4 m; uniform float f;\n\
                         void main() { gl_Position = m * vec4(f); }",
                    ),
                    (
                        gl::FRAGMENT_SHADER,
                        "#version 150\nout vec4 color; void main() { color = vec4(1.0); }",
                    ),
                ] {
                    let shader = gl.create_shader(kind).expect("a shader");
                    gl.shader_source(shader, source);
                    gl.compile_shader(shader);
                    assert!(gl.get_shader_compile_status(shader), "{source}");
                    gl.attach_shader(program, shader);
                }
                gl.link_program(program);
                assert!(gl.get_program_link_status(program));
                gl.use_program(Some(program));
                program
            };
            let matrix: [f32; 16] = std::array::from_fn(|index| index as f32 + 1.);
            let (matrix_at, one_at) = unsafe {
                let gl = &context.gl;
                let matrix_at = gl.get_uniform_location(program, "m").expect("m");
                let one_at = gl.get_uniform_location(program, "f").expect("f");
                gl.uniform_matrix_4_f32_slice(Some(&matrix_at), false, &matrix);
                gl.uniform_1_f32(Some(&one_at), 5.);
                (matrix_at.0 as i32, one_at.0 as i32)
            };
            let program = WebGLProgramId::from_glow(program);
            macro_rules! first_values {
                ($($command:ident: $value:ty, $count:literal;)+) => { $(
                    for (location, first) in [(matrix_at, matrix[0]), (one_at, 5.)] {
                        let (sender, receiver) = channel().expect("a channel");
                        context.apply(WebGLCommand::$command(program, location, sender));
                        let values: [$value; $count] = receiver.recv().expect("an answer");
                        assert_eq!(values[0], first as $value, stringify!($command));
                        if location == matrix_at {
                            for (value, wanted) in values.iter().zip(matrix) {
                                assert_eq!(*value, wanted as $value, stringify!($command));
                            }
                        }
                    }
                )+ };
            }
            first_values! {
                GetUniformInt2: i32, 2;
                GetUniformInt3: i32, 3;
                GetUniformInt4: i32, 4;
                GetUniformUint2: u32, 2;
                GetUniformUint3: u32, 3;
                GetUniformUint4: u32, 4;
                GetUniformFloat2: f32, 2;
                GetUniformFloat3: f32, 3;
                GetUniformFloat4: f32, 4;
                GetUniformFloat9: f32, 9;
                GetUniformFloat16: f32, 16;
                GetUniformFloat2x3: f32, 6;
                GetUniformFloat2x4: f32, 8;
                GetUniformFloat3x2: f32, 6;
                GetUniformFloat3x4: f32, 12;
                GetUniformFloat4x2: f32, 8;
                GetUniformFloat4x3: f32, 12;
            }
            for location in [matrix_at, one_at] {
                let first = if location == matrix_at { 1. } else { 5. };
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::GetUniformFloat(program, location, sender));
                assert_eq!(receiver.recv().expect("an answer"), first);
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::GetUniformInt(program, location, sender));
                assert_eq!(receiver.recv().expect("an answer"), first as i32);
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::GetUniformUint(program, location, sender));
                assert_eq!(receiver.recv().expect("an answer"), first as u32);
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::GetUniformBool(program, location, sender));
                assert!(receiver.recv().expect("an answer"));
            }
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::GetUniformBool2(program, matrix_at, sender));
            assert_eq!(receiver.recv().expect("an answer"), [true; 2]);
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::GetUniformBool3(program, matrix_at, sender));
            assert_eq!(receiver.recv().expect("an answer"), [true; 3]);
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::GetUniformBool4(program, matrix_at, sender));
            assert_eq!(receiver.recv().expect("an answer"), [true; 4]);
        }

        /// GL reads four values for a color and one for the depth or the stencil, however many
        /// the process sent. A shorter list does not reach it.
        #[test]
        fn check_34_a_buffer_is_cleared_with_as_many_values_as_gl_reads() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            context.clear();
            // An empty list has no memory behind it: GL would read at an address next to 0.
            for len in 0..4 {
                context.apply(WebGLCommand::ClearBufferfv(gl::COLOR, 0, vec![1.; len]));
                context.apply(WebGLCommand::ClearBufferiv(gl::COLOR, 0, vec![1; len]));
                context.apply(WebGLCommand::ClearBufferuiv(gl::COLOR, 0, vec![1; len]));
                assert!(!context.drawn(), "{len} values");
            }
            context.apply(WebGLCommand::ClearBufferfv(gl::DEPTH, 0, Vec::new()));
            context.apply(WebGLCommand::ClearBufferiv(gl::STENCIL, 0, Vec::new()));
            assert!(!context.drawn(), "the thread is there");
            context.apply(WebGLCommand::ClearBufferfv(gl::COLOR, 0, vec![1.; 4]));
            assert!(context.drawn(), "the control: four values clear the color");
        }

        /// The color of a sampler's border is four values, and there is room for one. WebGL does
        /// not have it.
        #[test]
        fn check_34_a_parameter_of_a_sampler_is_one_value() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::GenerateSampler(sender));
            let sampler = receiver.recv().expect("a sampler");
            unsafe {
                context.gl.sampler_parameter_f32_slice(
                    sampler.glow(),
                    gl::TEXTURE_BORDER_COLOR,
                    &[1.; 4],
                );
            }
            let mut int = |name| {
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::GetSamplerParameterInt(sampler, name, sender));
                receiver.recv().expect("an answer")
            };
            assert_eq!(int(gl::TEXTURE_BORDER_COLOR), 0);
            assert_eq!(
                int(gl::TEXTURE_MAG_FILTER),
                gl::LINEAR as i32,
                "the control"
            );
            let mut float = |name| {
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::GetSamplerParameterFloat(
                    sampler, name, sender,
                ));
                receiver.recv().expect("an answer")
            };
            assert_eq!(float(gl::TEXTURE_BORDER_COLOR), 0.);
            assert_eq!(float(gl::TEXTURE_MAX_LOD), 1000., "the control");
        }

        /// The zeros of a new texture are uploaded for as many levels, images and rows as the
        /// command names. A texture that cannot be is not made, and none is filled that GL did not
        /// make. The commands run in a thread of their own, so that a loop of billions of rounds
        /// is a failure and not a hang.
        #[test]
        fn check_34_the_zeros_of_a_texture_are_bounded() {
            let (done, answered) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
                texture(&mut context, gl::TEXTURE_2D);
                texture(&mut context, gl::TEXTURE_3D);
                texture(&mut context, gl::TEXTURE_2D_ARRAY);
                texture(&mut context, gl::TEXTURE_CUBE_MAP);
                let format = TexFormat::RGBA8;
                for (levels, width, height) in [
                    (u32::MAX, 1, 1),
                    (4, 4, 4),
                    (1, u32::MAX, u32::MAX),
                    (1, 1, u32::MAX),
                    (0, 4, 4),
                    (1, 0, 4),
                ] {
                    context.apply(WebGLCommand::TexStorage2D(
                        gl::TEXTURE_2D,
                        levels,
                        format,
                        width,
                        height,
                    ));
                }
                for target in [gl::TEXTURE_3D, gl::TEXTURE_2D_ARRAY] {
                    context.apply(WebGLCommand::TexStorage3D(
                        target,
                        1,
                        format,
                        1,
                        1,
                        u32::MAX,
                    ));
                }

                // GL's own limits: they are asked, and one more is too large.
                let limit = |name| unsafe { context.gl.get_parameter_i32(name) } as u32;
                let fits = |target, width, height, depth| {
                    WebGLImpl::a_texture_may_be_as_large(&context.gl, target, width, height, depth)
                };
                let flat = limit(gl::MAX_TEXTURE_SIZE);
                assert!(fits(gl::TEXTURE_2D, flat, flat, 1));
                assert!(!fits(gl::TEXTURE_2D, flat + 1, 1, 1));
                assert!(!fits(gl::TEXTURE_2D, 1, flat + 1, 1));
                let cube = limit(gl::MAX_CUBE_MAP_TEXTURE_SIZE);
                assert!(fits(gl::TEXTURE_CUBE_MAP, cube, cube, 1));
                assert!(!fits(gl::TEXTURE_CUBE_MAP, cube + 1, cube + 1, 1));
                let deep = limit(gl::MAX_3D_TEXTURE_SIZE);
                assert!(fits(gl::TEXTURE_3D, deep, deep, deep));
                assert!(!fits(gl::TEXTURE_3D, deep + 1, 1, 1));
                assert!(!fits(gl::TEXTURE_3D, 1, 1, deep + 1));
                let layers = limit(gl::MAX_ARRAY_TEXTURE_LAYERS);
                assert!(fits(gl::TEXTURE_2D_ARRAY, flat, flat, layers));
                assert!(!fits(gl::TEXTURE_2D_ARRAY, 1, 1, layers + 1));

                // The control: a texture is made, and filled. A second time GL refuses it, because
                // it has its storage already, and what it holds stays.
                let storage = || WebGLCommand::TexStorage2D(gl::TEXTURE_2D, 3, format, 4, 4);
                context.apply(storage());
                assert_eq!(texels(&context, gl::TEXTURE_2D, 16), [0; 64]);
                context.apply(WebGLCommand::TexSubImage2D {
                    target: gl::TEXTURE_2D,
                    level: 0,
                    xoffset: 0,
                    yoffset: 0,
                    size: Size2D::new(4, 4),
                    format: TexFormat::RGBA,
                    data_type: TexDataType::UnsignedByte,
                    effective_data_type: gl::UNSIGNED_BYTE,
                    unpacking_alignment: 4,
                    alpha_treatment: None,
                    y_axis_treatment: YAxisTreatment::AsIs,
                    pixel_format: None,
                    data: GenericSharedMemory::from_vec(vec![7; 64]).into(),
                });
                assert_eq!(texels(&context, gl::TEXTURE_2D, 16), [7; 64]);
                context.apply(storage());
                assert_eq!(texels(&context, gl::TEXTURE_2D, 16), [7; 64]);
                let _ = done.send(());
            });
            answered
                .recv_timeout(std::time::Duration::from_secs(20))
                .expect("a texture that cannot be was filled, or an assertion above failed");
        }

        /// GL refuses a size or a level that cannot be by itself, but it has targets that WebGL
        /// does not have. No texture is made for one of those, and the control shows that GL
        /// would have made it.
        #[test]
        fn check_34_a_texture_is_made_for_a_target_of_webgl_only() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            let is_made = |context: &SoftwareContext, target| {
                let made = gl::TEXTURE_IMMUTABLE_FORMAT;
                unsafe { context.gl.get_tex_parameter_i32(target, made) != 0 }
            };
            for target in [gl::TEXTURE_RECTANGLE, gl::TEXTURE_1D_ARRAY] {
                texture(&mut context, target);
                let storage = WebGLCommand::TexStorage2D(target, 1, TexFormat::RGBA8, 4, 4);
                context.apply(storage);
                assert!(!is_made(&context, target), "target {target:#x}");
                unsafe { context.gl.tex_storage_2d(target, 1, gl::RGBA8, 4, 4) };
                assert!(is_made(&context, target), "the control: {target:#x}");
            }
            texture(&mut context, gl::TEXTURE_2D);
            let storage = WebGLCommand::TexStorage2D(gl::TEXTURE_2D, 1, TexFormat::RGBA8, 4, 4);
            context.apply(storage);
            assert!(is_made(&context, gl::TEXTURE_2D), "a target of WebGL");
        }

        // -----------------------------------------------------------------------------------
        // A texture that is made without data (#1142).

        /// Every format that `texStorage2D` and `texStorage3D` can be asked for by a page.
        const STORAGE_FORMATS: &[TexFormat] = &[
            TexFormat::Alpha32f,
            TexFormat::Alpha16f,
            TexFormat::Luminance32f,
            TexFormat::Luminance16f,
            TexFormat::LuminanceAlpha32f,
            TexFormat::LuminanceAlpha16f,
            TexFormat::CompressedRgbS3tcDxt1,
            TexFormat::CompressedRgbaS3tcDxt1,
            TexFormat::CompressedRgbaS3tcDxt3,
            TexFormat::CompressedRgbaS3tcDxt5,
            TexFormat::R8,
            TexFormat::R8SNorm,
            TexFormat::R16f,
            TexFormat::R32f,
            TexFormat::R8ui,
            TexFormat::R8i,
            TexFormat::R16ui,
            TexFormat::R16i,
            TexFormat::R32ui,
            TexFormat::R32i,
            TexFormat::RG8,
            TexFormat::RG8SNorm,
            TexFormat::RG16f,
            TexFormat::RG32f,
            TexFormat::RG8ui,
            TexFormat::RG8i,
            TexFormat::RG16ui,
            TexFormat::RG16i,
            TexFormat::RG32ui,
            TexFormat::RG32i,
            TexFormat::RGB8,
            TexFormat::SRGB8,
            TexFormat::RGB565,
            TexFormat::RGB8SNorm,
            TexFormat::R11fG11fB10f,
            TexFormat::RGB9E5,
            TexFormat::RGB16f,
            TexFormat::RGB32f,
            TexFormat::RGB8ui,
            TexFormat::RGB8i,
            TexFormat::RGB16ui,
            TexFormat::RGB16i,
            TexFormat::RGB32ui,
            TexFormat::RGB32i,
            TexFormat::RGBA8,
            TexFormat::SRGB8Alpha8,
            TexFormat::RGBA8SNorm,
            TexFormat::RGB5A1,
            TexFormat::RGBA4,
            TexFormat::RGB10A2,
            TexFormat::RGBA16f,
            TexFormat::RGBA32f,
            TexFormat::RGBA8ui,
            TexFormat::RGBA8i,
            TexFormat::RGB10A2ui,
            TexFormat::RGBA16ui,
            TexFormat::RGBA16i,
            TexFormat::RGBA32i,
            TexFormat::RGBA32ui,
            TexFormat::DepthComponent16,
            TexFormat::DepthComponent24,
            TexFormat::DepthComponent32f,
            TexFormat::Depth24Stencil8,
            TexFormat::Depth32fStencil8,
        ];

        /// How many bytes of `level` of the bound texture are not 0, for each of its images: the
        /// sides of a cube map, the layers of an array, the slices of a 3D texture. For a
        /// compressed format these are the colors of the texels, as GL unpacks them: the alpha of
        /// a block of zeros can be 1.
        fn bytes_that_are_not_zero(
            context: &SoftwareContext,
            target: u32,
            layout: TexelLayout,
            level: i32,
        ) -> Vec<usize> {
            let (format, data_type, texel_bytes) = match layout.data_type {
                Some(data_type) => (layout.format, data_type, layout.bytes),
                None => (gl::RGBA, gl::UNSIGNED_BYTE, 4),
            };
            let images = if target == gl::TEXTURE_CUBE_MAP {
                gl::TEXTURE_CUBE_MAP_POSITIVE_X..gl::TEXTURE_CUBE_MAP_POSITIVE_X + 6
            } else {
                target..target + 1
            };
            // The largest level is 12 by 12, with 4 layers or slices.
            let side = (12_usize >> level).max(1);
            let slices = match target {
                gl::TEXTURE_2D_ARRAY => 4,
                gl::TEXTURE_3D => (4_usize >> level).max(1),
                _ => 1,
            };
            let slice_bytes = side * side * texel_bytes;
            let mut found = Vec::new();
            for image in images {
                let mut bytes = vec![0u8; slices * slice_bytes];
                unsafe {
                    context.gl.pixel_store_i32(gl::PACK_ALIGNMENT, 1);
                    context.gl.get_tex_image(
                        image,
                        level,
                        format,
                        data_type,
                        glow::PixelPackData::Slice(Some(&mut bytes)),
                    );
                }
                found.extend(bytes.chunks_exact(slice_bytes).map(|slice| {
                    slice
                        .iter()
                        .enumerate()
                        .filter(|(index, byte)| {
                            **byte != 0 && (layout.data_type.is_some() || index % 4 != 3)
                        })
                        .count()
                }));
            }
            found
        }

        /// A software renderer clears the memory of a new texture itself, so this does not look at
        /// a new one: the texture is filled with something else first, by the same function, and
        /// that is seen in every level and image. Then it is filled with zeros.
        #[test]
        fn a_texture_is_filled_with_zeros_in_every_format() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            let long = Duration::from_secs(20);
            for &format in STORAGE_FORMATS {
                let layout = TexelLayout::of(format).expect("a layout");
                let id = format.as_gl_constant();
                let mut made = 0;
                for target in [
                    gl::TEXTURE_2D,
                    gl::TEXTURE_CUBE_MAP,
                    gl::TEXTURE_2D_ARRAY,
                    gl::TEXTURE_3D,
                ] {
                    texture(&mut context, target);
                    let is_deep = matches!(target, gl::TEXTURE_2D_ARRAY | gl::TEXTURE_3D);
                    let size = (12, 12, if is_deep { 4 } else { 1 });
                    unsafe {
                        if is_deep {
                            context.gl.tex_storage_3d(target, 4, id, 12, 12, 4);
                        } else {
                            context.gl.tex_storage_2d(target, 4, id, 12, 12);
                        }
                    }
                    if context.error() != gl::NO_ERROR {
                        continue;
                    }
                    made += 1;
                    for (byte, is_zero) in [(0x55, false), (0, true)] {
                        let filled = WebGLImpl::fill_texture(
                            &context.gl,
                            target,
                            layout,
                            size,
                            4,
                            byte,
                            long,
                        );
                        assert_eq!(filled, Ok(()), "{format:?}, target {target:#x}");
                        for level in 0..4 {
                            let found = bytes_that_are_not_zero(&context, target, layout, level);
                            assert!(
                                found.iter().all(|found| (*found == 0) == is_zero),
                                "{format:?}, target {target:#x}, level {level}, filled with \
                                 {byte}: in each image {found:?} bytes are not 0"
                            );
                        }
                        assert_eq!(context.error(), gl::NO_ERROR, "{format:?}, {target:#x}");
                    }
                }
                // GL has these only in a compatibility context, and refuses them in others.
                let is_old = matches!(
                    format.to_unsized(),
                    TexFormat::Alpha | TexFormat::Luminance | TexFormat::LuminanceAlpha
                );
                assert!(is_old || made >= 3, "{format:?}: GL made {made} textures");
            }
        }

        /// No row and no image is left out of a texture that needs more than one band.
        #[test]
        fn a_texture_of_many_bands_is_filled_to_its_end() {
            let context = SoftwareContext::new(WebGLVersion::WebGL2);
            let (width, height) = (1022, 1030);
            for format in [TexFormat::RGBA8, TexFormat::CompressedRgbaS3tcDxt5] {
                let layout = TexelLayout::of(format).expect("a layout");
                let mut bytes = vec![0u8; width * height * 4];
                unsafe {
                    let gl = &context.gl;
                    let made = gl.create_texture().expect("a texture");
                    gl.bind_texture(gl::TEXTURE_2D, Some(made));
                    let (gl_width, gl_height) = (width as i32, height as i32);
                    let id = format.as_gl_constant();
                    gl.tex_storage_2d(gl::TEXTURE_2D, 1, id, gl_width, gl_height);
                    let size = (width as u32, height as u32, 1);
                    let long = Duration::from_secs(20);
                    let filled =
                        WebGLImpl::fill_texture(gl, gl::TEXTURE_2D, layout, size, 1, 0x55, long);
                    assert_eq!(filled, Ok(()));
                    gl.pixel_store_i32(gl::PACK_ALIGNMENT, 1);
                    gl.get_tex_image(
                        gl::TEXTURE_2D,
                        0,
                        gl::RGBA,
                        gl::UNSIGNED_BYTE,
                        glow::PixelPackData::Slice(Some(&mut bytes)),
                    );
                }
                // The alpha of a block of these bytes is 0 in some texels, and the colors never.
                let is_filled = |texel: &[u8]| texel[..3].iter().all(|byte| *byte != 0);
                assert!(bytes.chunks_exact(4).all(is_filled), "{format:?}");
            }
        }

        /// What the driver says of a filling is not passed over: here a level is filled that the
        /// texture does not have.
        #[test]
        fn a_filling_that_the_driver_refuses_is_noticed() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            texture(&mut context, gl::TEXTURE_2D);
            unsafe {
                context
                    .gl
                    .tex_storage_2d(gl::TEXTURE_2D, 1, gl::RGBA8, 4, 4)
            };
            let layout = TexelLayout::of(TexFormat::RGBA8).expect("a layout");
            let fill = |levels| {
                let long = Duration::from_secs(20);
                let size = (4, 4, 1);
                WebGLImpl::fill_texture(&context.gl, gl::TEXTURE_2D, layout, size, levels, 0, long)
            };
            assert_eq!(fill(1), Ok(()), "the control");
            assert!(matches!(fill(2), Err(FillError::Driver(_))));
            assert_eq!(
                context.error(),
                gl::NO_ERROR,
                "no later command gets the error"
            );
        }

        /// A page cannot use a texture that was not filled: here the time for it is over at once.
        /// The page has the texture on two units and in two framebuffers, one of them not bound.
        #[test]
        fn a_texture_that_was_not_filled_is_not_used() {
            for (most_time, is_used) in [(Duration::ZERO, false), (MOST_FILLING_TIME, true)] {
                let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
                context.state.filling = FillingBudget::fixed(most_time);
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::CreateTexture(sender));
                let id = receiver.recv().expect("an answer").expect("a texture");
                for unit in [gl::TEXTURE3, gl::TEXTURE0] {
                    context.apply(WebGLCommand::ActiveTexture(unit));
                    context.apply(WebGLCommand::BindTexture(gl::TEXTURE_2D, Some(id)));
                }
                let attach = |context: &mut SoftwareContext| {
                    context.apply(WebGLCommand::FramebufferTexture2D(
                        gl::FRAMEBUFFER,
                        gl::COLOR_ATTACHMENT1,
                        gl::TEXTURE_2D,
                        Some(id),
                        0,
                    ));
                };
                let bind = |context: &mut SoftwareContext, framebuffer| {
                    context.apply(WebGLCommand::BindFramebuffer(
                        gl::FRAMEBUFFER,
                        WebGLFramebufferBindingRequest::Explicit(framebuffer),
                    ));
                };
                let framebuffers = [(); 2].map(|_| {
                    let (sender, receiver) = channel().expect("a channel");
                    context.apply(WebGLCommand::CreateFramebuffer(sender));
                    let framebuffer = receiver.recv().expect("an answer").expect("a framebuffer");
                    bind(&mut context, framebuffer);
                    attach(&mut context);
                    framebuffer
                });
                let is_attached = |context: &SoftwareContext| unsafe {
                    context.gl.get_framebuffer_attachment_parameter_i32(
                        gl::FRAMEBUFFER,
                        gl::COLOR_ATTACHMENT1,
                        gl::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE,
                    ) as u32 ==
                        gl::TEXTURE
                };
                let is_bound = |context: &SoftwareContext| unsafe {
                    context
                        .gl
                        .get_parameter_texture(gl::TEXTURE_BINDING_2D)
                        .is_some()
                };
                assert!(is_attached(&context) && is_bound(&context), "the control");

                let storage = WebGLCommand::TexStorage2D(gl::TEXTURE_2D, 1, TexFormat::RGBA8, 4, 4);
                context.apply(storage);
                assert_eq!(is_bound(&context), is_used, "the unit that is active");
                let active = unsafe { context.gl.get_parameter_i32(gl::ACTIVE_TEXTURE) } as u32;
                assert_eq!(active, gl::TEXTURE0);
                context.apply(WebGLCommand::ActiveTexture(gl::TEXTURE3));
                assert_eq!(is_bound(&context), is_used, "another unit");
                let bound = unsafe {
                    context
                        .gl
                        .get_parameter_framebuffer(gl::DRAW_FRAMEBUFFER_BINDING)
                };
                assert_eq!(bound, Some(framebuffers[1].glow()), "it is bound as before");
                for framebuffer in framebuffers {
                    bind(&mut context, framebuffer);
                    assert_eq!(is_attached(&context), is_used, "{framebuffer:?}");
                }

                // Nor by a later command.
                context.apply(WebGLCommand::BindTexture(gl::TEXTURE_2D, Some(id)));
                assert_eq!(is_bound(&context), is_used, "BindTexture");
                attach(&mut context);
                assert_eq!(is_attached(&context), is_used, "FramebufferTexture2D");
                let layer = |id| {
                    let (target, attachment) = (gl::FRAMEBUFFER, gl::COLOR_ATTACHMENT1);
                    WebGLCommand::FramebufferTextureLayer(target, attachment, Some(id), 0, 0)
                };
                assert_eq!(context.error(), gl::NO_ERROR);

                // The same for a texture with layers, which has another command.
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::CreateTexture(sender));
                let deep = receiver.recv().expect("an answer").expect("a texture");
                context.apply(WebGLCommand::BindTexture(gl::TEXTURE_2D_ARRAY, Some(deep)));
                context.apply(WebGLCommand::TexStorage3D(
                    gl::TEXTURE_2D_ARRAY,
                    1,
                    TexFormat::RGBA8,
                    4,
                    4,
                    2,
                ));
                context.apply(layer(deep));
                assert_eq!(is_attached(&context), is_used, "FramebufferTextureLayer");

                // GL may give the name of a deleted texture to the next, which is a new one.
                context.apply(WebGLCommand::DeleteTexture(id));
                context.apply(WebGLCommand::DeleteTexture(deep));
                assert!(context.state.withdrawn_textures.is_empty());
                assert_eq!(context.error(), gl::NO_ERROR);
            }
        }

        /// ETC1 can be uploaded only as a whole image, so such a texture could not be filled.
        #[test]
        fn a_texture_of_a_format_that_cannot_be_filled_is_not_made() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            for format in [TexFormat::CompressedRgbEtc1, TexFormat::RedInteger] {
                assert!(TexelLayout::of(format).is_none(), "{format:?}");
                texture(&mut context, gl::TEXTURE_2D);
                let storage = WebGLCommand::TexStorage2D(gl::TEXTURE_2D, 1, format, 4, 4);
                context.apply(storage);
                assert_eq!(context.error(), gl::NO_ERROR, "GL was not asked");
            }
        }

        /// The warnings of the thread that runs a test. The other tests of this program run beside
        /// it in threads of their own.
        mod warnings {
            use std::cell::RefCell;
            use std::sync::Once;

            use log::{LevelFilter, Log, Metadata, Record};

            thread_local!(static WARNINGS: RefCell<Vec<String>> = const { RefCell::new(vec![]) });

            struct Logger;

            impl Log for Logger {
                fn enabled(&self, _: &Metadata) -> bool {
                    true
                }

                fn log(&self, record: &Record) {
                    WARNINGS.with_borrow_mut(|warnings| warnings.push(record.args().to_string()));
                }

                fn flush(&self) {}
            }

            pub(super) fn start() {
                static LOGGER: Once = Once::new();
                LOGGER.call_once(|| {
                    log::set_logger(&Logger).expect("the only logger of these tests");
                    log::set_max_level(LevelFilter::Warn);
                });
                WARNINGS.take();
            }

            pub(super) fn take() -> Vec<String> {
                WARNINGS.take()
            }
        }

        /// An error of the driver that a command clears before it calls GL is in the log. The
        /// commands are called past `WebGLImpl::apply`, which allows no error at its start.
        #[test]
        fn an_error_that_is_cleared_on_the_way_is_logged() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            texture(&mut context, gl::TEXTURE_2D);
            let line_width =
                |context: &mut SoftwareContext| WebGLImpl::line_width(&context.gl, 2.0);
            let tex_storage = |context: &mut SoftwareContext| {
                WebGLImpl::tex_storage(
                    &context.gl,
                    &mut context.state,
                    2,
                    gl::TEXTURE_2D,
                    1,
                    TexFormat::RGBA8,
                    (4, 4, 1),
                )
            };
            let commands: [(&str, &dyn Fn(&mut SoftwareContext)); 2] =
                [("LineWidth", &line_width), ("TexStorage", &tex_storage)];
            for (name, command) in commands {
                warnings::start();
                unsafe { context.gl.enable(0x1234) };
                command(&mut context);
                let said = warnings::take();
                assert_eq!(said.len(), 1, "{said:?}");
                // Not the command's own message, which would take the error for its own.
                let older = format!("older GL error 0x500 before {name}");
                assert!(said[0].contains(&older), "{said:?}");
                assert_eq!(context.error(), gl::NO_ERROR, "there is no error left");
            }

            // A filling that failed is there as well, with the texture that is not used.
            texture(&mut context, gl::TEXTURE_2D);
            context.state.filling = FillingBudget::fixed(Duration::ZERO);
            context.apply(WebGLCommand::TexStorage2D(
                gl::TEXTURE_2D,
                1,
                TexFormat::RGBA8,
                4,
                4,
            ));
            let said = warnings::take();
            assert!(
                said.iter().any(|warning| warning.contains("TooLong")),
                "{said:?}"
            );
        }

        // -----------------------------------------------------------------------------------
        // #1158: the budget for new textures, blits, and attachments that were never written.

        /// The filling of one texture takes from the time for the next one, and each context has
        /// a time of its own.
        #[test]
        fn many_textures_of_a_context_share_the_time_for_the_filling() {
            fn is_used(context: &mut SoftwareContext, side: u32) -> bool {
                texture(context, gl::TEXTURE_2D);
                let format = TexFormat::RGBA8;
                context.apply(WebGLCommand::TexStorage2D(
                    gl::TEXTURE_2D,
                    1,
                    format,
                    side,
                    side,
                ));
                assert_eq!(context.error(), gl::NO_ERROR);
                let bound = unsafe { context.gl.get_parameter_texture(gl::TEXTURE_BINDING_2D) };
                bound.is_some()
            }
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            context.state.filling = FillingBudget::fixed(MOST_FILLING_TIME);
            assert!(is_used(&mut context, 1024));
            let after_one = context.state.filling.left;
            assert!(after_one < MOST_FILLING_TIME);
            assert!(is_used(&mut context, 1024));
            assert!(context.state.filling.left < after_one);

            context.state.filling = FillingBudget::fixed(Duration::ZERO);
            assert!(!is_used(&mut context, 4), "there is no time left");
            context.state.filling.counted = Instant::now() - Duration::from_secs(1);
            assert!(is_used(&mut context, 4), "some of it came back");

            context.state.filling = FillingBudget::fixed(Duration::ZERO);
            let mut other = SoftwareContext::new(WebGLVersion::WebGL2);
            assert!(is_used(&mut other, 4), "another context");
        }

        /// A framebuffer of the page, bound, with a new texture of 8 by 8 texels.
        fn framebuffer_with_a_texture(context: &SoftwareContext, byte: u8) -> NativeFramebuffer {
            let gl = &context.gl;
            unsafe {
                let made = gl.create_texture().expect("a texture");
                gl.bind_texture(gl::TEXTURE_2D, Some(made));
                gl.tex_image_2d(
                    gl::TEXTURE_2D,
                    0,
                    gl::RGBA8 as i32,
                    8,
                    8,
                    0,
                    gl::RGBA,
                    gl::UNSIGNED_BYTE,
                    PixelUnpackData::Slice(Some(&[byte; 8 * 8 * 4])),
                );
                let framebuffer = gl.create_framebuffer().expect("a framebuffer");
                gl.bind_framebuffer(gl::FRAMEBUFFER, Some(framebuffer));
                gl.framebuffer_texture_2d(
                    gl::FRAMEBUFFER,
                    gl::COLOR_ATTACHMENT0,
                    gl::TEXTURE_2D,
                    Some(made),
                    0,
                );
                framebuffer
            }
        }

        /// Only the pixels that the command names are written, and of these only what the page's
        /// own scissor lets through. The scissor is the page's again afterwards.
        #[test]
        fn a_blit_writes_only_the_pixels_that_it_may() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            let part = |min: (i32, i32), max: (i32, i32)| {
                Box2D::new(Point2D::new(min.0, min.1), Point2D::new(max.0, max.1))
            };
            let all = part((0, 0), (8, 8));
            for (only, scissor, written) in [
                (None, None, all),
                (Some(part((2, 1), (5, 7))), None, part((2, 1), (5, 7))),
                (
                    Some(part((2, 1), (5, 7))),
                    Some([3, 0, 5, 4]),
                    part((3, 1), (5, 4)),
                ),
                (None, Some([3, 0, 5, 4]), part((3, 0), (8, 4))),
                (Some(part((2, 1), (2, 7))), None, part((0, 0), (0, 0))),
                (
                    Some(part((0, 0), (3, 3))),
                    Some([4, 4, 4, 4]),
                    part((0, 0), (0, 0)),
                ),
                (
                    Some(part((-1000, -1000), (1000, 4))),
                    None,
                    part((0, 0), (8, 4)),
                ),
            ] {
                let source = framebuffer_with_a_texture(&context, 0xFF);
                let destination = framebuffer_with_a_texture(&context, 0x55);
                let page = scissor.unwrap_or([1, 2, 3, 4]);
                let [x, y, width, height] = page;
                unsafe {
                    context
                        .gl
                        .bind_framebuffer(gl::READ_FRAMEBUFFER, Some(source));
                }
                context.apply(WebGLCommand::Scissor(x, y, width as u32, height as u32));
                context.apply(match scissor {
                    Some(_) => WebGLCommand::Enable(gl::SCISSOR_TEST),
                    None => WebGLCommand::Disable(gl::SCISSOR_TEST),
                });
                context.apply(WebGLCommand::BlitFrameBuffer(
                    0,
                    0,
                    8,
                    8,
                    0,
                    0,
                    8,
                    8,
                    gl::COLOR_BUFFER_BIT,
                    gl::NEAREST,
                    only,
                ));
                let case = format!("{only:?}, scissor {scissor:?}");
                assert_eq!(context.error(), gl::NO_ERROR, "{case}");
                let mut now = [0; 4];
                let mut bytes = [0u8; 8 * 8 * 4];
                unsafe {
                    let gl = &context.gl;
                    gl.get_parameter_i32_slice(gl::SCISSOR_BOX, &mut now);
                    assert_eq!(gl.is_enabled(gl::SCISSOR_TEST), scissor.is_some(), "{case}");
                    gl.bind_framebuffer(gl::READ_FRAMEBUFFER, Some(destination));
                    gl.read_pixels(
                        0,
                        0,
                        8,
                        8,
                        gl::RGBA,
                        gl::UNSIGNED_BYTE,
                        glow::PixelPackData::Slice(Some(&mut bytes)),
                    );
                }
                assert_eq!(now, page, "{case}");
                for (index, texel) in (0..).zip(bytes.chunks_exact(4)) {
                    let pixel = Point2D::new(index % 8, index / 8);
                    let expected = if written.contains(pixel) { 0xFF } else { 0x55 };
                    assert_eq!(texel, [expected; 4], "{case}, {pixel:?}");
                }
            }
        }

        /// A renderbuffer of 4 by 4 pixels at a color attachment of the framebuffer that is bound,
        /// with 1 in every channel.
        fn attach_ones(context: &SoftwareContext, index: u32, format: u32) {
            let gl = &context.gl;
            let attachment = gl::COLOR_ATTACHMENT0 + index;
            unsafe {
                let made = gl.create_renderbuffer().expect("a renderbuffer");
                gl.bind_renderbuffer(gl::RENDERBUFFER, Some(made));
                gl.renderbuffer_storage(gl::RENDERBUFFER, format, 4, 4);
                gl.framebuffer_renderbuffer(
                    gl::FRAMEBUFFER,
                    attachment,
                    gl::RENDERBUFFER,
                    Some(made),
                );
                let mut buffers = vec![gl::NONE; index as usize];
                buffers.push(attachment);
                gl.draw_buffers(&buffers);
                match format {
                    gl::RGBA8UI => gl.clear_buffer_u32_slice(gl::COLOR, index, &[1; 4]),
                    gl::RGBA8I => gl.clear_buffer_i32_slice(gl::COLOR, index, &[1; 4]),
                    _ => gl.clear_buffer_f32_slice(gl::COLOR, index, &[1.; 4]),
                }
            }
        }

        /// The sum of all channels of a color attachment, where 1 is a full channel.
        fn sum_of(context: &SoftwareContext, index: u32, format: u32) -> u32 {
            let (format, data_type) = match format {
                gl::RGBA8UI => (gl::RGBA_INTEGER, gl::UNSIGNED_INT),
                gl::RGBA8I => (gl::RGBA_INTEGER, gl::INT),
                _ => (gl::RGBA, gl::UNSIGNED_BYTE),
            };
            let is_bytes = data_type == gl::UNSIGNED_BYTE;
            let mut bytes = vec![0u8; if is_bytes { 64 } else { 256 }];
            unsafe {
                context.gl.read_buffer(gl::COLOR_ATTACHMENT0 + index);
                context.gl.read_pixels(
                    0,
                    0,
                    4,
                    4,
                    format,
                    data_type,
                    glow::PixelPackData::Slice(Some(&mut bytes)),
                );
            }
            let sum: u32 = bytes.iter().map(|byte| u32::from(*byte)).sum();
            if is_bytes { sum / 255 } else { sum }
        }

        fn new_framebuffer(context: &mut SoftwareContext) {
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::CreateFramebuffer(sender));
            let id = receiver.recv().expect("an answer").expect("a framebuffer");
            context.apply(WebGLCommand::BindFramebuffer(
                gl::FRAMEBUFFER,
                WebGLFramebufferBindingRequest::Explicit(id),
            ));
        }

        fn initialize(context: &mut SoftwareContext, colors: &[u32]) -> bool {
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::InitializeFramebuffer {
                colors: colors.to_vec(),
                depth: false,
                stencil: false,
                cleared: sender,
            });
            assert_eq!(context.error(), gl::NO_ERROR);
            receiver.recv().expect("an answer")
        }

        /// The attachments that the script names are cleared, whatever the page has set, the
        /// others keep what they hold, and what the page has set stays. New memory is often 0
        /// anyway, so each attachment holds something else before.
        #[test]
        fn an_attachment_is_cleared_whatever_the_page_has_set() {
            for format in [gl::RGBA8, gl::RGBA8UI, gl::RGBA8I] {
                for draw_buffers in [
                    [gl::NONE, gl::NONE],
                    [gl::COLOR_ATTACHMENT0, gl::NONE],
                    [gl::NONE, gl::COLOR_ATTACHMENT1],
                ] {
                    for discards in [false, true] {
                        let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
                        new_framebuffer(&mut context);
                        attach_ones(&context, 0, format);
                        attach_ones(&context, 1, format);
                        assert_eq!(sum_of(&context, 0, format), 64, "the control");
                        assert_eq!(sum_of(&context, 1, format), 64, "the control");

                        context.apply(WebGLCommand::DrawBuffers(draw_buffers.to_vec()));
                        context.apply(WebGLCommand::Scissor(0, 0, 1, 1));
                        context.apply(WebGLCommand::Enable(gl::SCISSOR_TEST));
                        context.apply(WebGLCommand::ColorMask(false, true, true, true));
                        if discards {
                            context.apply(WebGLCommand::Enable(gl::RASTERIZER_DISCARD));
                        }
                        let case = format!("{format:#x}, {draw_buffers:?}, discards: {discards}");
                        assert!(initialize(&mut context, &[1]), "{case}");
                        assert_eq!(sum_of(&context, 1, format), 0, "{case}");
                        assert_eq!(sum_of(&context, 0, format), 64, "{case}: another one");
                        assert!(initialize(&mut context, &[0]), "{case}");
                        assert_eq!(sum_of(&context, 0, format), 0, "{case}");

                        unsafe {
                            let gl = &context.gl;
                            let now = [gl::DRAW_BUFFER0, gl::DRAW_BUFFER0 + 1]
                                .map(|name| gl.get_parameter_i32(name) as u32);
                            assert_eq!(now, draw_buffers, "{case}");
                            assert_eq!(gl.is_enabled(gl::RASTERIZER_DISCARD), discards, "{case}");
                            assert!(gl.is_enabled(gl::SCISSOR_TEST), "{case}");
                        }
                    }
                }
            }
        }

        /// In WebGL 1 as well.
        #[test]
        fn an_attachment_is_cleared_in_webgl_1() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            new_framebuffer(&mut context);
            attach_ones(&context, 0, gl::RGBA8);
            assert_eq!(sum_of(&context, 0, gl::RGBA8), 64, "the control");
            assert!(initialize(&mut context, &[0]));
            assert_eq!(sum_of(&context, 0, gl::RGBA8), 0);
        }

        /// The script is told when nothing could be cleared: GL finds the framebuffer incomplete,
        /// it has no such attachment, or it is the canvas.
        #[test]
        fn what_was_not_cleared_is_not_said_to_be() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            assert!(!initialize(&mut context, &[0]), "the canvas");
            new_framebuffer(&mut context);
            assert!(!initialize(&mut context, &[0]), "no attachment at all");
            attach_ones(&context, 0, gl::RGBA8);
            assert!(initialize(&mut context, &[0]), "the control");
            assert!(!initialize(&mut context, &[0, 1000]), "no such attachment");
            unsafe {
                let gl = &context.gl;
                let other = gl.create_renderbuffer().expect("a renderbuffer");
                gl.bind_renderbuffer(gl::RENDERBUFFER, Some(other));
                gl.renderbuffer_storage_multisample(gl::RENDERBUFFER, 4, gl::RGBA8, 4, 4);
                gl.framebuffer_renderbuffer(
                    gl::FRAMEBUFFER,
                    gl::COLOR_ATTACHMENT1,
                    gl::RENDERBUFFER,
                    Some(other),
                );
            }
            assert!(!initialize(&mut context, &[0]), "two numbers of samples");
        }

        // -----------------------------------------------------------------------------------
        // Check 36 (#400, F9, F34 (a), F39 (a) to (c)): the senders and the arguments that a
        // process writes into a command do not end the thread.

        fn rectangle(width: u32, height: u32) -> euclid::default::Rect<u32> {
            euclid::default::Rect::new(
                euclid::default::Point2D::new(0, 0),
                Size2D::new(width, height),
            )
        }

        /// A command that is answered carries a sender that the process wrote, and the thread
        /// used to `unwrap` the send: a process that dropped the receiving end at once ended the
        /// thread, for every page. Each way that the thread answers (a send in the command, a
        /// helper that is given the sender, a reply that is made from memory) is tried with a
        /// sender that has no receiver, then the thread is shown to run an ordinary command.
        #[test]
        fn check_36_an_answer_into_a_sender_with_no_receiver_does_not_end_the_thread() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            // A sender with no receiver, of whatever type each command takes.
            macro_rules! dead {
                () => {{
                    let (sender, receiver) = channel().expect("a channel");
                    drop(receiver);
                    sender
                }};
            }
            context.buffer(gl::ARRAY_BUFFER, &[1, 2, 3, 4, 5, 6, 7, 8]);
            context.apply(WebGLCommand::GetContextAttributes(dead!()));
            context.apply(WebGLCommand::Finish(dead!()));
            context.apply(WebGLCommand::GetExtensions(dead!()));
            context.apply(WebGLCommand::CreateBuffer(dead!()));
            context.apply(WebGLCommand::CreateTexture(dead!()));
            context.apply(WebGLCommand::GetShaderPrecisionFormat(
                gl::FRAGMENT_SHADER,
                gl::HIGH_FLOAT,
                dead!(),
            ));
            context.apply(WebGLCommand::GetBufferSubData(
                gl::ARRAY_BUFFER,
                0,
                8,
                dead!(),
            ));
            context.apply(WebGLCommand::ReadPixels(
                rectangle(64, 64),
                gl::RGBA,
                gl::UNSIGNED_BYTE,
                dead!(),
            ));
            // An answer into a sender that has no receiver does not stop the next one.
            assert_eq!(context.read_pixels(), 16_384);
            assert_eq!(context.error(), gl::NO_ERROR);
        }

        /// The data of a `BufferData` and a `BufferSubData` comes with the command (#779): the
        /// thread waits for nothing. What a process that writes the command without its data does
        /// is in `preck/broker/tests/webgl_data.rs`.
        #[test]
        fn check_36_the_data_of_a_buffer_command_comes_with_it() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            let contents = |context: &mut SoftwareContext| {
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::GetBufferSubData(
                    gl::ARRAY_BUFFER,
                    0,
                    8,
                    sender,
                ));
                receiver.recv().expect("the contents").to_vec()
            };
            context.buffer(gl::ARRAY_BUFFER, &[1, 2, 3, 4, 5, 6, 7, 8]);
            assert_eq!(
                contents(&mut context),
                [1, 2, 3, 4, 5, 6, 7, 8],
                "the control"
            );

            // Data for the middle of the buffer, and none at all.
            for (offset, data) in [(2, vec![9, 10]), (4, vec![])] {
                context.apply(WebGLCommand::BufferSubData(
                    gl::ARRAY_BUFFER,
                    offset,
                    GenericSharedMemory::from_vec(data).into(),
                ));
            }
            assert_eq!(contents(&mut context), [1, 2, 9, 10, 5, 6, 7, 8]);
            assert_eq!(context.error(), gl::NO_ERROR);
        }

        /// `GetBufferSubData` of a range that the buffer does not have: GL maps nothing and
        /// returns null, and the thread built a slice from it. The answer is empty, nothing is
        /// unmapped, and the next command runs.
        #[test]
        fn check_36_a_range_of_a_buffer_that_it_does_not_have_is_answered_empty() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            context.buffer(gl::ARRAY_BUFFER, &[1, 2, 3, 4, 5, 6, 7, 8]);
            // Ranges that do not fit the 32-bit signed numbers that GL takes are refused too (a
            // cast would turn them into other ranges, and the answer was copied from a slice as
            // long as the process said, whatever GL had mapped): values around the limits.
            let past_32_bits = |value: u64| usize::try_from(value).ok();
            let mut ranges = vec![
                (0, 9),
                (4, 8),
                (9, 1),
                (0, usize::MAX),
                (usize::MAX, 4),
                (0, i32::MAX as usize + 1),
                (i32::MAX as usize + 1, 4),
                (0, u32::MAX as usize),
            ];
            for extra in 0..=8u64 {
                ranges.extend(past_32_bits((1 << 32) + extra).map(|length| (0, length)));
                ranges.extend(past_32_bits((1 << 32) + extra).map(|offset| (offset, 4)));
            }
            for (offset, length) in ranges {
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::GetBufferSubData(
                    gl::ARRAY_BUFFER,
                    offset,
                    length,
                    sender,
                ));
                let answer: GenericSharedMemory = receiver.recv().expect("an answer");
                assert!(answer.is_empty(), "range {offset} + {length}");
                // GL may leave an error of its own for the refusal (the script keeps its own).
                let _ = context.error();
            }
            // The control: a range that it has.
            let (sender, receiver) = channel().expect("a channel");
            context.apply(WebGLCommand::GetBufferSubData(
                gl::ARRAY_BUFFER,
                2,
                4,
                sender,
            ));
            let answer: GenericSharedMemory = receiver.recv().expect("an answer");
            assert_eq!(answer.to_vec(), [3, 4, 5, 6]);
            assert_eq!(context.error(), gl::NO_ERROR);
        }

        /// `ReadPixels` of a format or a type that the script does not send, or of more pixels
        /// than a drawing buffer holds, was an `unreachable!` and an allocation of billions of
        /// bytes. The answer is empty and the thread goes on.
        #[test]
        fn check_36_a_read_of_pixels_that_is_not_one_is_answered_empty() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL1);
            let read = |context: &mut SoftwareContext, width, height, format, pixel_type| {
                let (sender, receiver) = channel().expect("a channel");
                context.apply(WebGLCommand::ReadPixels(
                    rectangle(width, height),
                    format,
                    pixel_type,
                    sender,
                ));
                let (pixels, _): (GenericSharedMemory, _) = receiver.recv().expect("an answer");
                pixels.len()
            };
            assert_eq!(
                read(&mut context, 64, 64, gl::RGBA, gl::UNSIGNED_BYTE),
                16_384
            );
            assert_eq!(
                read(&mut context, 8, 8, gl::RGB, gl::UNSIGNED_SHORT_5_6_5),
                128
            );
            for (width, height, format, pixel_type) in [
                (64, 64, 0x1234, gl::UNSIGNED_BYTE),
                (64, 64, gl::DEPTH_COMPONENT, gl::UNSIGNED_BYTE),
                (64, 64, gl::RGBA, 0x4321),
                (u32::MAX, u32::MAX, gl::RGBA, gl::UNSIGNED_BYTE),
                (65_536, 65_536, gl::RGBA, gl::FLOAT),
                (1 << 30, 4, gl::RGBA, gl::UNSIGNED_BYTE),
                (8193, 8192, gl::RGBA, gl::FLOAT),
            ] {
                assert_eq!(
                    read(&mut context, width, height, format, pixel_type),
                    0,
                    "{width} x {height} {format:#x} {pixel_type:#x}"
                );
            }
            // The most that is allowed is allowed (8192 by 8192 pixels of 16 bytes is not read
            // here: what is checked is the size, not GL).
            assert_eq!(
                read_pixels_len(gl::RGBA, gl::FLOAT, Size2D::new(8192, 4096)),
                Some(8192 * 4096 * 16)
            );
            assert_eq!(
                read_pixels_len(gl::RGBA, gl::FLOAT, Size2D::new(8192, 8193)),
                None
            );
            assert_eq!(context.error(), gl::NO_ERROR);
        }

        /// A framebuffer like that of a surface, cleared to a red, a depth and a stencil.
        fn surface(
            gl: &Gl,
            depth_format: u32,
            depth_attachment: u32,
            (red, depth, stencil): (f32, f64, i32),
        ) -> Option<NativeFramebuffer> {
            unsafe {
                let framebuffer = Some(gl.create_framebuffer().expect("a framebuffer"));
                gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer);
                for (format, attachment) in [
                    (gl::RGBA8, gl::COLOR_ATTACHMENT0),
                    (depth_format, depth_attachment),
                ] {
                    let made = Some(gl.create_renderbuffer().expect("a renderbuffer"));
                    gl.bind_renderbuffer(gl::RENDERBUFFER, made);
                    gl.renderbuffer_storage(gl::RENDERBUFFER, format, 4, 4);
                    gl.framebuffer_renderbuffer(
                        gl::FRAMEBUFFER,
                        attachment,
                        gl::RENDERBUFFER,
                        made,
                    );
                }
                gl.clear_color(red, 0., 0., 1.);
                gl.clear_depth(depth);
                gl.clear_stencil(stencil);
                gl.clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT | gl::STENCIL_BUFFER_BIT);
                framebuffer
            }
        }

        /// The red, the depth and the stencil of a pixel of `surface`.
        fn values_of(gl: &Gl, surface: Option<NativeFramebuffer>) -> (u8, f32, u8) {
            let (mut color, mut depth, mut stencil) = ([0u8; 4], [0u8; 4], [0u8; 4]);
            unsafe {
                gl.bind_framebuffer(gl::FRAMEBUFFER, surface);
                for (format, data_type, bytes) in [
                    (gl::RGBA, gl::UNSIGNED_BYTE, &mut color),
                    (gl::DEPTH_COMPONENT, gl::FLOAT, &mut depth),
                    (gl::STENCIL_INDEX, gl::UNSIGNED_BYTE, &mut stencil),
                ] {
                    let bytes = glow::PixelPackData::Slice(Some(bytes));
                    gl.read_pixels(2, 2, 1, 1, format, data_type, bytes);
                }
            }
            (color[0], f32::from_ne_bytes(depth), stencil[0])
        }

        /// GL refuses to copy a depth buffer into one of another format. What was not held is not
        /// put back: the buffers that keep a drawing have an older one there (#1549).
        #[test]
        fn a_buffer_that_was_not_held_is_not_put_back() {
            let mut context = SoftwareContext::new(WebGLVersion::WebGL2);
            let gl = &context.gl;
            let size = Size2D::new(4, 4);
            let like_ours = |values| {
                surface(
                    gl,
                    gl::DEPTH24_STENCIL8,
                    gl::DEPTH_STENCIL_ATTACHMENT,
                    values,
                )
            };
            let cleared = (0., 1., 0);
            let mut held = None;

            HeldDrawing::hold(&mut held, gl, like_ours((1., 0., 7)), size);
            let next = like_ours(cleared);
            held.as_ref().expect("the buffers").put_back(gl, next);
            assert_eq!(values_of(gl, next), (255, 0., 7), "the control");

            let other = surface(gl, gl::DEPTH_COMPONENT16, gl::DEPTH_ATTACHMENT, (1., 0., 0));
            HeldDrawing::hold(&mut held, gl, other, size);
            let next = like_ours(cleared);
            held.as_ref().expect("the buffers").put_back(gl, next);
            assert_eq!(values_of(gl, next), (255, 1., 0), "only the colours");
            assert_eq!(context.error(), gl::NO_ERROR);
        }
    }
}
