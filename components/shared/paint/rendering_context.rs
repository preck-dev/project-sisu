/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#![deny(unsafe_code)]

use std::cell::{Cell, OnceCell, RefCell, RefMut};
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;

use dpi::PhysicalSize;
use embedder_traits::RefreshDriver;
use euclid::default::{Rect, Size2D as UntypedSize2D};
use euclid::{Point2D, Size2D};
use gleam::gl::{self, Gl};
use glow::{HasContext, NativeFramebuffer};
use image::RgbaImage;
use log::{debug, trace, warn};
use raw_window_handle::{DisplayHandle, WindowHandle};
pub use surfman::Error;
use surfman::chains::{PreserveBuffer, SwapChain};
use surfman::{
    Adapter, Connection, Context, ContextAttributeFlags, ContextAttributes, Device, GLApi,
    GLVersion, NativeWidget, Surface, SurfaceAccess, SurfaceInfo, SurfaceTexture, SurfaceType,
    WindowingApiError,
};
use webrender_api::units::{DeviceIntRect, DevicePixel};

use crate::window_adapter::{self, AdapterLuid};

/// The `RenderingContext` trait defines a set of methods for managing
/// an OpenGL or GLES rendering context.
/// Implementors of this trait are responsible for handling the creation,
/// management, and destruction of the rendering context and its associated
/// resources.
pub trait RenderingContext {
    /// Prepare this [`RenderingContext`] to be rendered upon by Servo. For instance,
    /// by binding a framebuffer to the current OpenGL context.
    fn prepare_for_rendering(&self) {}
    /// Read the contents of this [`Renderingcontext`] into an in-memory image. If the
    /// image cannot be read (for instance, if no rendering has taken place yet), then
    /// `None` is returned.
    ///
    /// In a double-buffered [`RenderingContext`] this is expected to read from the back
    /// buffer. That means that once Servo renders to the context, this should return those
    /// results, even before [`RenderingContext::present`] is called.
    fn read_to_image(&self, source_rectangle: DeviceIntRect) -> Option<RgbaImage>;
    /// Get the current size of this [`RenderingContext`].
    fn size(&self) -> PhysicalSize<u32>;
    /// Get the current size of this [`RenderingContext`] as [`Size2D`].
    fn size2d(&self) -> Size2D<u32, DevicePixel> {
        let size = self.size();
        Size2D::new(size.width, size.height)
    }
    /// Resizes the rendering surface to the given size.
    fn resize(&self, size: PhysicalSize<u32>);
    /// Presents the rendered frame to the screen. In a double-buffered context, this would
    /// swap buffers.
    fn present(&self);
    /// Makes the context the current OpenGL context for this thread.
    /// After calling this function, it is valid to use OpenGL rendering
    /// commands.
    fn make_current(&self) -> Result<(), Error>;
    /// Returns the `gleam` version of the OpenGL or GLES API.
    fn gleam_gl_api(&self) -> Rc<dyn gleam::gl::Gl>;
    /// Returns the OpenGL or GLES API.
    fn glow_gl_api(&self) -> Arc<glow::Context>;
    /// Creates a texture from a given surface and returns the surface texture,
    /// the OpenGL texture object, and the size of the surface. Default to `None`.
    fn create_texture(
        &self,
        _surface: Surface,
    ) -> Option<(SurfaceTexture, u32, UntypedSize2D<i32>)> {
        None
    }
    /// Destroys the texture and returns the surface. Default to `None`.
    fn destroy_texture(&self, _surface_texture: SurfaceTexture) -> Option<Surface> {
        None
    }
    /// The connection to the display server for WebGL. Default to `None`.
    fn connection(&self) -> Option<Connection> {
        None
    }
    /// Return the [`RefreshDriver`] for this [`RenderingContext`]. If `None` is returned,
    /// then the default timer-based [`RefreshDriver`] will be used.
    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        None
    }
    /// The associated adapter to use for WebGL. Default to `None`.
    fn adapter(&self) -> Option<Adapter> {
        None
    }
    /// Whether the graphics device is lost, by what making the context current has said or,
    /// where the context reports resets (ANGLE), by its reset status. Asking may make the
    /// context current. It stays lost until [`Self::renew`]. A loss that only `glGetError`
    /// reports is not seen here.
    fn is_device_lost(&self) -> bool {
        false
    }
    /// Leaves this thread with no context current, so that what would delete the objects of a
    /// context that cannot be made current does nothing, and takes no other context's.
    fn make_no_context_current(&self) -> Result<(), Error> {
        Err(Error::UnsupportedOnThisPlatform)
    }
    /// Replaces the device, the context and the surface by new ones of the same size. What was
    /// taken from the context before ([`Self::gleam_gl_api`], textures) is of no use then.
    fn renew(&self) -> Result<(), Error> {
        Err(Error::UnsupportedOnThisPlatform)
    }
    /// Whether WebGL is on devices that [`Self::renew`] does not take away, so that its
    /// contexts and pictures are still there afterwards.
    fn webgl_outlives_renewal(&self) -> bool {
        false
    }
    /// Whether the window has gone to another graphics adapter than the one that this
    /// context's device was chosen for, so that [`Self::renew`] would follow it.
    fn adapter_changed(&self) -> bool {
        false
    }
    /// Like [`Self::renew`], with a device that draws on the processor in place of a card
    /// that cannot be had or keeps being lost. Fails if this context draws on the processor
    /// already, or cannot be made to.
    fn renew_in_software(&self) -> Result<(), Error> {
        Err(Error::UnsupportedOnThisPlatform)
    }
}

/// Which of a connection's adapters a context takes its device from.
type ChooseAdapter = fn(&Connection) -> Result<Adapter, Error>;

/// A rendering context that uses the Surfman library to create and manage
/// the OpenGL context and surface. This struct provides the default implementation
/// of the `RenderingContext` trait, handling the creation, management, and destruction
/// of the rendering context and its associated resources.
///
/// The `SurfmanRenderingContext` struct encapsulates the necessary data and methods
/// to interact with the Surfman library, including creating surfaces, binding surfaces,
/// resizing surfaces, presenting rendered frames, and managing the OpenGL context state.
struct SurfmanRenderingContext {
    gleam_gl: Rc<dyn Gl>,
    glow_gl: Arc<glow::Context>,
    device: RefCell<Device>,
    context: RefCell<Context>,
    refresh_driver: Option<Rc<dyn RefreshDriver>>,
    device_lost: Cell<bool>,
    /// `glGetGraphicsResetStatus`, where the context was asked to report resets.
    reset_status: Option<ResetStatus>,
}

/// The signature of `glGetGraphicsResetStatus`.
type ResetStatus = unsafe extern "system" fn() -> u32;

/// Call this before surfman destroys a surface of `context`: it deletes the framebuffer in
/// whatever context is current, and another context gives out the same names, so a renewed one
/// would lose its own. Leaves `context` current, or none if it cannot be.
fn make_current_to_destroy(device: &Device, context: &Context) {
    if device.make_context_current(context).is_err() {
        let _ = device.make_no_context_current();
    }
}

impl Drop for SurfmanRenderingContext {
    fn drop(&mut self) {
        let device = &mut self.device.borrow_mut();
        let context = &mut self.context.borrow_mut();
        make_current_to_destroy(device, context);
        let _ = device.destroy_context(context);
    }
}

impl SurfmanRenderingContext {
    fn new(
        connection: &Connection,
        adapter: &Adapter,
        refresh_driver: Option<Rc<dyn RefreshDriver>>,
    ) -> Result<Self, Error> {
        let device = connection.create_device(adapter)?;

        let flags = ContextAttributeFlags::ALPHA |
            ContextAttributeFlags::DEPTH |
            ContextAttributeFlags::STENCIL;
        let gl_api = connection.gl_api();
        // A context that asks for it is told of a reset of its device (#1416). Without this
        // ANGLE shows no sign of a lost context at all.
        let mut reports_resets = ON_MESA || (cfg!(windows) && matches!(gl_api, GLApi::GLES));
        let version = match &gl_api {
            GLApi::GLES => surfman::GLVersion { major: 3, minor: 0 },
            GLApi::GL => surfman::GLVersion { major: 3, minor: 2 },
        };
        let create_context = |flags| {
            let descriptor =
                device.create_context_descriptor(&ContextAttributes { flags, version })?;
            device.create_context(&descriptor, None)
        };
        let told_of_resets = reports_resets.then(|| {
            create_context(flags | ContextAttributeFlags::RESET_NOTIFICATION).inspect_err(|error| {
                warn!("No context that reports resets of the graphics device: {error:?}")
            })
        });
        let mut context = match told_of_resets {
            Some(Ok(context)) => context,
            // A driver that cannot report them draws as well without.
            _ => {
                reports_resets = false;
                create_context(flags).inspect_err(|_| {
                    print_diagnostics_information_on_context_creation_failure(
                        &device, gl_api, version,
                    )
                })?
            },
        };

        // `glow::Context::from_loader_function` immediately queries `GL_VERSION`, so the
        // context must be current.
        if let Err(error) = device.make_context_current(&context) {
            let _ = device.destroy_context(&mut context);
            return Err(error);
        }

        #[expect(unsafe_code)]
        let gleam_gl = {
            match gl_api {
                GLApi::GL => unsafe {
                    gl::GlFns::load_with(|func_name| device.get_proc_address(&context, func_name))
                },
                GLApi::GLES => unsafe {
                    gl::GlesFns::load_with(|func_name| device.get_proc_address(&context, func_name))
                },
            }
        };

        #[expect(unsafe_code)]
        let glow_gl = unsafe {
            glow::Context::from_loader_function(|function_name| {
                device.get_proc_address(&context, function_name)
            })
        };

        let reset_status_name = match gl_api {
            GLApi::GL => "glGetGraphicsResetStatusARB",
            GLApi::GLES => "glGetGraphicsResetStatusEXT",
        };
        // SAFETY: the signature of `GL_ARB_robustness` and `GL_EXT_robustness`.
        #[expect(unsafe_code)]
        let reset_status = reports_resets
            .then(|| device.get_proc_address(&context, reset_status_name))
            .filter(|address| !address.is_null())
            .map(|address| unsafe {
                std::mem::transmute::<*const std::ffi::c_void, ResetStatus>(address)
            });
        if reports_resets && reset_status.is_none() {
            warn!("No {reset_status_name}: a lost graphics device may go unnoticed");
        }

        Ok(SurfmanRenderingContext {
            gleam_gl,
            glow_gl: Arc::new(glow_gl),
            device: RefCell::new(device),
            context: RefCell::new(context),
            refresh_driver,
            device_lost: Cell::new(false),
            reset_status,
        })
    }

