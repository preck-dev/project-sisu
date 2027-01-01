//! Connect a window with a renderer.
use crate::core::{Color, Size};
use crate::graphics::color;
use crate::graphics::compositor;
use crate::graphics::error;
use crate::graphics::{self, Shell, Viewport};
use crate::settings::{self, Settings};
use crate::window::size;
use crate::{Engine, Held, Renderer};

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use wgpu::rwh::{HasWindowHandle as _, RawWindowHandle};

static HOLD: OnceLock<fn(&mut Option<Instant>, isize) -> bool> = OnceLock::new();

/// From now on a window's pictures are handed over without waiting for the screen (`Mailbox`),
/// where its surface can do that and `ICED_PRESENT_MODE` says nothing. `hold` is then called
/// before each picture that nothing else makes wait, and keeps the program from showing more of
/// them than the screen does: at `false` the picture is left out, and the program has the window
/// draw again. What it is given is the window's own, empty at first, and the window's handle.
pub fn without_waiting(hold: fn(&mut Option<Instant>, isize) -> bool) {
    let _ = HOLD.set(hold);
}

/// What became of a picture of a window, for a program that measures.
#[derive(Clone, Copy, Debug)]
pub enum Picture {
    /// The function of [`without_waiting`] said to leave it out.
    HeldBack { window: isize },
    /// It was handed to the screen.
    HandedOver {
        window: isize,
        /// Waiting for a buffer of the surface to draw into.
        wait: Duration,
        /// Drawing the window into that buffer.
        draw: Duration,
        /// The call that hands the buffer over.
        hand_over: Duration,
        /// Direct3D 12 only: the swap chain's number of the last picture that the screen has
        /// shown (`GetFrameStatistics`), which is an earlier one as a rule, and the number of
        /// the screen's refresh at which it showed it.
        on_screen: Option<(u32, u32)>,
    },
}

static MEASURE: OnceLock<fn(Picture)> = OnceLock::new();

/// From now on `told` hears what became of each picture.
pub fn measure_pictures(told: fn(Picture)) {
    let _ = MEASURE.set(told);
}

/// The swap chain's numbers of the last picture that the screen has shown and of the refresh
/// that showed it.
#[cfg(windows)]
#[allow(unsafe_code)]
fn last_on_screen(surface: &wgpu::Surface<'_>) -> Option<(u32, u32)> {
    use windows::Win32::Graphics::Dxgi::DXGI_FRAME_STATISTICS;

    // SAFETY: the raw surface is only asked for its swap chain.
    let chain = unsafe { surface.as_hal::<wgpu::hal::api::Dx12>() }?.swap_chain()?;
    let mut statistics = DXGI_FRAME_STATISTICS::default();
    // SAFETY: the swap chain is a counted reference, and only its counts are read. The first
    // call after a change of the swap chain or of the screen is refused.
    unsafe { chain.GetFrameStatistics(&mut statistics) }.ok()?;
    Some((statistics.PresentCount, statistics.PresentRefreshCount))
}

#[cfg(not(windows))]
fn last_on_screen(_surface: &wgpu::Surface<'_>) -> Option<(u32, u32)> {
    None
}

/// The loss of the graphics device, for the program that draws: what it can ask about it and,
/// to try the recovery, bring about.
pub mod loss {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    // How many frames are still to be shown before the device is taken away, plus one. 0: never.
    static COUNTDOWN: AtomicU64 = AtomicU64::new(0);
    static RECOVERED: AtomicBool = AtomicBool::new(false);

    /// Takes the device away after `frames` more frames have been shown, to try the recovery:
    /// after the next frame's work is submitted and before it is shown.
    pub fn lose_after(frames: u64) {
        COUNTDOWN.store(frames + 1, Ordering::Relaxed);
    }

    /// Whether a frame has been shown by a device that replaced a lost one.
    pub fn recovered() -> bool {
        RECOVERED.load(Ordering::Relaxed)
    }