    /// See [`RenderingContext::is_device_lost`].
    fn is_device_lost(&self) -> bool {
        // The reset status is that of the current context, so it is asked as this one is
        // made current.
        if self.reset_status.is_some() {
            let _ = self.make_current();
        }
        self.device_lost.get()
    }

    /// Has the driver lose the context, with ANGLE's `GL_CHROMIUM_lose_context`. `false`
    /// where that cannot be done, or would not be noticed.
    fn lose_by_driver(&self) -> bool {
        // Only ANGLE has it: elsewhere the address of a function that is not there need not
        // be null.
        if !cfg!(windows) || self.reset_status.is_none() || self.make_current().is_err() {
            return false;
        }
        let address = self
            .device
            .borrow()
            .get_proc_address(&self.context.borrow(), "glLoseContextCHROMIUM");
        if address.is_null() {
            return false;
        }
        // SAFETY: the signature of GL_CHROMIUM_lose_context.
        #[expect(unsafe_code)]
        let lose: unsafe extern "system" fn(u32, u32) = unsafe { std::mem::transmute(address) };
        const GUILTY_CONTEXT_RESET: u32 = 0x8253;
        const INNOCENT_CONTEXT_RESET: u32 = 0x8254;
        // SAFETY: the context that the function was taken from is current.
        #[expect(unsafe_code)]
        unsafe {
            lose(GUILTY_CONTEXT_RESET, INNOCENT_CONTEXT_RESET)
        };
        true
    }

    fn create_surface(&self, surface_type: SurfaceType<NativeWidget>) -> Result<Surface, Error> {
        let device = &mut self.device.borrow_mut();
        let context = &self.context.borrow();
        device.create_surface(context, SurfaceAccess::GPUOnly, surface_type)
    }

    fn bind_surface(&self, surface: Surface) -> Result<(), Error> {
        let device = &self.device.borrow();
        let context = &mut self.context.borrow_mut();
        device
            .bind_surface_to_context(context, surface)
            .map_err(|(err, mut surface)| {
                let _ = device.destroy_surface(context, &mut surface);
                err
            })?;
        Ok(())
    }

    fn create_attached_swap_chain(&self) -> Result<SwapChain<Device>, Error> {
        let device = &mut self.device.borrow_mut();
        let context = &mut self.context.borrow_mut();
        SwapChain::create_attached(device, context, SurfaceAccess::GPUOnly)
    }

    fn resize_bound_surface(&self, size: PhysicalSize<u32>) -> Result<(), Error> {
        if size.width == 0 || size.height == 0 {
            log::error!("Unable to resize to size under 1x1 ({size:?} provided)");
            return Err(Error::Failed);
        }

        let size = Size2D::new(size.width as i32, size.height as i32);
        self.device
            .borrow()
            .resize_bound_surface(&mut self.context.borrow_mut(), size)
    }

    fn present_bound_surface(&self) -> Result<(), Error> {
        self.device
            .borrow()
            .present_bound_surface(&mut self.context.borrow_mut())
    }

    fn framebuffer(&self) -> Option<NativeFramebuffer> {
        let device = &self.device.borrow();
        let context = &self.context.borrow();
        device
            .context_surface_info(context)
            .unwrap_or(None)
            .and_then(|info| info.framebuffer_object)
    }

    fn prepare_for_rendering(&self) {
        let framebuffer_id = self
            .framebuffer()
            .map_or(0, |framebuffer| framebuffer.0.into());
        self.gleam_gl
            .bind_framebuffer(gleam::gl::FRAMEBUFFER, framebuffer_id);
    }

    fn read_to_image(&self, source_rectangle: DeviceIntRect) -> Option<RgbaImage> {
        let framebuffer_id = self
            .framebuffer()
            .map_or(0, |framebuffer| framebuffer.0.into());
        let (image, lost) = Framebuffer::read_framebuffer_to_image(
            &self.gleam_gl,
            framebuffer_id,
            source_rectangle,
        );
        if lost {
            self.device_lost.set(true);
        }
        image
    }

    fn make_no_context_current(&self) -> Result<(), Error> {
        self.device.borrow().make_no_context_current()
    }

    fn make_current(&self) -> Result<(), Error> {
        let lost = WindowingApiError::ContextLost;
        if self.device_lost.get() {
            return Err(Error::MakeCurrentFailed(lost));
        }
        let device = &self.device.borrow();
        let context = &mut self.context.borrow();
        let result = device.make_context_current(context);
        if matches!(
            result,
            Err(Error::MakeCurrentFailed(WindowingApiError::ContextLost))
        ) {
            self.device_lost.set(true);
        }
        // ANGLE makes a lost context current like any other: only the reset status tells.
        if result.is_ok() &&
            let Some(reset_status) = self.reset_status
        {
            // SAFETY: the context that the function was taken from is current.
            #[expect(unsafe_code)]
            let status = unsafe { reset_status() };
            if status != gl::NO_ERROR {
                warn!("The graphics device was reset (status {status:#x})");
                self.device_lost.set(true);
                return Err(Error::MakeCurrentFailed(lost));
            }
        }
        result
    }

    fn create_texture(
        &self,
        surface: Surface,
    ) -> Option<(SurfaceTexture, u32, UntypedSize2D<i32>)> {
        let device = &self.device.borrow();
        let context = &mut self.context.borrow_mut();
        let SurfaceInfo {
            id: front_buffer_id,
            size,
            ..
        } = device.surface_info(&surface);
        debug!("... getting texture for surface {:?}", front_buffer_id);
        let surface_texture = device.create_surface_texture(context, surface).unwrap();
        let gl_texture = device
            .surface_texture_object(&surface_texture)
            .map(|tex| tex.0.get())
            .unwrap_or(0);
        Some((surface_texture, gl_texture, size))
    }

    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        let device = &self.device.borrow();
        let context = &mut self.context.borrow_mut();
        device
            .destroy_surface_texture(context, surface_texture)
            .map_err(|(error, _)| error)
            .ok()
    }

    fn connection(&self) -> Option<Connection> {
        Some(self.device.borrow().connection())
    }

    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        self.refresh_driver.clone()
    }

    fn adapter(&self) -> Option<Adapter> {
        Some(self.device.borrow().adapter())
    }
}

/// Whether the GL library is Mesa's, as on Linux and FreeBSD. Mesa chooses between a card and
/// its software renderer when a display is initialised, by what the environment says then.
const ON_MESA: bool = cfg!(all(
    unix,
    not(any(
        target_vendor = "apple",
        target_os = "android",
        target_env = "ohos"
    ))
));

/// Where GLVND lists Mesa's EGL library. Beside another maker's library, naming this file takes
/// Mesa, the one that has a software renderer to ask for.
const MESA_EGL_LIST: &str = "/usr/share/glvnd/egl_vendor.d/50_mesa.json";
const EGL_LISTS_VARIABLE: &str = "__EGL_VENDOR_LIBRARY_FILENAMES";

/// The variables that have the system's GL draw in software. A list of EGL libraries that is
/// set already is left as it is.
#[expect(clippy::fn_params_excessive_bools)]
fn software_variables(
    on_mesa: bool,
    mesa_egl_listed: bool,
    is_set: impl Fn(&str) -> bool,
) -> Vec<(&'static str, &'static str)> {
    if !on_mesa {
        return Vec::new();
    }
    let mut variables = vec![("LIBGL_ALWAYS_SOFTWARE", "1")];
    if mesa_egl_listed && !is_set(EGL_LISTS_VARIABLE) {
        variables.push((EGL_LISTS_VARIABLE, MESA_EGL_LIST));
    }
    variables
}

/// Whether `GL_RENDERER` names one of Mesa's renderers that run on the processor.
fn is_software_renderer(renderer: &str) -> bool {
    ["llvmpipe", "softpipe", "SWR", "Software Rasterizer"]
        .iter()
        .any(|name| renderer.starts_with(name)) ||
        (renderer.starts_with("zink ") && renderer.contains("(llvmpipe"))
}

/// On Mesa, refuses a context that was asked for in software and is drawn by something else.
fn require_software(on_mesa: bool, renderer: &str) -> Result<(), Error> {
    if !on_mesa || is_software_renderer(renderer) {
        return Ok(());
    }
    // On standard error too: not every program that embeds the engine has a logger.
    let message = format!(
        "The software renderer was asked for, but \"{renderer}\" answers. The engine does not \
         draw with it. On Linux, LIBGL_ALWAYS_SOFTWARE=1 has to be set before the program starts \
         a thread."
    );
    log::error!("{message}");
    eprintln!("{message}");
    Err(Error::DeviceOpenFailed)
}

/// What the system says of the graphics driver behind an adapter.
#[derive(Clone, Debug)]
pub struct SystemDriver {
    /// OpenGL's `GL_VENDOR`, `GL_RENDERER` and `GL_VERSION`.
    pub vendor: String,
    pub renderer: String,
    pub version: String,
    /// See [`SoftwareRenderingContext::driver_of_adapter`].
    pub adapter: Option<(u32, [u16; 4])>,
}

/// A software rendering context that uses a software OpenGL implementation to render
/// Servo. This will generally have bad performance, but can be used in situations where
/// it is more convenient to have consistent, but slower display output.
///
/// The results of the render can be accessed via [`RenderingContext::read_to_image`].
pub struct SoftwareRenderingContext {
    size: Cell<PhysicalSize<u32>>,
    /// Replaced as a whole when the device is lost.
    drawn: RefCell<DrawnWith>,
    choose_adapter: Cell<ChooseAdapter>,
    software: Cell<bool>,
}

/// Carries WebGL's pictures to the card, where WebRender draws on it and WebGL stays on the
/// software renderer: Direct3D does not share a surface between two adapters, so the picture
/// goes through the processor.
struct WebGlCopier {
    connection: Connection,
    /// On the software adapter, as WebGL is, so that it can open WebGL's surfaces. Made for
    /// the first picture: a window without WebGL needs no device for it.
    reader: OnceCell<SurfmanRenderingContext>,
    /// For each locked picture, the reader's name of it and the card's texture with the copy.
    copies: RefCell<Vec<(u32, u32)>>,
}

impl WebGlCopier {
    fn new(connection: Connection) -> Self {
        WebGlCopier {
            connection,
            reader: OnceCell::new(),
            copies: RefCell::new(Vec::new()),
        }
    }

    /// The adapter that WebGL is to take its devices from.
    fn adapter(&self) -> Option<Adapter> {
        self.connection.create_software_adapter().ok()
    }

    /// The reader, made now if there is none yet. Making it changes the current context.
    fn reader(&self) -> Result<&SurfmanRenderingContext, Error> {
        if let Some(reader) = self.reader.get() {
            return Ok(reader);
        }
        let adapter = self.connection.create_software_adapter()?;
        let reader = SurfmanRenderingContext::new(&self.connection, &adapter, None)?;
        Ok(self.reader.get_or_init(|| reader))
    }

    /// Like [`SurfmanRenderingContext::create_texture`], with the texture a copy that `card`
    /// can draw. It is 0 if the card's context cannot be had, as when its device is lost.
    /// Leaves `card` current.
    fn create_texture(
        &self,
        card: &SurfmanRenderingContext,
        surface: Surface,
    ) -> Option<(SurfaceTexture, u32, UntypedSize2D<i32>)> {
        let reader = match self.reader() {
            Ok(reader) => reader,
            Err(error) => {
                warn!("Could not read a picture of WebGL: {error:?}");
                // surfman panics when a surface is dropped, and there is nothing that could
                // destroy this one.
                std::mem::forget(surface);
                let _ = card.make_current();
                return None;
            },
        };
        if let Err(error) = reader.make_current() {
            warn!("Could not read a picture of WebGL: {error:?}");
        }
        let (surface_texture, name, size) = reader.create_texture(surface)?;
        // Making the surface texture can change which context is current.
        let pixels = reader.make_current().is_ok().then(|| {
            let gl = &reader.gleam_gl;
            let framebuffer = gl.gen_framebuffers(1)[0];
            gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer);
            gl.framebuffer_texture_2d(
                gl::FRAMEBUFFER,
                gl::COLOR_ATTACHMENT0,
                gl::TEXTURE_2D,
                name,
                0,
            );
            let pixels = gl.read_pixels(0, 0, size.width, size.height, gl::RGBA, gl::UNSIGNED_BYTE);
            gl.delete_framebuffers(&[framebuffer]);
            pixels
        });
        let copy = match (card.make_current(), pixels) {
            (Ok(()), Some(pixels)) => upload(&card.gleam_gl, size, &pixels),
            _ => 0,
        };
        self.copies.borrow_mut().push((name, copy));
        Some((surface_texture, copy, size))
    }

    /// Like [`SurfmanRenderingContext::destroy_texture`], and deletes the copy.
    fn destroy_texture(
        &self,
        card: &SurfmanRenderingContext,
        surface_texture: SurfaceTexture,
    ) -> Option<Surface> {
        // There is no surface texture without the reader that made it.
        let reader = self.reader.get()?;
        let name = reader
            .device
            .borrow()
            .surface_texture_object(&surface_texture)
            .map_or(0, |texture| texture.0.get());
        let copy = {
            let mut copies = self.copies.borrow_mut();
            let index = copies.iter().position(|(read, _)| *read == name);
            index.map(|index| copies.swap_remove(index).1)
        };
        if let Some(copy) = copy &&
            card.make_current().is_ok()
        {
            card.gleam_gl.delete_textures(&[copy]);
        }
        if let Err(error) = reader.make_current() {
            warn!("Could not give back a picture of WebGL: {error:?}");
            // surfman deletes the reader's name of the texture in whatever context is
            // current, which would be the card's.
            let _ = reader.make_no_context_current();
        }
        let surface = reader.destroy_texture(surface_texture);
        let _ = card.make_current();
        surface
    }
}

/// A new texture of the current context with these RGBA pixels. What WebRender has bound, and
/// how it has said that pixels are unpacked, is left as it was: it does not expect a change.
fn upload(gl: &Rc<dyn Gl>, size: UntypedSize2D<i32>, pixels: &[u8]) -> u32 {
    let mut texture_before = [0];
    let mut buffer_before = [0];
    let mut row_length_before = [0];
    // SAFETY: each of the three is one integer.
    #[expect(unsafe_code)]
    unsafe {
        gl.get_integer_v(gl::TEXTURE_BINDING_2D, &mut texture_before);
        gl.get_integer_v(gl::PIXEL_UNPACK_BUFFER_BINDING, &mut buffer_before);
        gl.get_integer_v(gl::UNPACK_ROW_LENGTH, &mut row_length_before);
    }
    gl.bind_buffer(gl::PIXEL_UNPACK_BUFFER, 0);
    gl.pixel_store_i(gl::UNPACK_ROW_LENGTH, 0);

    let texture = gl.gen_textures(1)[0];
    gl.bind_texture(gl::TEXTURE_2D, texture);
    for (name, value) in [
        (gl::TEXTURE_MIN_FILTER, gl::LINEAR),
        (gl::TEXTURE_MAG_FILTER, gl::LINEAR),
        (gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE),
        (gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE),
    ] {
        gl.tex_parameter_i(gl::TEXTURE_2D, name, value as i32);
    }
    gl.tex_image_2d(
        gl::TEXTURE_2D,
        0,
        gl::RGBA as i32,
        size.width,
        size.height,
        0,
        gl::RGBA,
        gl::UNSIGNED_BYTE,
        Some(pixels),
    );

    gl.bind_texture(gl::TEXTURE_2D, texture_before[0] as u32);
    gl.bind_buffer(gl::PIXEL_UNPACK_BUFFER, buffer_before[0] as u32);
    gl.pixel_store_i(gl::UNPACK_ROW_LENGTH, row_length_before[0]);
    texture
}

/// What of a [`SoftwareRenderingContext`] belongs to one graphics device.
struct DrawnWith {
    surfman_rendering_info: SurfmanRenderingContext,
    /// Only on the card on Windows: elsewhere WebGL is on the adapter that WebRender is on.
    webgl_copier: Option<WebGlCopier>,
    swap_chain: SwapChain<Device>,
    /// The window's adapter when this device was chosen.
    asked: Option<AdapterLuid>,
}