    pub(super) fn due() -> bool {
        COUNTDOWN
            .compare_exchange(1, 0, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }

    pub(super) fn shown(generation: u64) {
        if generation > 0 {
            RECOVERED.store(true, Ordering::Relaxed);
        }
        // Only the window's own thread counts.
        let left = COUNTDOWN.load(Ordering::Relaxed);
        if left > 1 {
            COUNTDOWN.store(left - 1, Ordering::Relaxed);
        }
    }
}

static ADAPTER: Mutex<Option<wgpu::AdapterInfo>> = Mutex::new(None);

/// What the adapter is that the latest device was taken from, for the program that draws.
pub fn adapter_info() -> Option<wgpu::AdapterInfo> {
    ADAPTER.lock().ok()?.clone()
}

static LUID: Mutex<Option<(u32, i32)>> = Mutex::new(None);

/// The LUID of the adapter of the latest device, where Direct3D 12 draws.
pub fn adapter_luid() -> Option<(u32, i32)> {
    *LUID.lock().ok()?
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn luid_of(device: &wgpu::Device) -> Option<(u32, i32)> {
    // SAFETY: the raw device is only asked for its adapter's name.
    unsafe { device.as_hal::<wgpu::hal::api::Dx12>() }.map(|device| {
        let luid = unsafe { device.raw_device().GetAdapterLuid() };
        (luid.LowPart, luid.HighPart)
    })
}

#[cfg(not(windows))]
fn luid_of(_device: &wgpu::Device) -> Option<(u32, i32)> {
    None
}

/// The flags of the window's instance. Not the default, which in a debug build turns on
/// Direct3D 12's debug layer, and that holds for the whole process.
fn instance_flags() -> wgpu::InstanceFlags {
    if cfg!(feature = "strict-assertions") {
        wgpu::InstanceFlags::debugging()
    } else {
        wgpu::InstanceFlags::empty()
    }
}

/// The LUID of the adapter that a window would take now, asked before there is a window: with
/// the same backends and the same power preference, which Direct3D 12 needs no surface for.
/// Without `stand_in`, `None` for an adapter that runs on the processor, which a window
/// does not take either.
pub fn luid_to_be_taken(stand_in: bool) -> Option<(u32, i32)> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::all()),
        flags: instance_flags(),
        ..Default::default()
    });
    futures::executor::block_on(async {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::from_env()
                    .unwrap_or(wgpu::PowerPreference::HighPerformance),
                compatible_surface: None,
                force_fallback_adapter: false,
            })
            .await
            .ok()?;
        let info = adapter.get_info();
        if info.backend != wgpu::Backend::Dx12
            || (!stand_in && info.device_type == wgpu::DeviceType::Cpu)
        {
            return None;
        }
        let (device, _queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: wgpu::Limits::downlevel_defaults(),
                ..Default::default()
            })
            .await
            .ok()?;
        luid_of(&device)
    })
}

/// Takes the device away. Direct3D 12 removes it, as when its driver fails, and `wgpu` is told
/// nothing. Elsewhere `wgpu` destroys it.
fn take_away(device: &wgpu::Device) {
    #[cfg(windows)]
    #[allow(unsafe_code)]
    {
        use windows::Win32::Graphics::Direct3D12::ID3D12Device5;
        use windows::core::Interface;

        // SAFETY: the raw device is not kept or destroyed; it is only asked to remove
        // itself, which Direct3D 12 allows at any time.
        if let Some(raw) = unsafe { device.as_hal::<wgpu::hal::api::Dx12>() }
            && let Ok(raw) = raw.raw_device().cast::<ID3D12Device5>()
        {
            eprintln!("iced_wgpu: Direct3D 12 is told to remove the graphics device");
            // SAFETY: as above.
            unsafe { raw.RemoveDevice() };
            return;
        }
    }

    device.destroy();
}

/// Runs `work`, in which `wgpu` panics where the loss of the device is not an error that it can
/// return: showing a frame, mapping a buffer that could not be made. `None` if it panicked and
/// the device is lost. Any other panic goes on.
pub(crate) fn unless_lost<T>(
    device: &wgpu::Device,
    lost: &AtomicBool,
    work: impl FnOnce() -> T,
) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(done) => Some(done),
        Err(panic) => {
            // wgpu may tell of a loss only when the device is polled, with its work done. A
            // poll of a lost device can panic too.
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let _ = device.poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: None,
                });
            }));

            if lost.load(Ordering::Relaxed) {
                None
            } else {
                resume_unwind(panic)
            }
        }
    }
}