impl DrawnWith {
    fn new(
        size: PhysicalSize<u32>,
        refresh_driver: Option<Rc<dyn RefreshDriver>>,
        choose_adapter: ChooseAdapter,
        software: bool,
    ) -> Result<Self, Error> {
        let connection = Connection::new()?;
        let asked = window_adapter::wanted();
        let adapter = choose_adapter(&connection)?;
        let surfman_rendering_info =
            SurfmanRenderingContext::new(&connection, &adapter, refresh_driver)?;
        if software {
            let renderer = surfman_rendering_info.gleam_gl.get_string(gl::RENDERER);
            require_software(ON_MESA, &renderer)?;
        }
        let webgl_copier =
            (cfg!(windows) && !software).then(|| WebGlCopier::new(connection.clone()));

        let surfman_size = Size2D::new(size.width as i32, size.height as i32);
        let surface =
            surfman_rendering_info.create_surface(SurfaceType::Generic { size: surfman_size })?;
        surfman_rendering_info.bind_surface(surface)?;
        surfman_rendering_info.make_current()?;

        let swap_chain = surfman_rendering_info.create_attached_swap_chain()?;
        Ok(DrawnWith {
            surfman_rendering_info,
            webgl_copier,
            swap_chain,
            asked,
        })
    }
}

impl SoftwareRenderingContext {
    /// Has the system's GL draw in software, on Linux and FreeBSD; elsewhere it does nothing,
    /// as the software adapter is asked for when the context is made. Call it first of all in a
    /// program that draws in software: once a display has been initialised it changes nothing
    /// for that display, and the context is then refused if a card answers.
    ///
    /// The choice is for the whole process, also for GL that is not the engine's, and programs
    /// that it starts inherit it.
    ///
    /// # Safety
    ///
    /// No other thread may be running: this changes the environment of the process.
    #[expect(unsafe_code)]
    pub unsafe fn ask_for_software_rendering() {
        let mesa_egl_listed = std::path::Path::new(MESA_EGL_LIST).exists();
        let variables = software_variables(ON_MESA, mesa_egl_listed, |name| {
            std::env::var_os(name).is_some()
        });
        for (name, value) in variables {
            // SAFETY: the caller says that no other thread is running.
            unsafe { std::env::set_var(name, value) };
        }
    }

    /// Which driver answers on the system's graphics adapter, the one that
    /// [`Self::new_on_system_adapter`] would take. An error where no context can be made there.
    /// On Linux this initialises the display for the card, after which the same process may not
    /// be able to draw in software: ask in a process of its own.
    pub fn system_adapter_driver(high_performance: bool) -> Result<SystemDriver, Error> {
        let adapter = if high_performance {
            window_adapter::or_hardware
        } else {
            window_adapter::or_low_power
        };
        let context =
            Self::new_with_optional_refresh_driver(PhysicalSize::new(1, 1), None, adapter, false)?;
        context.make_current()?;
        let gl_api = context.gleam_gl_api();
        Ok(SystemDriver {
            vendor: gl_api.get_string(gl::VENDOR),
            renderer: gl_api.get_string(gl::RENDERER),
            version: gl_api.get_string(gl::VERSION),
            adapter: context.adapter_luid().and_then(Self::driver_of_adapter),
        })
    }

    /// The maker's PCI number and the driver's version of the adapter `luid`. Only Windows
    /// with ANGLE says them.
    pub fn driver_of_adapter(luid: AdapterLuid) -> Option<(u32, [u16; 4])> {
        #[cfg(all(windows, feature = "no-wgl"))]
        {
            window_adapter::dxgi::driver_of(luid)
        }
        #[cfg(not(all(windows, feature = "no-wgl")))]
        {
            let _ = luid;
            None
        }
    }

    pub fn new(size: PhysicalSize<u32>) -> Result<Self, Error> {
        Self::new_with_optional_refresh_driver(
            size,
            None,
            Connection::create_software_adapter,
            true,
        )
    }

    pub fn new_with_refresh_driver(
        size: PhysicalSize<u32>,
        refresh_driver: Rc<dyn RefreshDriver>,
    ) -> Result<Self, Error> {
        Self::new_with_optional_refresh_driver(
            size,
            Some(refresh_driver),
            Connection::create_software_adapter,
            true,
        )
    }

    /// Like [`Self::new`], on the system's graphics adapter and not the software one: the card
    /// that saves power, or with `high_performance` the fast one. There is still no window.
    /// Where [`Self::draw_beside`] has named the window's adapter, that one comes first.
    ///
    /// What is drawn with this context reaches the card's driver. Once that device is lost the
    /// engine asks for a new one with [`RenderingContext::renew`]. On Windows WebGL stays on
    /// the software renderer all the same, and its pictures are copied to the card.
    pub fn new_on_system_adapter(
        size: PhysicalSize<u32>,
        high_performance: bool,
        refresh_driver: Rc<dyn RefreshDriver>,
    ) -> Result<Self, Error> {
        let adapter = if high_performance {
            window_adapter::or_hardware
        } else {
            window_adapter::or_low_power
        };
        Self::new_with_optional_refresh_driver(size, Some(refresh_driver), adapter, false)
    }

    /// Names the graphics adapter that the embedder's window draws on, for every context on
    /// a card in this process: new ones take it, and one that has another says so with
    /// [`RenderingContext::adapter_changed`]. Only Windows with ANGLE can follow it.
    pub fn draw_beside(adapter: Option<AdapterLuid>) {
        window_adapter::want(adapter);
    }

    /// Has every context on a card in this process be on an adapter that `rule` permits,
    /// also where the named one cannot be had and the system chooses another. Where none is
    /// permitted, making or renewing such a context fails. Only Windows with ANGLE can tell
    /// adapters apart; elsewhere the rule is not asked.
    pub fn draw_only_on(rule: Option<fn(AdapterLuid) -> bool>) {
        window_adapter::only(rule);
    }

    /// Whether this context was made to draw on a card, and not in software.
    pub fn draws_on_card(&self) -> bool {
        !self.software.get()
    }

    /// The adapter of this context's device. `None` where the processor draws, and where the
    /// system gives adapters no LUID.
    #[cfg(all(windows, feature = "no-wgl"))]
    #[expect(unsafe_code)]
    pub fn adapter_luid(&self) -> Option<AdapterLuid> {
        if self.software.get() {
            return None;
        }
        let drawn = self.drawn.borrow();
        let native = drawn.surfman_rendering_info.device.borrow().native_device();
        // SAFETY: the device comes with a reference for us.
        unsafe { window_adapter::dxgi::adapter_of(native.d3d11_device) }
    }

    /// Only Windows with ANGLE names a context's adapter.
    #[cfg(not(all(windows, feature = "no-wgl")))]
    pub fn adapter_luid(&self) -> Option<AdapterLuid> {
        None
    }

    /// The context of [`Self::new_on_system_adapter`] with nothing to time its pictures.
    #[cfg(all(test, windows, feature = "no-wgl"))]
    pub(crate) fn new_on_system_adapter_for_test(size: PhysicalSize<u32>) -> Result<Self, Error> {
        Self::new_with_optional_refresh_driver(size, None, window_adapter::or_low_power, false)
    }

    fn new_with_optional_refresh_driver(
        size: PhysicalSize<u32>,
        refresh_driver: Option<Rc<dyn RefreshDriver>>,
        choose_adapter: ChooseAdapter,
        software: bool,
    ) -> Result<Self, Error> {
        if size.width == 0 || size.height == 0 {
            log::error!(
                "Unable to create SoftwareRenderingContext with size under 1x1 ({size:?} provided)"
            );
            return Err(Error::Failed);
        }

        Ok(SoftwareRenderingContext {
            size: Cell::new(size),
            drawn: RefCell::new(DrawnWith::new(
                size,
                refresh_driver,
                choose_adapter,
                software,
            )?),
            choose_adapter: Cell::new(choose_adapter),
            software: Cell::new(software),
        })
    }

    fn renew_with(&self, choose_adapter: ChooseAdapter, software: bool) -> Result<(), Error> {
        let new = DrawnWith::new(
            self.size.get(),
            self.refresh_driver(),
            choose_adapter,
            software,
        )?;
        drop(self.drawn.replace(new));
        // Taking the old context down can leave no context current.
        self.make_current()
    }

    /// For handing the picture to other Direct3D code without copying it through memory
    /// (issue #1225). Calls `take` with the Direct3D 11 device of the context, an
    /// `ID3D11Device` with a reference that `take` releases, and the DXGI share handle of the
    /// surface that is being drawn into. The surface is not bound meanwhile, so what was drawn
    /// is in it and nothing more is drawn until `take` has returned.
    #[cfg(all(windows, feature = "no-wgl"))]
    pub fn with_unbound_surface(
        &self,
        take: &mut dyn FnMut(*mut std::ffi::c_void, *mut std::ffi::c_void),
    ) -> Result<(), Error> {
        let drawn = self.drawn.borrow();
        let rendering = &drawn.surfman_rendering_info;
        rendering.make_current()?;
        rendering.gleam_gl.flush();
        let device = rendering.device.borrow();
        let mut context = rendering.context.borrow_mut();
        let Some(mut surface) = device.unbind_surface_from_context(&mut context)? else {
            return Err(Error::Failed);
        };
        let share = surface.share_handle();
        if let Some(share) = share {
            take(device.native_device().d3d11_device.cast(), share.cast());
        }
        if let Err((error, returned)) = device.bind_surface_to_context(&mut context, surface) {
            surface = returned;
            let _ = device.destroy_surface(&mut context, &mut surface);
            return Err(error);
        }
        share.map(drop).ok_or(Error::Failed)
    }

    /// Makes the context answer as one whose device is lost, until it is renewed. The device
    /// itself is as before: this is not what a driver does.
    #[doc(hidden)]
    pub fn lose_for_testing(&self) {
        self.drawn
            .borrow()
            .surfman_rendering_info
            .device_lost
            .set(true);
    }

    /// Has the driver lose the context, which is then noticed as a driver's loss is. This is
    /// only possible with ANGLE (Windows): `false` elsewhere.
    #[doc(hidden)]
    pub fn lose_by_driver_for_testing(&self) -> bool {
        self.drawn.borrow().surfman_rendering_info.lose_by_driver()
    }
}

impl Drop for DrawnWith {
    fn drop(&mut self) {
        let device = &mut self.surfman_rendering_info.device.borrow_mut();
        let context = &mut self.surfman_rendering_info.context.borrow_mut();
        // The swap chain destroys the surface that is bound to the context.
        make_current_to_destroy(device, context);
        let _ = self.swap_chain.destroy(device, context);
    }
}

impl RenderingContext for SoftwareRenderingContext {
    fn prepare_for_rendering(&self) {
        self.drawn
            .borrow()
            .surfman_rendering_info
            .prepare_for_rendering();
    }

    fn read_to_image(&self, source_rectangle: DeviceIntRect) -> Option<RgbaImage> {
        self.drawn
            .borrow()
            .surfman_rendering_info
            .read_to_image(source_rectangle)
    }

    fn size(&self) -> PhysicalSize<u32> {
        self.size.get()
    }

    fn resize(&self, size: PhysicalSize<u32>) {
        assert!(
            size.width > 0 && size.height > 0,
            "Dimensions must be at least 1x1, got {size:?}",
        );

        if self.size.get() == size {
            return;
        }

        self.size.set(size);

        let drawn = self.drawn.borrow();
        let device = &mut drawn.surfman_rendering_info.device.borrow_mut();
        let context = &mut drawn.surfman_rendering_info.context.borrow_mut();
        let size = Size2D::new(size.width as i32, size.height as i32);
        let _ = drawn.swap_chain.resize(device, context, size);
    }

    #[servo_tracing::instrument(skip_all, name = "SoftwareRenderingContext::present")]
    fn present(&self) {
        let drawn = self.drawn.borrow();
        let device = &mut drawn.surfman_rendering_info.device.borrow_mut();
        let context = &mut drawn.surfman_rendering_info.context.borrow_mut();
        let _ = drawn
            .swap_chain
            .swap_buffers(device, context, PreserveBuffer::No);
    }

    fn make_current(&self) -> Result<(), Error> {
        self.drawn.borrow().surfman_rendering_info.make_current()
    }

    fn gleam_gl_api(&self) -> Rc<dyn gleam::gl::Gl> {
        self.drawn.borrow().surfman_rendering_info.gleam_gl.clone()
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        self.drawn.borrow().surfman_rendering_info.glow_gl.clone()
    }

    fn create_texture(
        &self,
        surface: Surface,
    ) -> Option<(SurfaceTexture, u32, UntypedSize2D<i32>)> {
        let drawn = self.drawn.borrow();
        match &drawn.webgl_copier {
            Some(copier) => copier.create_texture(&drawn.surfman_rendering_info, surface),
            None => drawn.surfman_rendering_info.create_texture(surface),
        }
    }

    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        let drawn = self.drawn.borrow();
        match &drawn.webgl_copier {
            Some(copier) => copier.destroy_texture(&drawn.surfman_rendering_info, surface_texture),
            None => drawn
                .surfman_rendering_info
                .destroy_texture(surface_texture),
        }
    }

    fn connection(&self) -> Option<Connection> {
        self.drawn.borrow().surfman_rendering_info.connection()
    }

    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        self.drawn.borrow().surfman_rendering_info.refresh_driver()
    }

    /// The software adapter where the pages are on the card on Windows: WebGL, which
    /// takes its device from this, does not reach the card's driver.
    fn adapter(&self) -> Option<Adapter> {
        let drawn = self.drawn.borrow();
        match &drawn.webgl_copier {
            Some(copier) => copier.adapter(),
            None => drawn.surfman_rendering_info.adapter(),
        }
    }

    /// On Windows WebGL is on the software adapter, with devices of its own, whatever draws
    /// the pages.
    fn webgl_outlives_renewal(&self) -> bool {
        cfg!(all(windows, feature = "no-wgl"))
    }

    fn is_device_lost(&self) -> bool {
        self.drawn.borrow().surfman_rendering_info.is_device_lost()
    }

    fn make_no_context_current(&self) -> Result<(), Error> {
        self.drawn
            .borrow()
            .surfman_rendering_info
            .make_no_context_current()
    }

    fn adapter_changed(&self) -> bool {
        let wanted = window_adapter::wanted();
        !self.software.get() &&
            wanted.is_some() &&
            self.drawn.borrow().asked != wanted &&
            self.adapter_luid() != wanted
    }

    /// The same kind of device again.
    fn renew(&self) -> Result<(), Error> {
        self.renew_with(self.choose_adapter.get(), self.software.get())
    }

    /// Windows only in effect: Mesa's choice of the card stays with the display, so there is
    /// no such way on Linux.
    fn renew_in_software(&self) -> Result<(), Error> {
        if ON_MESA || self.software.get() {
            return Err(Error::UnsupportedOnThisPlatform);
        }
        self.renew_with(Connection::create_software_adapter, true)?;
        self.choose_adapter.set(Connection::create_software_adapter);
        self.software.set(true);
        Ok(())
    }
}

/// A [`RenderingContext`] that uses the `surfman` library to render to a
/// `raw-window-handle` identified window. `surfman` will attempt to create an
/// OpenGL context and surface for this window. This is a simple implementation
/// of the [`RenderingContext`] trait, but by default it paints to the entire
/// window surface.
///
/// If you would like to paint to only a portion of the window, consider using
/// [`OffscreenRenderingContext`] by calling [`WindowRenderingContext::offscreen_context`].
pub struct WindowRenderingContext {
    /// The inner size of the window in physical pixels which excludes OS decorations.
    size: Cell<PhysicalSize<u32>>,
    surfman_context: SurfmanRenderingContext,
}

impl WindowRenderingContext {
    pub fn new(
        display_handle: DisplayHandle,
        window_handle: WindowHandle,
        size: PhysicalSize<u32>,
    ) -> Result<Self, Error> {
        Self::new_with_optional_refresh_driver(display_handle, window_handle, size, None)
    }

    pub fn new_with_refresh_driver(
        display_handle: DisplayHandle,
        window_handle: WindowHandle,
        size: PhysicalSize<u32>,
        refresh_driver: Rc<dyn RefreshDriver>,
    ) -> Result<Self, Error> {
        Self::new_with_optional_refresh_driver(
            display_handle,
            window_handle,
            size,
            Some(refresh_driver),
        )
    }

    fn new_with_optional_refresh_driver(
        display_handle: DisplayHandle,
        window_handle: WindowHandle,
        size: PhysicalSize<u32>,
        refresh_driver: Option<Rc<dyn RefreshDriver>>,
    ) -> Result<Self, Error> {
        if size.width == 0 || size.height == 0 {
            log::error!(
                "Unable to create WindowRenderingContext with size under 1x1 ({size:?} provided)"
            );
            return Err(Error::Failed);
        }

        let connection = Connection::from_display_handle(display_handle)?;
        let adapter = connection.create_adapter()?;
        let surfman_context = SurfmanRenderingContext::new(&connection, &adapter, refresh_driver)?;

        let native_widget = connection
            .create_native_widget_from_window_handle(
                window_handle,
                Size2D::new(size.width as i32, size.height as i32),
            )
            .expect("Failed to create native widget");

        let surface = surfman_context.create_surface(SurfaceType::Widget { native_widget })?;
        surfman_context.bind_surface(surface)?;
        surfman_context.make_current()?;

        Ok(Self {
            size: Cell::new(size),
            surfman_context,
        })
    }

    pub fn offscreen_context(
        self: &Rc<Self>,
        size: PhysicalSize<u32>,
    ) -> OffscreenRenderingContext {
        OffscreenRenderingContext::new(self.clone(), size)
    }

    /// Stop rendering to the window that was used to create this `WindowRenderingContext`
    /// or last set with [`Self::set_window`].
    ///
    /// TODO: This should be removed once `WebView`s can replace their `RenderingContext`s.
    pub fn take_window(&self) -> Result<(), Error> {
        let device = self.surfman_context.device.borrow_mut();
        let mut context = self.surfman_context.context.borrow_mut();
        let mut surface = device.unbind_surface_from_context(&mut context)?.unwrap();
        device.destroy_surface(&mut context, &mut surface)?;
        Ok(())
    }