/// A surface, with the device that it belongs to.
pub struct Surface {
    // `None` once the device is lost: the swap chain holds the device.
    raw: Option<wgpu::Surface<'static>>,
    // Which device of the compositor it was made for, counted from 0.
    generation: u64,
    // Not configured yet: it was made while the one that it replaces was still there, and a
    // window can have only one swap chain.
    waiting: bool,
    // How the pictures are handed over, as configured.
    present_mode: wgpu::PresentMode,
    // Kept for `HOLD`.
    held: Option<Instant>,
    // The window, as Windows names it; 0 elsewhere.
    window: isize,
    // The window is larger than the card allows, and its surface takes no smaller pictures:
    // nothing is drawn until it has another size.
    refused: bool,
}

/// A window graphics backend for iced powered by `wgpu`.
pub struct Compositor {
    instance: wgpu::Instance,
    // The adapter and the engine are let go when the device is lost (`release`).
    adapter: Held<wgpu::Adapter>,
    format: wgpu::TextureFormat,
    alpha_mode: wgpu::CompositeAlphaMode,
    engine: Held<Engine>,
    // How many lost devices this one comes after.
    generation: u64,
    settings: Settings,
    shell: Shell,
    // Set by wgpu when the device is lost: a driver that is updated or fails, a card that is
    // taken away.
    lost: Arc<AtomicBool>,
}

/// A compositor error.
#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    /// The surface creation failed.
    #[error("the surface creation failed: {0}")]
    SurfaceCreationFailed(#[from] wgpu::CreateSurfaceError),
    /// The surface is not compatible.
    #[error("the surface is not compatible")]
    IncompatibleSurface,
    /// No adapter was found for the options requested.
    #[error("no adapter was found for the options requested: {0:?}")]
    NoAdapterFound(String),
    /// No device request succeeded.
    #[error("no device request succeeded: {0:?}")]
    RequestDeviceFailed(Vec<(wgpu::Limits, wgpu::RequestDeviceError)>),
    /// The only adapter is the system's stand-in for a graphics card, and `wgpu` was not
    /// asked for by name.
    #[error("the only adapter runs on the processor: {0}")]
    StandInOnly(String),
}

impl From<Error> for graphics::Error {
    fn from(error: Error) -> Self {
        Self::GraphicsAdapterNotFound {
            backend: "wgpu",
            reason: error::Reason::RequestFailed(error.to_string()),
        }
    }
}

impl Compositor {
    /// Requests a new [`Compositor`] with the given [`Settings`].
    ///
    /// Returns `None` if no compatible graphics adapter could be found.
    pub async fn request<W: compositor::Window>(
        settings: Settings,
        compatible_window: Option<W>,
        shell: Shell,
    ) -> Result<Self, Error> {
        Self::request_from(settings, compatible_window, shell, true).await
    }

    /// As [`Compositor::request`]; without `stand_in`, an adapter that runs on the processor is
    /// an error, so that Iced takes its own renderer for the processor, which is faster.
    async fn request_from<W: compositor::Window>(
        settings: Settings,
        compatible_window: Option<W>,
        shell: Shell,
        stand_in: bool,
    ) -> Result<Self, Error> {
        let instance = wgpu::util::new_instance_with_webgpu_detection(
            &wgpu::InstanceDescriptor {
                backends: settings.backends,
                flags: instance_flags(),
                ..Default::default()
            },
        )
        .await;

        log::info!("{settings:#?}");

        #[cfg(not(target_arch = "wasm32"))]
        if log::max_level() >= log::LevelFilter::Info {
            let available_adapters: Vec<_> = instance
                .enumerate_adapters(settings.backends)
                .iter()
                .map(wgpu::Adapter::get_info)
                .collect();
            log::info!("Available adapters: {available_adapters:#?}");
        }

        #[allow(unsafe_code)]
        let compatible_surface = compatible_window
            .and_then(|window| instance.create_surface(window).ok());

        let adapter_options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::from_env()
                .unwrap_or(wgpu::PowerPreference::HighPerformance),
            compatible_surface: compatible_surface.as_ref(),
            force_fallback_adapter: false,
        };