    /// Replace the window that this [`WindowRenderingContext`] renders to and give it a new
    /// size.
    ///
    /// TODO: This should be removed once `WebView`s can replace their `RenderingContext`s.
    pub fn set_window(
        &self,
        window_handle: WindowHandle,
        size: PhysicalSize<u32>,
    ) -> Result<(), Error> {
        let device = self.surfman_context.device.borrow_mut();
        let mut context = self.surfman_context.context.borrow_mut();

        let native_widget = device
            .connection()
            .create_native_widget_from_window_handle(
                window_handle,
                Size2D::new(size.width as i32, size.height as i32),
            )
            .expect("Failed to create native widget");

        let surface_access = SurfaceAccess::GPUOnly;
        let surface_type = SurfaceType::Widget { native_widget };
        let surface = device.create_surface(&context, surface_access, surface_type)?;

        device
            .bind_surface_to_context(&mut context, surface)
            .map_err(|(err, mut surface)| {
                let _ = device.destroy_surface(&mut context, &mut surface);
                err
            })?;
        device.make_context_current(&context)?;
        Ok(())
    }

    pub fn surfman_details(&self) -> (RefMut<'_, Device>, RefMut<'_, Context>) {
        (
            self.surfman_context.device.borrow_mut(),
            self.surfman_context.context.borrow_mut(),
        )
    }
}

impl RenderingContext for WindowRenderingContext {
    fn prepare_for_rendering(&self) {
        self.surfman_context.prepare_for_rendering();
    }

    fn read_to_image(&self, source_rectangle: DeviceIntRect) -> Option<RgbaImage> {
        self.surfman_context.read_to_image(source_rectangle)
    }

    fn size(&self) -> PhysicalSize<u32> {
        self.size.get()
    }

    fn resize(&self, size: PhysicalSize<u32>) {
        match self.surfman_context.resize_bound_surface(size) {
            Ok(..) => self.size.set(size),
            Err(error) => warn!("Error resizing surface: {error:?}"),
        }
    }

    #[servo_tracing::instrument(skip_all, name = "WindowRenderingContext::present")]
    fn present(&self) {
        if let Err(error) = self.surfman_context.present_bound_surface() {
            warn!("Error presenting surface: {error:?}");
        }
    }

    fn make_current(&self) -> Result<(), Error> {
        self.surfman_context.make_current()
    }

    fn gleam_gl_api(&self) -> Rc<dyn gleam::gl::Gl> {
        self.surfman_context.gleam_gl.clone()
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        self.surfman_context.glow_gl.clone()
    }

    fn create_texture(
        &self,
        surface: Surface,
    ) -> Option<(SurfaceTexture, u32, UntypedSize2D<i32>)> {
        self.surfman_context.create_texture(surface)
    }

    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        self.surfman_context.destroy_texture(surface_texture)
    }

    fn connection(&self) -> Option<Connection> {
        self.surfman_context.connection()
    }

    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        self.surfman_context.refresh_driver()
    }

    fn adapter(&self) -> Option<Adapter> {
        self.surfman_context.adapter()
    }

    fn is_device_lost(&self) -> bool {
        self.surfman_context.is_device_lost()
    }

    fn make_no_context_current(&self) -> Result<(), Error> {
        self.surfman_context.make_no_context_current()
    }
}

struct Framebuffer {
    gl: Rc<dyn Gl>,
    framebuffer_id: gl::GLuint,
    renderbuffer_id: gl::GLuint,
    texture_id: gl::GLuint,
}

impl Framebuffer {
    fn bind(&self) {
        trace!("Binding FBO {}", self.framebuffer_id);
        self.gl
            .bind_framebuffer(gl::FRAMEBUFFER, self.framebuffer_id)
    }
}

impl Drop for Framebuffer {
    fn drop(&mut self) {
        self.gl.bind_framebuffer(gl::FRAMEBUFFER, 0);
        self.gl.delete_textures(&[self.texture_id]);
        self.gl.delete_renderbuffers(&[self.renderbuffer_id]);
        self.gl.delete_framebuffers(&[self.framebuffer_id]);
    }
}

impl Framebuffer {
    fn new(gl: Rc<dyn Gl>, size: PhysicalSize<u32>) -> Self {
        let framebuffer_ids = gl.gen_framebuffers(1);
        gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer_ids[0]);

        let texture_ids = gl.gen_textures(1);
        gl.bind_texture(gl::TEXTURE_2D, texture_ids[0]);
        gl.tex_image_2d(
            gl::TEXTURE_2D,
            0,
            gl::RGBA as gl::GLint,
            size.width as gl::GLsizei,
            size.height as gl::GLsizei,
            0,
            gl::RGBA,
            gl::UNSIGNED_BYTE,
            None,
        );
        gl.tex_parameter_i(
            gl::TEXTURE_2D,
            gl::TEXTURE_MAG_FILTER,
            gl::NEAREST as gl::GLint,
        );
        gl.tex_parameter_i(
            gl::TEXTURE_2D,
            gl::TEXTURE_MIN_FILTER,
            gl::NEAREST as gl::GLint,
        );

        gl.framebuffer_texture_2d(
            gl::FRAMEBUFFER,
            gl::COLOR_ATTACHMENT0,
            gl::TEXTURE_2D,
            texture_ids[0],
            0,
        );

        gl.bind_texture(gl::TEXTURE_2D, 0);

        let renderbuffer_ids = gl.gen_renderbuffers(1);
        let depth_rb = renderbuffer_ids[0];
        gl.bind_renderbuffer(gl::RENDERBUFFER, depth_rb);
        gl.renderbuffer_storage(
            gl::RENDERBUFFER,
            gl::DEPTH_COMPONENT24,
            size.width as gl::GLsizei,
            size.height as gl::GLsizei,
        );
        gl.framebuffer_renderbuffer(
            gl::FRAMEBUFFER,
            gl::DEPTH_ATTACHMENT,
            gl::RENDERBUFFER,
            depth_rb,
        );

        Self {
            gl,
            framebuffer_id: *framebuffer_ids
                .first()
                .expect("Guaranteed by GL operations"),
            renderbuffer_id: *renderbuffer_ids
                .first()
                .expect("Guaranteed by GL operations"),
            texture_id: *texture_ids.first().expect("Guaranteed by GL operations"),
        }
    }

    fn read_to_image(&self, source_rectangle: DeviceIntRect) -> (Option<RgbaImage>, bool) {
        Self::read_framebuffer_to_image(&self.gl, self.framebuffer_id, source_rectangle)
    }

    fn read_framebuffer_to_image(
        gl: &Rc<dyn Gl>,
        framebuffer_id: u32,
        source_rectangle: DeviceIntRect,
    ) -> (Option<RgbaImage>, bool) {
        gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer_id);

        // For some reason, OSMesa fails to render on the 3rd
        // attempt in headless mode, under some conditions.
        // I think this can only be some kind of synchronization
        // bug in OSMesa, but explicitly un-binding any vertex
        // array here seems to work around that bug.
        // See https://github.com/servo/servo/issues/18606.
        gl.bind_vertex_array(0);

        let mut pixels = gl.read_pixels(
            source_rectangle.min.x,
            source_rectangle.min.y,
            source_rectangle.width(),
            source_rectangle.height(),
            gl::RGBA,
            gl::UNSIGNED_BYTE,
        );
        let gl_error = gl.get_error();
        if gl_error != gl::NO_ERROR {
            warn!("GL error code 0x{gl_error:x} set after read_pixels");
        }

        // flip image vertically (texture is upside down)
        let source_rectangle = source_rectangle.to_usize();
        let stride = source_rectangle.width() * 4;
        let height = source_rectangle.height();
        for y in 0..height / 2 {
            let (top, bottom) = pixels.split_at_mut((height - y - 1) * stride);
            top[y * stride..(y + 1) * stride].swap_with_slice(&mut bottom[..stride]);
        }

        let image = RgbaImage::from_raw(
            source_rectangle.width() as u32,
            source_rectangle.height() as u32,
            pixels,
        );
        // `GL_CONTEXT_LOST`: reading it has cleared it, so the caller has to note it.
        (image, gl_error == 0x0507)
    }
}

pub struct OffscreenRenderingContext {
    parent_context: Rc<WindowRenderingContext>,
    size: Cell<PhysicalSize<u32>>,
    framebuffer: RefCell<Framebuffer>,
}

type RenderToParentCallback = Box<dyn Fn(&glow::Context, Rect<i32>) + Send + Sync>;

impl OffscreenRenderingContext {
    fn new(parent_context: Rc<WindowRenderingContext>, size: PhysicalSize<u32>) -> Self {
        assert!(
            size.width != 0 && size.height != 0,
            "Dimensions must be at least 1x1, got {size:?}",
        );

        let framebuffer = RefCell::new(Framebuffer::new(parent_context.gleam_gl_api(), size));
        Self {
            parent_context,
            size: Cell::new(size),
            framebuffer,
        }
    }

    pub fn parent_context(&self) -> &WindowRenderingContext {
        &self.parent_context
    }

    pub fn render_to_parent_callback(&self) -> Option<RenderToParentCallback> {
        // Don't accept a `None` context for the source framebuffer.
        let front_framebuffer_id =
            NonZeroU32::new(self.framebuffer.borrow().framebuffer_id).map(NativeFramebuffer)?;
        let parent_context_framebuffer_id = self.parent_context.surfman_context.framebuffer();
        let size = self.size.get();
        let size = Size2D::new(size.width as i32, size.height as i32);
        Some(Box::new(move |gl, target_rect| {
            Self::blit_framebuffer(
                gl,
                Rect::new(Point2D::origin(), size.to_i32()),
                front_framebuffer_id,
                target_rect,
                parent_context_framebuffer_id,
            );
        }))
    }