        let adapter =
            instance.request_adapter(&adapter_options).await.map_err(
                |_error| Error::NoAdapterFound(format!("{adapter_options:?}")),
            )?;

        log::info!("Selected: {:#?}", adapter.get_info());

        // The adapter is the last of these only where there is no other: `wgpu` sorts those
        // that run on the processor behind every card.
        let info = adapter.get_info();
        if !stand_in && info.device_type == wgpu::DeviceType::Cpu {
            eprintln!(
                "iced_wgpu: the only adapter is the system's stand-in for a graphics card \
                 ({}); ICED_BACKEND=wgpu draws with it",
                info.name
            );
            return Err(Error::StandInOnly(info.name));
        }

        let (format, alpha_mode) = compatible_surface
            .as_ref()
            .and_then(|surface| {
                let capabilities = surface.get_capabilities(&adapter);

                let formats = capabilities.formats.iter().copied();

                log::info!("Available formats: {formats:#?}");

                let mut formats = formats.filter(|format| {
                    format.required_features() == wgpu::Features::empty()
                });

                let format = if color::GAMMA_CORRECTION {
                    formats.find(wgpu::TextureFormat::is_srgb)
                } else {
                    formats.find(|format| !wgpu::TextureFormat::is_srgb(format))
                };

                let format = format.or_else(|| {
                    log::warn!("No format found!");

                    capabilities.formats.first().copied()
                });

                let alpha_modes = capabilities.alpha_modes;

                log::info!("Available alpha modes: {alpha_modes:#?}");

                let preferred_alpha = if alpha_modes
                    .contains(&wgpu::CompositeAlphaMode::PostMultiplied)
                {
                    wgpu::CompositeAlphaMode::PostMultiplied
                } else if alpha_modes
                    .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
                {
                    wgpu::CompositeAlphaMode::PreMultiplied
                } else {
                    wgpu::CompositeAlphaMode::Auto
                };

                format.zip(Some(preferred_alpha))
            })
            .ok_or(Error::IncompatibleSurface)?;

        log::info!(
            "Selected format: {format:?} with alpha mode: {alpha_mode:?}"
        );

        #[cfg(target_arch = "wasm32")]
        let limits = [wgpu::Limits::downlevel_webgl2_defaults()
            .using_resolution(adapter.limits())];

        #[cfg(not(target_arch = "wasm32"))]
        let limits = size::limits_to_ask(&adapter.limits());

        let limits = limits.into_iter().map(|limits| wgpu::Limits {
            max_bind_groups: 2,
            max_non_sampler_bindings: 2048,
            ..limits
        });

        let mut errors = Vec::new();