    #[expect(unsafe_code)]
    fn blit_framebuffer(
        gl: &glow::Context,
        source_rect: Rect<i32>,
        source_framebuffer_id: NativeFramebuffer,
        target_rect: Rect<i32>,
        target_framebuffer_id: Option<NativeFramebuffer>,
    ) {
        use glow::HasContext as _;
        unsafe {
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.scissor(
                target_rect.origin.x,
                target_rect.origin.y,
                target_rect.width(),
                target_rect.height(),
            );
            gl.enable(gl::SCISSOR_TEST);
            gl.clear(gl::COLOR_BUFFER_BIT);
            gl.disable(gl::SCISSOR_TEST);

            gl.bind_framebuffer(gl::READ_FRAMEBUFFER, Some(source_framebuffer_id));
            gl.bind_framebuffer(gl::DRAW_FRAMEBUFFER, target_framebuffer_id);

            gl.blit_framebuffer(
                source_rect.origin.x,
                source_rect.origin.y,
                source_rect.origin.x + source_rect.width(),
                source_rect.origin.y + source_rect.height(),
                target_rect.origin.x,
                target_rect.origin.y,
                target_rect.origin.x + target_rect.width(),
                target_rect.origin.y + target_rect.height(),
                gl::COLOR_BUFFER_BIT,
                gl::NEAREST,
            );
            gl.bind_framebuffer(gl::FRAMEBUFFER, target_framebuffer_id);
        }
    }
}

impl RenderingContext for OffscreenRenderingContext {
    fn size(&self) -> PhysicalSize<u32> {
        self.size.get()
    }

    fn resize(&self, new_size: PhysicalSize<u32>) {
        assert!(
            new_size.width != 0 && new_size.height != 0,
            "Dimensions must be at least 1x1, got {new_size:?}",
        );

        let old_size = self.size.get();
        if old_size == new_size {
            return;
        }

        let gl = self.parent_context.gleam_gl_api();
        let new_framebuffer = Framebuffer::new(gl.clone(), new_size);

        let old_framebuffer =
            std::mem::replace(&mut *self.framebuffer.borrow_mut(), new_framebuffer);
        self.size.set(new_size);

        let blit_size = new_size.min(old_size);
        let rect = Rect::new(
            Point2D::origin(),
            Size2D::new(blit_size.width, blit_size.height),
        )
        .to_i32();

        let Some(old_framebuffer_id) =
            NonZeroU32::new(old_framebuffer.framebuffer_id).map(NativeFramebuffer)
        else {
            return;
        };
        let new_framebuffer_id =
            NonZeroU32::new(self.framebuffer.borrow().framebuffer_id).map(NativeFramebuffer);
        Self::blit_framebuffer(
            &self.glow_gl_api(),
            rect,
            old_framebuffer_id,
            rect,
            new_framebuffer_id,
        );
    }

    fn prepare_for_rendering(&self) {
        self.framebuffer.borrow().bind();
    }

    fn present(&self) {}

    fn make_current(&self) -> Result<(), surfman::Error> {
        self.parent_context.make_current()
    }

    fn gleam_gl_api(&self) -> Rc<dyn gleam::gl::Gl> {
        self.parent_context.gleam_gl_api()
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        self.parent_context.glow_gl_api()
    }

    fn create_texture(
        &self,
        surface: Surface,
    ) -> Option<(SurfaceTexture, u32, UntypedSize2D<i32>)> {
        self.parent_context.create_texture(surface)
    }

    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        self.parent_context.destroy_texture(surface_texture)
    }

    fn connection(&self) -> Option<Connection> {
        self.parent_context.connection()
    }

    fn read_to_image(&self, source_rectangle: DeviceIntRect) -> Option<RgbaImage> {
        let (image, lost) = self.framebuffer.borrow().read_to_image(source_rectangle);
        if lost {
            self.parent_context.surfman_context.device_lost.set(true);
        }
        image
    }

    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        self.parent_context().refresh_driver()
    }

    fn adapter(&self) -> Option<Adapter> {
        self.parent_context.adapter()
    }

    fn is_device_lost(&self) -> bool {
        self.parent_context.is_device_lost()
    }

    fn make_no_context_current(&self) -> Result<(), Error> {
        self.parent_context.make_no_context_current()
    }
}

fn print_diagnostics_information_on_context_creation_failure(
    device: &Device,
    desired_api: GLApi,
    desired_version: GLVersion,
) {
    println!("===============================================================");
    println!(
        "Could not create a {desired_api:?} {:?}.{:?} context when starting Servo.",
        desired_version.major, desired_version.minor
    );

    let version = surfman::GLVersion { major: 1, minor: 0 };
    match device
        .create_context_descriptor(&ContextAttributes {
            flags: ContextAttributeFlags::empty(),
            version,
        })
        .and_then(|context_descriptor| device.create_context(&context_descriptor, None))
    {
        Ok(mut context) => {
            #[expect(unsafe_code)]
            let glow_gl = unsafe {
                glow::Context::from_loader_function(|function_name| {
                    device.get_proc_address(&context, function_name)
                })
            };

            println!(
                "It's likely that your version of OpenGL ({:?}.{:?}) is too old.",
                glow_gl.version().major,
                glow_gl.version().minor
            );
            println!("If not, please file a bug at https://github.com/servo/servo/issues.");
            let _ = device.destroy_context(&mut context);
        },
        Err(_) => {
            println!("Could not create any {desired_api:?} context.");
            println!("Ensure that OpenGL is working on your system.");
            println!("If it is, please file a bug at https://github.com/servo/servo/issues.");
        },
    }
    println!("===============================================================\n");
}

#[cfg(test)]
mod test {
    use dpi::PhysicalSize;
    use euclid::{Box2D, Point2D, Size2D};
    use gleam::gl;
    use image::Rgba;
    use surfman::{Connection, ContextAttributeFlags, ContextAttributes, Error, GLApi, GLVersion};
    use webrender_api::units::DeviceIntRect;

    use super::Framebuffer;
    #[cfg(all(windows, feature = "no-wgl"))]
    use super::{SurfaceType, SurfmanRenderingContext};
    use crate::rendering_context::{
        EGL_LISTS_VARIABLE, MESA_EGL_LIST, RenderingContext, SoftwareRenderingContext,
        require_software, software_variables,
    };

    #[test]
    #[expect(unsafe_code)]
    fn test_read_pixels() -> Result<(), Error> {
        let connection = Connection::new()?;
        let adapter = connection.create_software_adapter()?;
        let device = connection.create_device(&adapter)?;
        let context_descriptor = device.create_context_descriptor(&ContextAttributes {
            version: GLVersion::new(3, 0),
            flags: ContextAttributeFlags::empty(),
        })?;
        let mut context = device.create_context(&context_descriptor, None)?;

        let gl = match connection.gl_api() {
            GLApi::GL => unsafe { gl::GlFns::load_with(|s| device.get_proc_address(&context, s)) },
            GLApi::GLES => unsafe {
                gl::GlesFns::load_with(|s| device.get_proc_address(&context, s))
            },
        };

        device.make_context_current(&context)?;

        {
            const SIZE: u32 = 16;
            let framebuffer = Framebuffer::new(gl, PhysicalSize::new(SIZE, SIZE));
            framebuffer.bind();
            framebuffer
                .gl
                .clear_color(12.0 / 255.0, 34.0 / 255.0, 56.0 / 255.0, 78.0 / 255.0);
            framebuffer.gl.clear(gl::COLOR_BUFFER_BIT);

            let rect = Box2D::from_origin_and_size(Point2D::zero(), Size2D::new(SIZE, SIZE));
            let img = framebuffer
                .read_to_image(rect.to_i32())
                .0
                .expect("Should have been able to read back image.");
            assert_eq!(img.width(), SIZE);
            assert_eq!(img.height(), SIZE);

            let expected_pixel: Rgba<u8> = Rgba([12, 34, 56, 78]);
            assert!(img.pixels().all(|&p| p == expected_pixel));
        }

        device.destroy_context(&mut context)?;

        Ok(())
    }

    #[test]
    fn test_minimum_size_error() {
        let result = SoftwareRenderingContext::new(PhysicalSize {
            width: 0,
            height: 1,
        });
        match result {
            Err(surfman::Error::Failed) => (),
            _ => panic!("Expected {:?}", surfman::Error::Failed),
        }
    }

    /// The pixel in the corner after the context was cleared to `red`.
    fn draw(context: &SoftwareRenderingContext, red: f32) -> Rgba<u8> {
        context.make_current().expect("a current context");
        context.prepare_for_rendering();
        let gl = context.gleam_gl_api();
        gl.clear_color(red, 0.0, 0.0, 1.0);
        gl.clear(gl::COLOR_BUFFER_BIT);
        // A framebuffer that the context has lost can still give the right picture.
        assert_eq!(gl.get_error(), gl::NO_ERROR);
        let image = context
            .read_to_image(DeviceIntRect::from_size(Size2D::new(4, 4)))
            .expect("a picture");
        *image.get_pixel(0, 0)
    }