        for required_limits in limits {
            let result = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some(
                        "iced_wgpu::window::compositor device descriptor",
                    ),
                    required_features: wgpu::Features::empty(),
                    required_limits: required_limits.clone(),
                    memory_hints: wgpu::MemoryHints::MemoryUsage,
                    trace: wgpu::Trace::Off,
                    experimental_features: wgpu::ExperimentalFeatures::disabled(
                    ),
                })
                .await;

            match result {
                Ok((device, queue)) => {
                    let lost = Arc::new(AtomicBool::new(false));
                    let flag = lost.clone();
                    device.set_device_lost_callback(move |_reason, _message| {
                        flag.store(true, Ordering::Relaxed);
                    });

                    // What a lost device could not make is invalid, and using it is an
                    // error that would end the program. Any other error still does.
                    let flag = lost.clone();
                    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
                        if !flag.load(Ordering::Relaxed) {
                            panic!("wgpu error: {error}\n");
                        }
                    }));

                    if let Ok(mut latest) = LUID.lock() {
                        *latest = luid_of(&device);
                    }

                    let mut engine = Engine::new(
                        &adapter,
                        device,
                        queue,
                        format,
                        settings.antialiasing,
                        shell.clone(),
                    );
                    engine.lost = lost.clone();

                    // Also after a loss: the new adapter replaces the old one.
                    if let Ok(mut latest) = ADAPTER.lock() {
                        *latest = Some(adapter.get_info());
                    }

                    return Ok(Compositor {
                        instance,
                        adapter: Held::new(adapter),
                        format,
                        alpha_mode,
                        engine: Held::new(engine),
                        generation: 0,
                        settings,
                        shell,
                        lost,
                    });
                }
                Err(error) => {
                    errors.push((required_limits, error));
                }
            }
        }

        Err(Error::RequestDeviceFailed(errors))
    }

    fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }

    /// Lets go of all that holds the lost device: Direct3D 12 makes no new device for an
    /// adapter while the removed one is still referenced.
    fn release(&mut self, renderer: &mut Renderer, surface: &mut Surface) {
        surface.raw = None;
        renderer.release();
        self.engine.release();
        self.adapter.release();
    }

    /// Takes a new adapter and device in place of the lost ones. Where none can be had, the
    /// next frame tries again.
    fn start_again<W: compositor::Window>(&mut self, window: W) {
        match futures::executor::block_on(Self::request(
            self.settings,
            Some(window),
            self.shell.clone(),
        )) {
            Ok(mut new) => {
                new.generation = self.generation + 1;
                new.engine.generation = new.generation;
                *self = new;
                eprintln!(
                    "iced_wgpu: the graphics device was lost; a new one draws the window"
                );
            }
            Err(error) => log::error!("No new graphics device: {error}"),
        }
    }
}

/// Creates a [`Compositor`] with the given [`Settings`] and window.
pub async fn new<W: compositor::Window>(
    settings: Settings,
    compatible_window: W,
    shell: Shell,
) -> Result<Compositor, Error> {
    Compositor::request(settings, Some(compatible_window), shell).await
}

/// Presents the given primitives with the given [`Compositor`].
pub fn present(
    renderer: &mut Renderer,
    surface: &mut wgpu::Surface<'static>,
    viewport: &Viewport,
    background_color: Color,
    on_pre_present: impl FnOnce(),
) -> Result<(), compositor::SurfaceError> {
    present_timed(
        renderer,
        surface,
        viewport,
        background_color,
        on_pre_present,
    )
    .map(|_times| ())
}

/// [`present`], with the times of waiting for the buffer, drawing and handing over.
fn present_timed(
    renderer: &mut Renderer,
    surface: &mut wgpu::Surface<'static>,
    viewport: &Viewport,
    background_color: Color,
    on_pre_present: impl FnOnce(),
) -> Result<[Duration; 3], compositor::SurfaceError> {
    let started = Instant::now();
    match surface.get_current_texture() {
        Ok(frame) => {
            let taken = Instant::now();
            let view = &frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());

            let _submission = renderer.present(
                Some(background_color),
                frame.texture.format(),
                view,
                viewport,
            );

            // Present the frame
            on_pre_present();
            let drawn = Instant::now();
            frame.present();

            Ok([taken - started, drawn - taken, drawn.elapsed()])
        }
        Err(error) => match error {
            wgpu::SurfaceError::Timeout => {
                Err(compositor::SurfaceError::Timeout)
            }
            wgpu::SurfaceError::Outdated => {
                Err(compositor::SurfaceError::Outdated)
            }
            wgpu::SurfaceError::Lost => Err(compositor::SurfaceError::Lost),
            wgpu::SurfaceError::OutOfMemory => {
                Err(compositor::SurfaceError::OutOfMemory)
            }
            wgpu::SurfaceError::Other => Err(compositor::SurfaceError::Other),
        },
    }
}

impl graphics::Compositor for Compositor {
    type Renderer = Renderer;
    type Surface = Surface;