    #[test]
    fn a_lost_context_stays_lost_until_it_is_renewed() {
        let context = SoftwareRenderingContext::new(PhysicalSize::new(8, 8)).expect("a context");
        assert_eq!(draw(&context, 1.0), Rgba([255, 0, 0, 255]));
        context.resize(PhysicalSize::new(16, 16));
        assert!(!context.is_device_lost());

        context.lose_for_testing();
        for _ in 0..2 {
            assert!(matches!(
                context.make_current(),
                Err(surfman::Error::MakeCurrentFailed(
                    surfman::WindowingApiError::ContextLost
                ))
            ));
            assert!(context.is_device_lost());
        }

        context.renew().expect("a new device");
        assert!(!context.is_device_lost());
        assert_eq!(context.size(), PhysicalSize::new(16, 16));
        let whole = context
            .read_to_image(DeviceIntRect::from_size(Size2D::new(16, 16)))
            .expect("a picture");
        assert_eq!(whole.dimensions(), (16, 16));
        assert_eq!(draw(&context, 1.0), Rgba([255, 0, 0, 255]));
    }

    /// A loss that the driver itself brings about, not one that the context is told to claim.
    /// The whole build takes ANGLE on Windows through this feature.
    #[cfg(all(windows, feature = "no-wgl"))]
    #[test]
    fn a_context_that_the_driver_lost_says_so() {
        let context = SoftwareRenderingContext::new(PhysicalSize::new(8, 8)).expect("a context");
        assert_eq!(draw(&context, 1.0), Rgba([255, 0, 0, 255]));
        assert!(!context.is_device_lost());

        assert!(context.lose_by_driver_for_testing());
        // Asked first, with nothing in between: a loss while a frame is drawn is found so.
        assert!(context.is_device_lost());
        assert!(matches!(
            context.make_current(),
            Err(surfman::Error::MakeCurrentFailed(
                surfman::WindowingApiError::ContextLost
            ))
        ));

        context.renew().expect("a new device");
        assert!(!context.is_device_lost());
        assert_eq!(draw(&context, 1.0), Rgba([255, 0, 0, 255]));
    }

    /// Where no loss can be brought about (Mesa), what can be seen is that the driver took
    /// the request: the first context and the renewed one.
    #[cfg(any(target_os = "linux", all(windows, feature = "no-wgl")))]
    #[test]
    #[expect(unsafe_code)]
    fn a_context_is_told_of_a_reset_of_its_device() {
        const RESET_NOTIFICATION_STRATEGY: u32 = 0x8256;
        const LOSE_CONTEXT_ON_RESET: i32 = 0x8252;
        let context = SoftwareRenderingContext::new(PhysicalSize::new(8, 8)).expect("a context");
        for _ in 0..2 {
            assert_eq!(draw(&context, 1.0), Rgba([255, 0, 0, 255]));
            let mut strategy = [0];
            // SAFETY: one integer for a name that has one.
            unsafe {
                context
                    .gleam_gl_api()
                    .get_integer_v(RESET_NOTIFICATION_STRATEGY, &mut strategy)
            };
            assert_eq!(strategy[0], LOSE_CONTEXT_ON_RESET);
            let drawn = context.drawn.borrow();
            assert!(drawn.surfman_rendering_info.reset_status.is_some());
            drop(drawn);
            assert!(!context.is_device_lost());
            context.renew().expect("a new device");
        }
    }

    #[test]
    fn mesa_is_asked_for_software_and_for_its_own_egl_library() {
        let none_set = |_: &str| false;
        assert_eq!(
            software_variables(true, true, none_set),
            [
                ("LIBGL_ALWAYS_SOFTWARE", "1"),
                (EGL_LISTS_VARIABLE, MESA_EGL_LIST),
            ]
        );
        let always = [("LIBGL_ALWAYS_SOFTWARE", "1")];
        assert_eq!(software_variables(true, false, none_set), always);
        assert_eq!(software_variables(true, true, |_| true), always);
        assert!(software_variables(false, true, none_set).is_empty());
    }

    #[test]
    fn a_card_that_answers_instead_of_the_software_renderer_is_refused() {
        for software in [
            "llvmpipe (LLVM 19.1.7, 256 bits)",
            "softpipe",
            "Software Rasterizer",
            "zink Vulkan 1.3(llvmpipe (LLVM 19.1.7, 256 bits) (MESA_LLVMPIPE))",
        ] {
            assert!(require_software(true, software).is_ok(), "{software}");
        }
        for card in [
            "Mesa Intel(R) UHD Graphics 620 (KBL GT2)",
            "AMD Radeon RX 6600 (radeonsi, navi23, LLVM 19.1.7)",
            "NVIDIA GeForce RTX 3060/PCIe/SSE2",
            "zink Vulkan 1.3(NVIDIA GeForce RTX 3060 (NVIDIA_PROPRIETARY))",
            "virgl (llvmpipe)",
            "",
        ] {
            assert!(require_software(true, card).is_err(), "{card}");
        }
        // Windows and macOS ask for the software adapter by name.
        assert!(require_software(false, "ANGLE (Microsoft Basic Render Driver)").is_ok());
    }

    /// WebGL's side of a context on the card: a device from the context's adapter draws into
    /// a surface, which the context then gets as a texture of its own. The runners have no
    /// card, so that the two adapters are then the same kind of device is not seen here.
    #[cfg(all(windows, feature = "no-wgl"))]
    #[test]
    fn a_picture_of_webgl_is_copied_to_the_card() {
        let context = SoftwareRenderingContext::new_with_optional_refresh_driver(
            PhysicalSize::new(8, 8),
            None,
            Connection::create_low_power_adapter,
            false,
        )
        .expect("a context");
        let connection = context.connection().expect("a connection");
        let adapter = context.adapter().expect("an adapter");
        let webgl = SurfmanRenderingContext::new(&connection, &adapter, None).expect("WebGL");
        let surface = webgl
            .create_surface(SurfaceType::Generic {
                size: Size2D::new(4, 2),
            })
            .expect("a surface");
        webgl.bind_surface(surface).expect("bound");
        webgl.make_current().expect("current");
        webgl.prepare_for_rendering();
        let gl = &webgl.gleam_gl;
        gl.clear_color(1.0, 0.0, 0.0, 1.0);
        gl.clear(gl::COLOR_BUFFER_BIT);
        // A green corner, so that a picture upside down is seen.
        gl.enable(gl::SCISSOR_TEST);
        gl.scissor(0, 0, 1, 1);
        gl.clear_color(0.0, 1.0, 0.0, 1.0);
        gl.clear(gl::COLOR_BUFFER_BIT);
        gl.flush();
        let surface = webgl
            .device
            .borrow()
            .unbind_surface_from_context(&mut webgl.context.borrow_mut())
            .expect("unbound")
            .expect("a surface");

        context.make_current().expect("current");
        let gl = context.gleam_gl_api();
        let bound_before = gl.gen_textures(1)[0];
        gl.bind_texture(gl::TEXTURE_2D, bound_before);
        let has_reader = || {
            let drawn = context.drawn.borrow();
            drawn
                .webgl_copier
                .as_ref()
                .map(|c| c.reader.get().is_some())
        };
        assert_eq!(has_reader(), Some(false), "made before there is a picture");
        let (surface_texture, copy, size) = context.create_texture(surface).expect("a texture");
        assert_eq!(has_reader(), Some(true));
        assert_eq!((size.width, size.height), (4, 2));
        assert_eq!(
            context
                .drawn
                .borrow()
                .webgl_copier
                .as_ref()
                .map(|copier| copier.copies.borrow().len()),
            Some(1)
        );

        // The context of the pages is current again, with what it had bound.
        let mut bound = [0];
        // SAFETY: one integer.
        #[expect(unsafe_code)]
        unsafe {
            gl.get_integer_v(gl::TEXTURE_BINDING_2D, &mut bound)
        };
        assert_eq!(bound[0] as u32, bound_before);
        let framebuffer = gl.gen_framebuffers(1)[0];
        gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer);
        gl.framebuffer_texture_2d(
            gl::FRAMEBUFFER,
            gl::COLOR_ATTACHMENT0,
            gl::TEXTURE_2D,
            copy,
            0,
        );
        let pixel = |x, y| gl.read_pixels(x, y, 1, 1, gl::RGBA, gl::UNSIGNED_BYTE);
        assert_eq!(pixel(0, 0), [0, 255, 0, 255]);
        assert_eq!(pixel(3, 1), [255, 0, 0, 255]);
        assert_eq!(gl.get_error(), gl::NO_ERROR);
        gl.delete_framebuffers(&[framebuffer]);

        let mut surface = context
            .destroy_texture(surface_texture)
            .expect("the surface again");
        assert_eq!(gl.is_texture(copy), 0);
        webgl
            .device
            .borrow_mut()
            .destroy_surface(&mut webgl.context.borrow_mut(), &mut surface)
            .expect("destroyed");
    }
}