    async fn with_backend(
        settings: graphics::Settings,
        _display: impl compositor::Display,
        compatible_window: impl compositor::Window,
        shell: Shell,
        backend: Option<&str>,
    ) -> Result<Self, graphics::Error> {
        match backend {
            None | Some("wgpu") => {
                let mut settings = Settings::from(settings);

                if let Some(backends) = wgpu::Backends::from_env() {
                    settings.backends = backends;
                }

                if let Some(present_mode) = settings::present_mode_from_env() {
                    settings.present_mode = present_mode;
                }

                // Asked for by name, `wgpu` also takes the system's stand-in. After a lost
                // device it does too (`start_again`): the renderer cannot be changed then.
                Ok(Compositor::request_from(
                    settings,
                    Some(compatible_window),
                    shell,
                    backend.is_some(),
                )
                .await?)
            }
            Some(backend) => Err(graphics::Error::GraphicsAdapterNotFound {
                backend: "wgpu",
                reason: error::Reason::DidNotMatch {
                    preferred_backend: backend.to_owned(),
                },
            }),
        }
    }

    fn create_renderer(&self) -> Self::Renderer {
        Renderer::new(
            (*self.engine).clone(),
            self.settings.default_font,
            self.settings.default_text_size,
        )
    }

    fn create_surface<W: compositor::Window>(
        &mut self,
        window: W,
        width: u32,
        height: u32,
    ) -> Self::Surface {
        let window = Arc::new(window);

        // Iced asks for a new surface when `present` says that the old one is lost.
        if self.is_lost() {
            self.start_again(window.clone());
        }

        let handle = match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
            _ => 0,
        };

        let raw = self
            .instance
            .create_surface(window)
            .expect("Create surface");

        // After a loss this may replace a surface that is still there: `present` configures
        // it, when the old one has been dropped.
        let generation = self.generation;
        let mut surface = Surface {
            raw: Some(raw),
            generation,
            waiting: generation > 0 || self.is_lost(),
            present_mode: self.settings.present_mode,
            held: None,
            window: handle,
            refused: false,
        };

        if !surface.waiting && width > 0 && height > 0 {
            self.configure_surface(&mut surface, width, height);
        }

        surface
    }

    fn configure_surface(
        &mut self,
        surface: &mut Self::Surface,
        width: u32,
        height: u32,
    ) {
        // A surface of an earlier device is replaced, not configured.
        if surface.generation != self.generation || self.is_lost() {
            return;
        }

        let Some(raw) = &surface.raw else {
            return;
        };

        surface.waiting = false;
        // A surface without `Mailbox` waits for the screen, as `settings` says. With DirectX 12,
        // which the program sets on Windows, wgpu always offers it, so this reaches every card;
        // `ICED_PRESENT_MODE=vsync` is the way back.
        if HOLD.get().is_some()
            && settings::present_mode_from_env().is_none()
            && self.adapter.get().is_some_and(|adapter| {
                raw.get_capabilities(adapter)
                    .present_modes
                    .contains(&wgpu::PresentMode::Mailbox)
            })
        {
            surface.present_mode = wgpu::PresentMode::Mailbox;
        }
        // The first picture of a surface configured anew is not to be left out: there is none
        // before it.
        surface.held = None;

        // A window that is larger than the card allows is drawn smaller. Direct3D 12 stretches
        // the pictures over the window. Where a surface refuses them, that is no error that
        // ends the program.
        let device = &self.engine.device;
        let window = Size::new(width, height);
        let drawn =
            size::drawn_size(window, device.limits().max_texture_dimension_2d);
        let is_smaller = drawn != window;

        if is_smaller {
            device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
            device.push_error_scope(wgpu::ErrorFilter::Validation);
        }

        raw.configure(
            device,
            &wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: self.format,
                present_mode: surface.present_mode,
                width: drawn.width,
                height: drawn.height,
                alpha_mode: self.alpha_mode,
                view_formats: vec![],
                desired_maximum_frame_latency: 1,
            },
        );

        surface.refused = false;

        if is_smaller {
            // Both are taken back, whatever the first one says.
            let errors = [device.pop_error_scope(), device.pop_error_scope()]
                .map(futures::executor::block_on);

            for error in errors.into_iter().flatten() {
                eprintln!(
                    "iced_wgpu: a window of {width} x {height} pixels is too large for the \
                     graphics card and is not drawn: {error}"
                );
                surface.refused = true;
            }
        }
    }

    fn information(&self) -> compositor::Information {
        let information = self.adapter.get().map(wgpu::Adapter::get_info);

        compositor::Information {
            adapter: information
                .as_ref()
                .map(|information| information.name.clone())
                .unwrap_or_default(),
            backend: information
                .map(|information| format!("{:?}", information.backend))
                .unwrap_or_default(),
        }
    }

    fn present(
        &mut self,
        renderer: &mut Self::Renderer,
        surface: &mut Self::Surface,
        viewport: &Viewport,
        background_color: Color,
        on_pre_present: impl FnOnce(),
    ) -> Result<(), compositor::SurfaceError> {
        // `Lost` makes Iced ask `create_surface` for a new surface.
        if self.is_lost() {
            self.release(renderer, surface);
            return Err(compositor::SurfaceError::Lost);
        }

        if surface.generation != self.generation {
            return Err(compositor::SurfaceError::Lost);
        }

        if surface.waiting {
            let size = viewport.physical_size();
            self.configure_surface(surface, size.width, size.height);
        }

        if surface.refused {
            return Ok(());
        }

        // What was drawn into the renderer of a lost device is gone: draw again.
        if renderer.generation() != Some(self.generation) {
            *renderer = self.create_renderer();
            return Err(compositor::SurfaceError::Outdated);
        }

        if let Some(hold) = HOLD.get()
            && matches!(
                surface.present_mode,
                wgpu::PresentMode::Mailbox | wgpu::PresentMode::Immediate
            )
            && !hold(&mut surface.held, surface.window)
        {
            if let Some(told) = MEASURE.get() {
                told(Picture::HeldBack {
                    window: surface.window,
                });
            }
            return Ok(());
        }

        let Some(raw) = surface.raw.as_mut() else {
            return Err(compositor::SurfaceError::Lost);
        };

        // As `configure_surface` has it.
        let smaller = size::fitted(
            viewport,
            self.engine.device.limits().max_texture_dimension_2d,
        );
        let viewport = smaller.as_ref().unwrap_or(viewport);

        let taken = loss::due().then(|| self.engine.device.clone());

        let result = unless_lost(&self.engine.device, &self.lost, || {
            present_timed(renderer, raw, viewport, background_color, move || {
                if let Some(device) = taken {
                    take_away(&device);
                }

                on_pre_present();
            })
        });

        let lost = match &result {
            // wgpu panicked over a lost device.
            None => true,
            Some(Ok(_)) => false,
            // wgpu may tell of a loss only when the device is polled.
            Some(Err(_)) => {
                let device = &self.engine.device;
                unless_lost(device, &self.lost, || {
                    let _ = device.poll(wgpu::PollType::Poll);
                })
                .is_none()
                    || self.is_lost()
            }
        };

        match result {
            Some(result) if !lost => {
                if result.is_ok() {
                    loss::shown(self.generation);
                }
                if let (Some(told), Ok([wait, draw, hand_over])) = (MEASURE.get(), &result) {
                    let on_screen = last_on_screen(raw);
                    told(Picture::HandedOver {
                        window: surface.window,
                        wait: *wait,
                        draw: *draw,
                        hand_over: *hand_over,
                        on_screen,
                    });
                }

                result.map(|_times| ())
            }
            _ => {
                self.release(renderer, surface);
                Err(compositor::SurfaceError::Lost)
            }
        }
    }

    fn screenshot(
        &mut self,
        renderer: &mut Self::Renderer,
        viewport: &Viewport,
        background_color: Color,
    ) -> Vec<u8> {
        // Reading back from a lost device would panic.
        if self.is_lost() || renderer.generation() != Some(self.generation) {
            let size = viewport.physical_size();
            return vec![0; size.width as usize * size.height as usize * 4];
        }

        renderer.screenshot(viewport, background_color)
    }
}
