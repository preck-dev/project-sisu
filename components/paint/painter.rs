/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::{Cell, LazyCell, RefCell};
use std::collections::hash_map::Entry;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use dpi::PhysicalSize;
use embedder_traits::{
    EventLoopWaker, InputEvent, InputEventAndId, InputEventId, InputEventResult,
    PaintHitTestResult, ScreenshotCaptureError, ScriptBlocks, Scroll, ScrollBarStyle, TouchAction,
    ViewportDetails, WebViewPoint, WebViewRect,
};
use euclid::{Point2D, Rect, Scale, Size2D};
use gleam::gl::RENDERER;
use image::RgbaImage;
use log::{debug, error, info, trace, warn};
use media::WindowGLContext;
use paint_api::display_list::{
    DisplayListDepth, PaintDisplayListInfo, PaintTimingInfo, PaintTimingReport, PropertyUpdate,
    ScrollType, SpatialTreeNodeInfo, property_binding_key,
};
use paint_api::rendering_context::RenderingContext;
use paint_api::viewport_description::ViewportDescription;
use paint_api::{
    DisplayListDataReceiver, ImageUpdate, PipelineExitSource, SendableFrameTree,
    SerializableDisplayListPayload, SerializableImageData, WebRenderExternalImageHandlers,
    WebRenderImageHandlerType, WebViewTrait, check_image_descriptor,
};
use profile_traits::time::{ProfilerCategory, ProfilerChan};
use profile_traits::time_profile;
use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::Epoch;
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_base::generic_channel::{GenericReceiver, GenericSharedMemory};
use servo_base::id::{PainterId, PipelineId, WebViewId};
use servo_base::threadboost::{BoostAffinity, ThreadPriority};
use servo_config::{opts, pref};
use servo_constellation_traits::{EmbedderToConstellationMessage, PaintMetricEvent};
use servo_geometry::DeviceIndependentPixel;
use smallvec::SmallVec;
use style_traits::CSSPixel;
use webrender::{
    MemoryReport, ONE_TIME_USAGE_HINT, RenderApi, RenderBackendHooks, SceneBuilderHooks,
    ShaderPrecacheFlags, Transaction, UploadMethod,
};
use webrender_api::units::{
    DevicePixel, DevicePoint, DeviceVector2D, LayoutPoint, LayoutRect, LayoutSize, LayoutTransform,
    LayoutVector2D, WorldPoint,
};
use webrender_api::{
    self, BuiltDisplayList, BuiltDisplayListDescriptor, ColorF, DirtyRect, DisplayListPayload,
    DocumentId, DynamicProperties, Epoch as WebRenderEpoch, ExternalScrollId, FontInstanceKey,
    FontInstanceOptions, FontInstancePlatformOptions, FontKey, FontVariation, IdNamespace,
    ImageData, ImageDescriptor, ImageKey, NativeFontHandle, PipelineId as WebRenderPipelineId,
    PropertyBinding, PropertyBindingKey, PropertyValue, ReferenceFrameKind, RenderReasons,
    SampledScrollOffset, SpaceAndClipInfo, SpatialId, TransformStyle,
};
use wr_malloc_size_of::MallocSizeOfOps;

use crate::Paint;
use crate::drawing::{DrawingWatch, catch_drawing_panic};
use crate::embedded_pages::EmbeddedPages;
use crate::font_resources::{KnownFonts, SHARED_FONT_NAMESPACE};
use crate::paint::{MOST_LOSSES_WITH_WEBGL, RepaintReason, WebRenderDebugOption, note_loss};
use crate::refresh_driver::{
    AnimationRefreshDriverObserver, BaseRefreshDriver, TimerRefreshDriver,
};
use crate::render_notifier::RenderNotifier;
use crate::resource_record::ResourceRecord;
use crate::screenshot::ScreenshotTaker;
use crate::scroll_bar::{self, BAR_KEYS, BarKeys};
use crate::web_content_animation::WebContentAnimator;
#[cfg(feature = "webgl")]
use crate::webrender_external_images::WebGLExternalImages;
use crate::webview_renderer::{PinchZoomResult, ScrollResult, UnknownWebView, WebViewRenderer};

/// How often a device of the same kind as the lost one is asked for, and how long apart,
/// before the processor is asked to draw the pages.
const RENEWAL_ATTEMPTS: u32 = 3;
const RENEWAL_PAUSE: Duration = Duration::from_secs(1);

/// A loss of the device that has not been answered with a new WebRender or with the end yet.
#[derive(Clone, Copy)]
struct Renewal {
    /// The attempts that have failed.
    failed: u32,
    /// The next one is not made before this.
    not_before: Instant,
    /// Whether there have been too many losses, asked once for each loss.
    too_many_losses: Option<bool>,
}

/// A WebRender instance on the device of a rendering context.
struct WebRenderInstance {
    renderer: webrender::Renderer,
    api: RenderApi,
    document: DocumentId,
}

/// The number of the next WebRender, which its reports carry. No two have the same, so that a
/// report is taken for the right one of the painters of an id.
fn next_generation() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A `WebView` between two painters.
pub(crate) struct TakenWebView {
    pub(crate) renderer: WebViewRenderer,
    display_lists: Vec<(WebRenderPipelineId, WebRenderEpoch, BuiltDisplayList)>,
    embedded_pages: EmbeddedPages,
}

/// Makes the WebRender of the painter `painter_id`, numbered `generation` among all of them
/// ([`next_generation`]).
fn create_webrender(
    paint: &Paint,
    rendering_context: &Rc<dyn RenderingContext>,
    painter_id: PainterId,
    generation: u32,
    drawing: DrawingWatch,
) -> Result<WebRenderInstance, webrender::RendererError> {
    let webrender_gl = rendering_context.gleam_gl_api();

    let id_manager = paint.webrender_external_image_id_manager();
    let mut external_image_handlers = Box::new(WebRenderExternalImageHandlers::new(id_manager));

    // Set WebRender external image handler for WebGL textures.
    #[cfg(feature = "webgl")]
    {
        let image_handler = Box::new(WebGLExternalImages::new(
            paint.webgl_threads(),
            rendering_context.clone(),
            paint.webgl_paint.swap_chains.clone(),
            paint.webgl_paint.busy_webgl_contexts_map.clone(),
        ));
        external_image_handlers.set_handler(image_handler, WebRenderImageHandlerType::WebGl);
    }

    #[cfg(feature = "webgpu")]
    external_image_handlers.set_handler(
        Box::new(webgpu::WebGpuExternalImages::new(paint.webgpu_image_map())),
        WebRenderImageHandlerType::WebGpu,
    );

    WindowGLContext::initialize_image_handler(&mut external_image_handlers);

    rendering_context.prepare_for_rendering();
    let clear_color = servo_config::pref!(shell_background_color_rgba);
    let clear_color = ColorF::new(
        clear_color[0] as f32,
        clear_color[1] as f32,
        clear_color[2] as f32,
        clear_color[3] as f32,
    );

    // Use same texture upload method as Gecko with ANGLE:
    // https://searchfox.org/mozilla-central/source/gfx/webrender_bindings/src/bindings.rs#1215-1219
    let upload_method = if webrender_gl.get_string(RENDERER).starts_with("ANGLE") {
        UploadMethod::Immediate
    } else {
        UploadMethod::PixelBuffer(ONE_TIME_USAGE_HINT)
    };
    let worker_threads = std::thread::available_parallelism()
        .map(|i| i.get())
        .unwrap_or(pref!(thread_pool_fallback_workers) as usize)
        .min(pref!(thread_pool_webrender_workers_max).max(1) as usize);
    let workers = Some(Arc::new(
        rayon::ThreadPoolBuilder::new()
            .num_threads(worker_threads)
            .thread_name(|idx| format!("WRWorker#{}", idx))
            .start_handler(|_| {
                servo_base::threadboost::boost_thread(
                    ThreadPriority::Elevated,
                    BoostAffinity::Boost,
                )
            })
            .build()
            .expect("Unable to initialize WebRender worker pool."),
    ));

    let (mut webrender_renderer, webrender_api_sender) = webrender::create_webrender_instance(
        webrender_gl.clone(),
        Box::new(RenderNotifier::new(
            painter_id,
            generation,
            paint.paint_proxy.clone(),
            drawing.clone(),
        )),
        webrender::WebRenderOptions {
            // We force the use of optimized shaders here because rendering is broken
            // on Android emulators with unoptimized shaders. This is due to a known
            // issue in the emulator's OpenGL emulation layer.
            // See: https://github.com/servo/servo/issues/31726
            use_optimized_shaders: true,
            resource_override_path: opts::get().shaders_path.clone(),
            debug_flags: webrender::DebugFlags::empty(),
            precache_flags: if pref!(gfx_precache_shaders) {
                ShaderPrecacheFlags::FULL_COMPILE
            } else {
                ShaderPrecacheFlags::empty()
            },
            enable_aa: pref!(gfx_text_antialiasing_enabled),
            enable_subpixel_aa: pref!(gfx_subpixel_text_antialiasing_enabled),
            allow_texture_swizzling: pref!(gfx_texture_swizzling_enabled),
            enable_dithering: true,
            // With the processor each pass over a blurred backdrop at full size costs
            // milliseconds. With a card the ordinary picture is kept.
            reduced_backdrop_blur: draws_on_processor(&webrender_gl.get_string(RENDERER)),
            clear_color,
            upload_method,
            workers,
            size_of_op: Some(servo_allocator::usable_size),
            // This ensures that we can use the `PainterId` as the `IdNamespace`, which allows mapping
            // from `FontKey`, `FontInstanceKey`, and `ImageKey` back to `PainterId`.
            namespace_alloc_by_client: true,
            render_backend_hooks: Some(Box::new(BoostWebRenderThread)),
            scene_builder_hooks: Some(Box::new(SceneBuilderThreadHooks(drawing))),
            shared_font_namespace: Some(SHARED_FONT_NAMESPACE),
            ..Default::default()
        },
        None,
    )?;

    webrender_renderer.set_external_image_handler(external_image_handlers);

    let webrender_api = webrender_api_sender.create_api_by_client(painter_id.into());
    let webrender_document = webrender_api.add_document(rendering_context.size2d().to_i32());

    Ok(WebRenderInstance {
        renderer: webrender_renderer,
        api: webrender_api,
        document: webrender_document,
    })
}

/// Whether OpenGL's name of what draws is one of a renderer that runs on the processor.
fn draws_on_processor(renderer: &str) -> bool {
    let renderer = renderer.to_ascii_lowercase();
    [
        "llvmpipe",
        "softpipe",
        "swiftshader",
        "swrast",
        "software rasterizer",
        "basic render",
    ]
    .iter()
    .any(|name| renderer.contains(name))
}

#[cfg(test)]
mod tests {
    use super::draws_on_processor;

    #[test]
    fn the_processor_is_known_by_the_name_of_its_renderer() {
        assert!(draws_on_processor("llvmpipe (LLVM 19.1.7, 256 bits)"));
        assert!(draws_on_processor(
            "ANGLE (Microsoft, Microsoft Basic Render Driver Direct3D11 vs_5_0 ps_5_0)"
        ));
        assert!(!draws_on_processor(
            "ANGLE (NVIDIA, NVIDIA GeForce GTX 1070 Direct3D11 vs_5_0 ps_5_0)"
        ));
        assert!(!draws_on_processor("Mesa Intel(R) UHD Graphics 620"));
    }
}

/// A [`Painter`] is responsible for all of the painting to a particular [`RenderingContext`].
/// This holds all of the WebRender specific data structures and state necessary for painting
/// and handling events that happen to `WebView`s that use a particular [`RenderingContext`].
/// Notable is that a [`Painter`] might be responsible for painting more than a single
/// [`WebView`] as long as they share the same [`RenderingContext`].
///
/// Each [`Painter`] also has its own [`RefreshDriver`] as well, which may be shared with
/// other [`Painter`]s. It's up to the embedder to decide which [`RefreshDriver`]s are associated
/// with a particular [`RenderingContext`].
pub(crate) struct Painter {
    /// The [`RenderingContext`] instance that webrender targets, which is the viewport.
    pub(crate) rendering_context: Rc<dyn RenderingContext>,

    /// The ID of this painter.
    pub(crate) painter_id: PainterId,

    /// Our [`WebViewRenderer`]s, one for every `WebView`.
    pub(crate) webview_renderers: FxHashMap<WebViewId, WebViewRenderer>,

    /// Tracks whether or not the view needs to be repainted.
    pub(crate) needs_repaint: Cell<RepaintReason>,

    /// Whether `UpdateProperties` brought values that the next frame has yet to get.
    new_values_waiting: bool,

    /// The number of frames pending to receive from WebRender.
    pub(crate) pending_frames: Cell<usize>,

    /// The [`BaseRefreshDriver`] which manages the painting of `WebView`s during animations.
    refresh_driver: Rc<BaseRefreshDriver>,

    /// A [`RefreshDriverObserver`] for WebView content animations.
    animation_refresh_driver_observer: Rc<AnimationRefreshDriverObserver>,

    /// The WebRender [`RenderApi`] interface used to communicate with WebRender.
    pub(crate) webrender_api: RenderApi,

    /// The active webrender document.
    pub(crate) webrender_document: DocumentId,

    /// The webrender renderer.
    pub(crate) webrender_renderer: Option<webrender::Renderer>,

    /// The GL bindings for webrender
    webrender_gl: Rc<dyn gleam::gl::Gl>,

    /// The last position in the rendered view that the mouse moved over. This becomes `None`
    /// when the mouse leaves the rendered view.
    pub(crate) last_mouse_move_position: Option<DevicePoint>,

    /// A [`ScreenshotTaker`] responsible for handling all screenshot requests.
    pub(crate) screenshot_taker: ScreenshotTaker,

    /// A [`FrameRequestDelayer`] which is used to wait for canvas image updates to
    /// arrive before requesting a new frame, as these happen asynchronously with
    /// `ScriptThread` display list construction.
    pub(crate) frame_delayer: FrameDelayer,

    /// Wakes the event loop when a frame may have waited [`CANVAS_IMAGE_WAIT`] for its canvas
    /// images.
    canvas_image_timer: CanvasImageTimer,
    /// Wakes the event loop when input has waited for script for too long.
    script_wait_timer: ScriptWaitTimer,

    /// The channel on which messages can be sent to the constellation.
    embedder_to_constellation_sender: Sender<EmbedderToConstellationMessage>,

    /// A cache that stores data for all animating images uploaded to WebRender. This is used
    /// for animated images, which only need to update their offset in the data.
    animation_image_cache: FxHashMap<ImageKey, Arc<Vec<u8>>>,

    /// A [`WebContentAnimator`] used to manage web content-derived animations. Currently this only
    /// manages blinking caret animations.
    web_content_animator: WebContentAnimator,

    /// A counter used to generate new property binding keys for [`WebView`]s.
    property_binding_key_counter: Cell<u64>,

    /// What the system wishes of the scroll bars; [`crate::Paint`] sets it.
    scroll_bar_style: Rc<Cell<ScrollBarStyle>>,

    /// Which page embeds which, in the display lists that WebRender holds.
    embedded_pages: EmbeddedPages,

    /// The fonts that this painter's WebRender instance has been given.
    fonts: KnownFonts,

    /// Whether the threads of WebRender still draw. Once they do not, this painter makes no
    /// call into WebRender any more.
    pub(crate) drawing: DrawingWatch,

    /// Drawing has ended because the graphics device is lost.
    device_lost: Cell<bool>,

    /// The loss that is being answered.
    renewal: Cell<Option<Renewal>>,

    /// When the device that this painter draws with was taken.
    device_since: Instant,

    /// Which of all WebRenders this painter's is ([`next_generation`]). Its reports carry the
    /// number.
    pub(crate) webrender_generation: u32,

    /// The number of the last image key. It goes on over a renewal of WebRender, so that no
    /// key is given out twice; WebRender's own count would start again.
    last_image_key: Rc<Cell<u32>>,

    /// The images and display lists that WebRender holds, for a new one (#1416).
    record: ResourceRecord,

    /// Whether the end of drawing has been acted on.
    drawing_end_noticed: bool,
}

impl Drop for Painter {
    fn drop(&mut self) {
        self.take_down_webrender();
    }
}

impl Painter {
    pub(crate) fn new(rendering_context: Rc<dyn RenderingContext>, paint: &Paint) -> Self {
        Self::with_id(rendering_context, paint, PainterId::next())
    }

    /// A further painter of the same [`PainterId`] as this one, on another rendering context,
    /// for a `WebView` that moves there ([`crate::Paint::move_webview`]). The id is in the
    /// `WebView`'s own id and in every font and image key of its pages, which stay as they are,
    /// so this painter is given the fonts and images of this one. What is added or removed
    /// later is given to both. Display lists go with their `WebView`.
    pub(crate) fn sibling(
        &self,
        rendering_context: Rc<dyn RenderingContext>,
        paint: &Paint,
    ) -> Self {
        let mut sibling = Self::with_id(rendering_context, paint, self.painter_id);
        sibling.fonts = self.fonts.clone();
        sibling.record = self.record.without_display_lists();
        sibling.last_image_key = self.last_image_key.clone();
        sibling.animation_image_cache = self.animation_image_cache.clone();
        sibling.frame_delayer = self.frame_delayer.sibling();
        sibling.replay_resources();
        sibling
    }

    fn with_id(
        rendering_context: Rc<dyn RenderingContext>,
        paint: &Paint,
        painter_id: PainterId,
    ) -> Self {
        let webrender_gl = rendering_context.gleam_gl_api();

        // Make sure the gl context is made current.
        if let Err(err) = rendering_context.make_current() {
            warn!("Failed to make the rendering context current: {:?}", err);
        }
        debug_assert_eq!(webrender_gl.get_error(), gleam::gl::NO_ERROR,);

        let embedder_to_constellation_sender = paint.embedder_to_constellation_sender.clone();
        let timer_refresh_driver = LazyCell::default();
        let refresh_driver = Rc::new(BaseRefreshDriver::new(
            paint.event_loop_waker.clone_box(),
            rendering_context.refresh_driver(),
            &timer_refresh_driver,
        ));
        let animation_refresh_driver_observer = Rc::new(AnimationRefreshDriverObserver::new(
            embedder_to_constellation_sender.clone(),
        ));

        let generation = next_generation();
        let drawing = DrawingWatch::new(paint.event_loop_waker.clone_box());
        let WebRenderInstance {
            renderer: webrender_renderer,
            api: webrender_api,
            document: webrender_document,
        } = create_webrender(
            paint,
            &rendering_context,
            painter_id,
            generation,
            drawing.clone(),
        )
        .expect("Unable to initialize WebRender.");

        let gl_renderer = webrender_gl.get_string(gleam::gl::RENDERER);
        let gl_version = webrender_gl.get_string(gleam::gl::VERSION);
        info!("Running on {gl_renderer} with OpenGL version {gl_version}");

        let painter = Painter {
            painter_id,
            embedder_to_constellation_sender,
            webview_renderers: Default::default(),
            rendering_context,
            needs_repaint: Cell::default(),
            new_values_waiting: false,
            pending_frames: Default::default(),
            screenshot_taker: ScreenshotTaker::new(paint.pending_callbacks.clone()),
            refresh_driver,
            animation_refresh_driver_observer,
            webrender_renderer: Some(webrender_renderer),
            webrender_api,
            webrender_document,
            webrender_gl,
            last_mouse_move_position: None,
            frame_delayer: FrameDelayer::new(opts::get().multiprocess),
            script_wait_timer: ScriptWaitTimer {
                event_loop_waker: paint.event_loop_waker.clone_box(),
                timer_refresh_driver: (*timer_refresh_driver).clone(),
            },
            canvas_image_timer: CanvasImageTimer {
                event_loop_waker: paint.event_loop_waker.clone_box(),
                timer_refresh_driver: (*timer_refresh_driver).clone(),
                scheduled: Default::default(),
            },
            fonts: Default::default(),
            drawing,
            device_lost: Cell::default(),
            renewal: Cell::default(),
            device_since: Instant::now(),
            webrender_generation: generation,
            last_image_key: Rc::default(),
            record: Default::default(),
            drawing_end_noticed: false,
            animation_image_cache: FxHashMap::default(),
            web_content_animator: WebContentAnimator::new(
                paint.event_loop_waker.clone_box(),
                (*timer_refresh_driver).clone(),
            ),
            property_binding_key_counter: Default::default(),
            scroll_bar_style: paint.scroll_bar_style.clone(),
            embedded_pages: Default::default(),
        };
        painter.assert_gl_framebuffer_complete();
        painter.clear_background();
        painter
    }

    fn generate_property_binding_key<T>(&self) -> PropertyBindingKey<T> {
        let value = self.property_binding_key_counter.get();
        self.property_binding_key_counter
            .update(|counter| counter + 1);
        PropertyBindingKey::<T>::new(value)
    }

    /// Keep a block of binding numbers free for the scroll bars of a `WebView`.
    fn generate_bar_keys(&self) -> BarKeys {
        let first = self.property_binding_key_counter.get();
        self.property_binding_key_counter
            .update(|counter| counter + BAR_KEYS);
        BarKeys(first)
    }

    /// Whether the display list of `Paint` has a scroll bar, whose place then goes with
    /// every transaction that moves a page.
    fn has_scroll_bars(&self) -> bool {
        self.webview_renderers
            .values()
            .any(|webview_renderer| webview_renderer.drawn_bars.get().is_some())
    }

    /// Whether a page has other bars than the display list of `Paint`: they are new, gone,
    /// or of another length, and only then the list is made again.
    fn scroll_bars_are_outdated(&self) -> bool {
        self.webview_renderers.values().any(|webview_renderer| {
            !webview_renderer.hidden() &&
                webview_renderer.page_bars() != webview_renderer.drawn_bars.get()
        })
    }

    /// Only colours of the bars change with the style, so no scene is built.
    pub(crate) fn scroll_bar_style_changed(&mut self) {
        if !self.has_scroll_bars() {
            return;
        }
        let mut transaction = Transaction::new();
        self.add_dynamic_properties_to_transaction(&mut transaction);
        self.generate_frame(&mut transaction, RenderReasons::ANIMATED_PROPERTY);
        self.send_transaction(transaction);
    }

    pub(crate) fn set_shift_held(&mut self, webview_id: WebViewId, held: bool) {
        if let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) {
            webview_renderer.bar_pointer.shift = held;
        }
    }

    pub(crate) fn set_fullscreen(&mut self, webview_id: WebViewId, fullscreen: bool) {
        let changed = self
            .webview_renderer_mut(webview_id)
            .is_some_and(|webview_renderer| webview_renderer.set_fullscreen(fullscreen));
        if changed && self.scroll_bars_are_outdated() {
            self.send_root_pipeline_display_list();
            self.set_needs_repaint(RepaintReason::Resize);
        }
    }

    pub(crate) fn perform_updates(&mut self) {
        let now = Instant::now();
        for webview_renderer in self.webview_renderers.values_mut() {
            webview_renderer.stop_waiting_for_script(now, &self.needs_repaint);
        }

        let mut need_zoom = false;
        let mut bars_changed = false;
        let script_wait_timer = &self.script_wait_timer;
        let scroll_offset_updates: Vec<_> = self
            .webview_renderers
            .values_mut()
            .flat_map(|webview_renderer| {
                let (zoom, scroll_results) = webview_renderer
                    .process_pending_scroll_and_pinch_zoom_events(&self.webrender_api);
                // A step of a wheel may have begun to wait for a layout.
                if let Some(wait) = webview_renderer.take_new_script_wait() {
                    script_wait_timer.schedule(wait);
                }
                need_zoom = need_zoom || (zoom == PinchZoomResult::DidPinchZoom);
                // A press on the track of a scroll bar, which goes on while it is held.
                let (zoom, paged, wait) = webview_renderer.follow_scroll_bar_track(now);
                need_zoom = need_zoom || (zoom == PinchZoomResult::DidPinchZoom);
                if let Some(wait) = wait {
                    script_wait_timer.schedule(wait);
                }
                // A held thumb of a scroll bar comes last, on top of what else moved.
                let (zoom, dragged) = webview_renderer.follow_scroll_bar_drag();
                need_zoom = need_zoom || (zoom == PinchZoomResult::DidPinchZoom);
                bars_changed |= webview_renderer.bar_pointer.take_changed();
                scroll_results.into_iter().chain(paged).chain(dragged)
            })
            .collect();

        let dynamic_properties_updated =
            self.web_content_animator.update(&self.webview_renderers) || need_zoom || bars_changed;
        self.maybe_send_scroll_and_dynamic_property_updates_transaction(
            dynamic_properties_updated,
            scroll_offset_updates,
        );

        self.stop_waiting_for_late_canvas_images();
    }

    /// Draw the frame that waits for canvas images without them, if it has waited for
    /// [`CANVAS_IMAGE_WAIT`]. Otherwise make sure that this is looked at again by then. With every
    /// page in this process there is no limit, and this does nothing.
    fn stop_waiting_for_late_canvas_images(&mut self) {
        let now = Instant::now();
        if self.frame_delayer.give_up_on_late_images(now) {
            warn!("Drawing a frame without its canvas images: none in {CANVAS_IMAGE_WAIT:?}");
            self.generate_frame_for_script();
        } else if let Some(deadline) = self.frame_delayer.deadline() {
            self.canvas_image_timer.schedule(deadline - now);
        }
    }

    /// Whether the graphics device is lost, by what making the context current said or by
    /// `error`, the answer of `glGetError`. If it is, drawing has ended (#1416). Ask before
    /// anything is asserted of the answer: reading it clears it.
    pub(crate) fn device_is_lost(&self, error: gleam::gl::GLenum) -> bool {
        if !is_loss(error) && !self.rendering_context.is_device_lost() {
            return false;
        }
        if !self.device_lost.replace(true) {
            self.renewal.set(Some(Renewal {
                failed: 0,
                not_before: Instant::now(),
                too_many_losses: None,
            }));
        }
        self.drawing.end();
        true
    }

    /// A key for a new image, one that this painter has not given out before.
    pub(crate) fn generate_image_key(&self) -> ImageKey {
        let number = self.last_image_key.get() + 1;
        self.last_image_key.set(number);
        ImageKey::new(self.webrender_api.get_namespace_id(), number)
    }

    /// Whether a lost device is still to be replaced. There is no WebRender to call then.
    pub(crate) fn is_renewing(&self) -> bool {
        self.renewal.get().is_some()
    }

    /// Makes the next attempt to replace the lost device of a rendering context, if one is due:
    /// up to [`RENEWAL_ATTEMPTS`] with a device of the same kind, then, or at once after too
    /// many `losses`, one that draws on the processor. If that fails too, drawing stays ended.
    /// Says whether the processor has just taken over.
    ///
    /// `painters` are all that draw into that context. A loss that one of them has noticed is
    /// theirs together: it is counted once, and so are the attempts and the pauses.
    pub(crate) fn go_on_with_renewal(
        painters: &[Rc<RefCell<Painter>>],
        paint: &Paint,
        losses: &mut Vec<Instant>,
    ) -> bool {
        // The record that has got furthest: the others have only just noticed the loss.
        let Some(mut renewal) = painters
            .iter()
            .filter_map(|painter| painter.borrow().renewal.get())
            .max_by_key(|renewal| (renewal.failed, renewal.too_many_losses.is_some()))
        else {
            return false;
        };
        let wait = |renewal: Option<Renewal>| {
            for painter in painters {
                painter.borrow().await_renewal(renewal);
            }
        };
        wait(Some(renewal));
        let now = Instant::now();
        if now < renewal.not_before {
            return false;
        }
        if !painters
            .iter()
            .all(|painter| painter.borrow().may_renew(paint))
        {
            wait(None);
            return false;
        }

        let device_since = painters
            .iter()
            .map(|painter| painter.borrow().device_since)
            .min()
            .unwrap_or(now);
        let too_many = *renewal.too_many_losses.get_or_insert_with(|| {
            let too_many = note_loss(losses, device_since, now);
            // Before the renewal, which tells the pages that their contexts are lost.
            let webgl_is_lost = !painters[0]
                .borrow()
                .rendering_context
                .webgl_outlives_renewal();
            if webgl_is_lost && losses.len() > MOST_LOSSES_WITH_WEBGL {
                paint.end_new_webgl_contexts();
            }
            too_many
        });
        let by_processor = too_many || renewal.failed >= RENEWAL_ATTEMPTS;
        let Err(why) = Self::renew(painters, paint, by_processor) else {
            return by_processor;
        };
        warn!("{why}");
        if by_processor {
            wait(None);
            return false;
        }
        renewal.failed += 1;
        renewal.not_before = Instant::now() + RENEWAL_PAUSE;
        wait(Some(renewal));
        // Nothing else may happen in the meantime.
        let waker = paint.event_loop_waker.clone_box();
        std::thread::spawn(move || {
            std::thread::sleep(RENEWAL_PAUSE);
            waker.wake();
        });
        false
    }

    /// Ends drawing for a lost device, until it is replaced as `renewal` says, or for good.
    fn await_renewal(&self, renewal: Option<Renewal>) {
        self.renewal.set(renewal);
        self.device_lost.set(true);
        self.drawing.end();
    }

    /// Stops the threads of WebRender and frees what its renderer holds, without touching the
    /// objects of any other context.
    fn take_down_webrender(&mut self) {
        // Already done, by a renewal that could not finish.
        let Some(renderer) = self.webrender_renderer.take() else {
            return;
        };

        // A context that is lost cannot be made current, and another one may be: that of
        // another window, or this one's new one. With none current, nothing is deleted.
        let may_delete = match self.rendering_context.make_current() {
            Ok(()) => true,
            Err(error) => {
                warn!("Failed to make the rendering context current: {error:?}");
                self.rendering_context.make_no_context_current().is_ok()
            },
        };

        // With a thread gone, the shutdown would wait for an answer that does not come.
        if !self.drawing.has_lost_a_thread() {
            let _ = catch_drawing_panic(|| {
                self.webrender_api.stop_render_backend();
                self.webrender_api.shut_down(true);
            });
        }

        if may_delete {
            // It may panic on a lost device.
            let _ = catch_drawing_panic(|| renderer.deinit());
        } else {
            // Dropping it without `deinit` asserts, and `deinit` could delete another
            // context's objects.
            std::mem::forget(renderer);
        }
    }

    /// Whether the window shows a picture that a new device would not have, and that may not be
    /// done without.
    fn would_leave_images_behind(&self, paint: &Paint, without_webgl: bool) -> bool {
        self.record
            .has_images_left_behind(&paint.webrender_external_image_id_manager(), without_webgl)
    }

    /// The window has gone to another graphics adapter: draws on that one from now on (#1763),
    /// by the way of a lost device, but one that does not count towards the processor. A page
    /// that draws with GL that could not be taken along stays where it is, and so then does
    /// every other painter of its context. `painters` are all that draw into that context.
    pub(crate) fn follow_adapter(painters: &[Rc<RefCell<Painter>>], paint: &Paint) {
        let can_follow = painters.iter().all(|painter| {
            let painter = painter.borrow();
            !painter.drawing.has_ended() &&
                painter.rendering_context.adapter_changed() &&
                // The device is not lost: no page is to lose a context for the move.
                !painter.would_leave_images_behind(
                    paint,
                    painter.rendering_context.webgl_outlives_renewal(),
                )
        });
        if !can_follow {
            return;
        }
        let renewal = Some(Renewal {
            failed: 0,
            not_before: Instant::now(),
            too_many_losses: Some(false),
        });
        for painter in painters {
            painter.borrow().await_renewal(renewal);
        }
    }

    /// Whether the device can be replaced without leaving anything of this painter behind.
    fn may_renew(&self, paint: &Paint) -> bool {
        // Video that is drawn with GL would be left on the old device. The pages of WebGL contexts
        // that are on it are told that they are lost.
        if self.would_leave_images_behind(paint, true) {
            warn!("{}: not renewed, a page draws with GL", self.painter_id);
            return false;
        }
        true
    }

    /// Makes the context of `painters` and the WebRender of each of them anew, and gives each
    /// all that its old one held. A driver that has just lost a device may fail, or panic, at
    /// any step of this.
    fn renew(
        painters: &[Rc<RefCell<Painter>>],
        paint: &Paint,
        by_processor: bool,
    ) -> Result<(), String> {
        // All of them, before the context that they draw into goes.
        for painter in painters {
            painter.borrow_mut().take_down_webrender();
        }
        let context = painters[0].borrow().rendering_context.clone();
        catch_drawing_panic(|| {
            if by_processor {
                context.renew_in_software()
            } else {
                context.renew()
            }
        })
        .map_err(|()| "the driver failed to give a new graphics device".to_string())?
        .map_err(|error| format!("no new graphics device: {error:?}"))?;
        for painter in painters {
            let mut painter = painter.borrow_mut();
            painter
                .rebuild_webrender(paint)
                .map_err(|why| format!("{}: {why}", painter.painter_id))?;
        }
        Ok(())
    }

    /// The second half of [`Self::renew`], on the new device.
    fn rebuild_webrender(&mut self, paint: &Paint) -> Result<(), String> {
        if !paint.replace_surfman_details(self.painter_id, &self.rendering_context) {
            warn!("{}: WebGL will be unavailable", self.painter_id);
        }

        let generation = next_generation();
        let drawing = DrawingWatch::new(paint.event_loop_waker.clone_box());
        let instance = catch_drawing_panic(|| {
            create_webrender(
                paint,
                &self.rendering_context,
                self.painter_id,
                generation,
                drawing.clone(),
            )
        })
        .map_err(|()| "making a new WebRender panicked".to_string())?
        .map_err(|error| format!("no new WebRender: {error:?}"))?;
        self.webrender_gl = self.rendering_context.gleam_gl_api();
        self.webrender_renderer = Some(instance.renderer);
        self.webrender_api = instance.api;
        self.webrender_document = instance.document;
        self.webrender_generation = generation;
        self.drawing = drawing;
        self.renewal.set(None);
        self.device_lost.set(false);
        self.device_since = Instant::now();
        self.drawing_end_noticed = false;
        // The frames of the old WebRender that had not been reported never will be.
        self.pending_frames.set(0);
        self.needs_repaint.set(RepaintReason::empty());
        for webview_renderer in self.webview_renderers.values_mut() {
            webview_renderer.set_webrender(self.webrender_document, self.drawing.clone());
        }
        self.clear_background();
        // Lost again already. The caller writes this attempt over the loss just noted.
        if self.device_lost.get() {
            return Err("the new graphics device is lost already".to_string());
        }

        self.replay_resources();
        self.send_root_pipeline_display_list();
        Ok(())
    }

    /// Gives WebRender the fonts and images that this painter holds.
    fn replay_resources(&mut self) {
        for transaction in self.fonts.replay() {
            self.send_transaction(transaction);
        }
        self.send_transaction(self.record.replay());
    }

    /// Returns whether the device is lost, which is not a GL error to assert on.
    #[track_caller]
    fn check_gl_error(&self) -> bool {
        let error = self.webrender_gl.get_error();
        if self.device_is_lost(error) {
            return true;
        }
        debug_assert_eq!(error, gleam::gl::NO_ERROR);
        false
    }

    #[track_caller]
    fn assert_gl_framebuffer_complete(&self) {
        let error = self.webrender_gl.get_error();
        if self.device_is_lost(error) {
            return;
        }
        debug_assert_eq!(
            (
                error,
                self.webrender_gl
                    .check_frame_buffer_status(gleam::gl::FRAMEBUFFER)
            ),
            (gleam::gl::NO_ERROR, gleam::gl::FRAMEBUFFER_COMPLETE)
        );
    }

    pub(crate) fn webview_renderer(&self, webview_id: WebViewId) -> Option<&WebViewRenderer> {
        self.webview_renderers.get(&webview_id)
    }

    pub(crate) fn webview_renderer_mut(
        &mut self,
        webview_id: WebViewId,
    ) -> Option<&mut WebViewRenderer> {
        self.webview_renderers.get_mut(&webview_id)
    }

    /// Whether or not the renderer is waiting on a frame, either because it has been sent
    /// to WebRender and is not ready yet or because the [`FrameDelayer`] is delaying a frame
    /// waiting for asynchronous (canvas) image updates to complete.
    pub(crate) fn has_pending_frames(&self) -> bool {
        self.pending_frames.get() != 0 || self.frame_delayer.pending_frame
    }

    pub(crate) fn set_needs_repaint(&self, reason: RepaintReason) {
        let mut needs_repaint = self.needs_repaint.get();
        needs_repaint.insert(reason);
        self.needs_repaint.set(needs_repaint);
    }

    pub(crate) fn needs_repaint(&self) -> bool {
        let repaint_reason = self.needs_repaint.get();
        // After the end nothing is drawn, so the embedder is not told of new frames (#968).
        if repaint_reason.is_empty() || self.drawing.has_ended() {
            return false;
        }

        !self.refresh_driver.wait_to_paint()
    }

    /// Returns true if any animation callbacks (ie `requestAnimationFrame`) are waiting for a response.
    pub(crate) fn animation_callbacks_running(&self) -> bool {
        self.webview_renderers
            .values()
            .any(WebViewRenderer::animation_callbacks_running)
    }

    pub(crate) fn animating_webviews(&self) -> Vec<WebViewId> {
        self.webview_renderers
            .values()
            .filter_map(|webview_renderer| {
                if webview_renderer.animating() {
                    Some(webview_renderer.id)
                } else {
                    None
                }
            })
            .collect()
    }

    pub(crate) fn send_to_constellation(&self, message: EmbedderToConstellationMessage) {
        if let Err(error) = self.embedder_to_constellation_sender.send(message) {
            warn!("Could not send message to constellation ({error:?})");
        }
    }

    #[servo_tracing::instrument(skip_all)]
    pub(crate) fn render(&mut self, time_profiler_channel: &ProfilerChan) {
        // The picture stays as it was, and no screenshot is taken of it.
        if self.drawing.has_ended() {
            return;
        }

        if let Err(error) = self.rendering_context.make_current() {
            error!("Failed to make the rendering context current: {error:?}");
        }
        if self.check_gl_error() {
            return;
        }

        self.rendering_context.prepare_for_rendering();

        // A renderer that panics, as it may on a lost device, ends the drawing.
        if let Some(renderer) = self.webrender_renderer.as_mut() {
            self.drawing.guard(|| renderer.update());
        }

        // Only now is the next step of what moves by itself begun. Its frame is built on
        // another thread: asked for before the renderer takes in what is ready, it was in this
        // picture or not by chance, and a picture could show the same as the one before it
        // (issue #2357). It is in the next one.
        let refresh_driver = self.refresh_driver.clone();
        let notified_refresh_driver_observers = refresh_driver.notify_will_paint(self);

        time_profile!(
            ProfilerCategory::Painting,
            None,
            time_profiler_channel.clone(),
            || {
                // Paint the scene.
                // TODO(gw): Take notice of any errors the renderer returns!
                self.clear_background();
                if let Some(renderer) = self.webrender_renderer.as_mut() {
                    let size = self.rendering_context.size2d().to_i32();
                    self.drawing
                        .guard(|| renderer.render(size, 0 /* buffer_age */).ok());
                }
            }
        );

        // The device may have gone while the frame was drawn: then there is no picture of it.
        if self.check_gl_error() || self.drawing.has_ended() {
            return;
        }

        // We've painted the default target, which means that from the embedder's perspective,
        // the scene no longer needs to be repainted.
        self.needs_repaint.set(RepaintReason::empty());

        if !notified_refresh_driver_observers {
            self.set_needs_repaint(RepaintReason::FrameStart);
        }

        self.screenshot_taker.maybe_take_screenshots(self);
        self.send_pending_paint_metrics_messages_after_composite();
    }

    fn clear_background(&self) {
        self.assert_gl_framebuffer_complete();

        // Always clear the entire RenderingContext, regardless of how many WebViews there are
        // or where they are positioned. This is so WebView actually clears even before the
        // first WebView is ready.
        let color = servo_config::pref!(shell_background_color_rgba);
        self.webrender_gl.clear_color(
            color[0] as f32,
            color[1] as f32,
            color[2] as f32,
            color[3] as f32,
        );
        self.webrender_gl.clear(gleam::gl::COLOR_BUFFER_BIT);
    }

    /// Send all pending paint metrics messages after a composite operation, which may advance
    /// the epoch for pipelines in the WebRender scene.
    ///
    /// If there are pending paint metrics, we check if any of the painted epochs is one
    /// of the ones that the paint metrics recorder is expecting. In that case, we get the
    /// current time, inform the constellation about it and remove the pending metric from
    /// the list.
    fn send_pending_paint_metrics_messages_after_composite(&mut self) {
        // From: <https://www.w3.org/TR/paint-timing/#mark-paint-timing>
        // Step 12.2. Set paintTimingInfo’s implementation-defined presentation
        // time to the current high resolution time given document’s relevant
        // global object.
        //
        // Note: As per Servo, this is next in line after `Painter::render`,
        // when the frame is presented to the screen. So we append current time
        // to [`PaintTimingInfo`] and send it to constellation.
        let paint_time = CrossProcessInstant::now();
        let mut paint_metric_events = Vec::new();

        for webview_renderer in self.webview_renderers.values_mut() {
            for (pipeline_id, pipeline) in webview_renderer.pipelines.iter_mut() {
                let Some(current_epoch) = self
                    .webrender_renderer
                    .as_ref()
                    .and_then(|wr| wr.current_epoch(self.webrender_document, pipeline_id.into()))
                else {
                    continue;
                };

                match pipeline.first_paint_metric {
                    // We need to check whether the current epoch is later, because
                    // CrossProcessPaintMessage::SendInitialTransaction sends an
                    // empty display list to WebRender which can happen before we receive
                    // the first "real" display list.
                    PaintMetricState::Seen(epoch, first_reflow, paint_timing_info)
                        if epoch <= current_epoch =>
                    {
                        assert!(epoch <= current_epoch);
                        #[cfg(feature = "tracing")]
                        tracing::info!(
                            name: "FirstPaint",
                            servo_profiling = true,
                            epoch = ?epoch,
                            paint_time = ?paint_time,
                            pipeline_id = ?pipeline_id,
                        );

                        paint_metric_events.push((
                            *pipeline_id,
                            PaintMetricEvent::FirstPaint(
                                paint_timing_info.with_presentation_time(paint_time),
                                first_reflow,
                            ),
                        ));

                        pipeline.first_paint_metric = PaintMetricState::Sent;
                    },
                    _ => {},
                }

                match pipeline.first_contentful_paint_metric {
                    PaintMetricState::Seen(epoch, first_reflow, paint_timing_info)
                        if epoch <= current_epoch =>
                    {
                        #[cfg(feature = "tracing")]
                        tracing::info!(
                            name: "FirstContentfulPaint",
                            servo_profiling = true,
                            epoch = ?epoch,
                            paint_time = ?paint_time,
                            pipeline_id = ?pipeline_id,
                        );
                        paint_metric_events.push((
                            *pipeline_id,
                            PaintMetricEvent::FirstContentfulPaint(
                                paint_timing_info.with_presentation_time(paint_time),
                                first_reflow,
                            ),
                        ));
                        pipeline.first_contentful_paint_metric = PaintMetricState::Sent;
                    },
                    _ => {},
                }

                let pending_lcp_candidates = &mut pipeline.lcp_candidates;
                while let Some((epoch, (id, area), paint_timing_info)) =
                    pending_lcp_candidates.pop_front()
                {
                    if epoch > current_epoch {
                        pending_lcp_candidates.push_front((epoch, (id, area), paint_timing_info));
                        break;
                    }
                    #[cfg(feature = "tracing")]
                    tracing::info!(
                        name: "LargestContentfulPaint",
                        servo_profiling = true,
                        paint_time = ?paint_time,
                        area = ?area,
                        pipeline_id = ?pipeline_id,
                    );
                    paint_metric_events.push((
                        *pipeline_id,
                        PaintMetricEvent::LargestContentfulPaint(
                            paint_timing_info.with_presentation_time(paint_time),
                            id,
                        ),
                    ));
                }

                let pending_container_timing = &mut pipeline.container_timing_candidates;
                while let Some((epoch, ids)) = pending_container_timing.pop_front() {
                    if epoch > current_epoch {
                        pending_container_timing.push_front((epoch, ids));
                        break;
                    }
                    #[cfg(feature = "tracing")]
                    tracing::info!(
                        name: "ContainerTiming",
                        servo_profiling = true,
                        paint_time = ?paint_time,
                        count = ids.len(),
                        pipeline_id = ?pipeline_id,
                    );
                    paint_metric_events.push((
                        *pipeline_id,
                        PaintMetricEvent::ContainerTiming(paint_time, ids),
                    ));
                }
            }
        }

        for (pipeline_id, event) in paint_metric_events {
            self.send_to_constellation(EmbedderToConstellationMessage::PaintMetric(
                pipeline_id,
                event,
            ));
        }
    }

    /// Queue a new frame in the transaction and increase the pending frames count.
    pub(crate) fn generate_frame(&mut self, transaction: &mut Transaction, reason: RenderReasons) {
        self.add_waiting_values_to_transaction(transaction);
        transaction.generate_frame(0, true /* present */, false /* tracked */, reason);
        self.pending_frames.set(self.pending_frames.get() + 1);
    }

    pub(crate) fn hit_test_at_point_with_api_and_document(
        webrender_api: &RenderApi,
        webrender_document: DocumentId,
        drawing: &DrawingWatch,
        point: DevicePoint,
    ) -> Vec<PaintHitTestResult> {
        // DevicePoint and WorldPoint are the same for us.
        let world_point = WorldPoint::from_untyped(point.to_untyped());
        let Some(results) =
            drawing.guard(|| webrender_api.hit_test(webrender_document, world_point))
        else {
            return Vec::new();
        };

        results
            .items
            .iter()
            .map(|item| {
                let pipeline_id = item.pipeline.into();
                let external_scroll_id = ExternalScrollId(item.tag.0, item.pipeline);
                PaintHitTestResult {
                    pipeline_id,
                    point_in_viewport: Point2D::from_untyped(item.point_in_viewport.to_untyped()),
                    external_scroll_id,
                    touch_action: TouchAction::decode(item.tag.1),
                    blocks: ScriptBlocks::decode(item.tag.1),
                }
            })
            .collect()
    }

    pub(crate) fn send_transaction(&mut self, transaction: Transaction) {
        let _ = self.rendering_context.make_current();
        // With the line in `RenderNotifier`, tells a frame never made from a report lost (#805).
        trace!(
            "Sending a transaction, {} frames pending.",
            self.pending_frames.get()
        );
        self.drawing.guard(|| {
            self.webrender_api
                .send_transaction(self.webrender_document, transaction)
        });
    }

    /// Acts once on the end of WebRender's threads: the screenshots that wait are failed, and
    /// `true` says that the embedder is to be told.
    pub(crate) fn notice_end_of_drawing(&mut self) -> bool {
        if self.drawing_end_noticed || !self.drawing.has_ended() {
            return false;
        }
        self.drawing_end_noticed = true;
        let what = if self.device_lost.get() {
            "The graphics device is lost"
        } else {
            "WebRender's drawing has ended"
        };
        error!(
            "{what}. {} cannot draw any more: the browser has to be started again.",
            self.painter_id
        );
        self.screenshot_taker.fail_all_requests();
        true
    }

    /// Ends the scene builder with a panic, as a fault in WebRender would: it has no document
    /// of this number.
    pub(crate) fn break_drawing_thread_for_testing(&mut self) {
        let mut transaction = Transaction::new();
        transaction.generate_frame(0, true, false, RenderReasons::TESTING);
        let document = DocumentId::new(self.webrender_document.namespace_id, u32::MAX);
        self.drawing
            .guard(|| self.webrender_api.send_transaction(document, transaction));
    }

    /// Adds a reset operation that resets all dynamic properties in this WebRender instance,
    /// and then adds all available dynamic properties (with their current values) to the
    /// transaction. This resets the state of all dynamic WebRender properties.
    fn add_dynamic_properties_to_transaction(&self, transaction: &mut Transaction) {
        transaction.reset_dynamic_properties();
        let colors = self.web_content_animator.values(&self.webview_renderers);
        let transforms: Vec<_> = self
            .webview_renderers
            .values()
            .filter_map(|webview_renderer| {
                if webview_renderer.hidden() {
                    return None;
                }
                Some(PropertyValue {
                    key: webview_renderer.pinch_zoom_property_binding_key(),
                    value: webview_renderer.pinch_zoom_transform(),
                })
            })
            .collect();
        let mut transforms = transforms;
        let mut floats = Vec::new();
        let mut colors = colors;
        for webview_renderer in self.webview_renderers.values() {
            if let Some(bars) = webview_renderer.drawn_bars.get() &&
                let Some(pipeline_id) = webview_renderer.root_pipeline_id &&
                let Some(details) = webview_renderer.pipelines.get(&pipeline_id)
            {
                scroll_bar::values(
                    &bars,
                    webview_renderer.bar_keys,
                    &webview_renderer.bar_pointer,
                    self.scroll_bar_style.get(),
                    &details.scroll_tree,
                    scroll_bar::root_node(pipeline_id),
                    webview_renderer.zoomed_view(),
                    &mut transforms,
                    &mut colors,
                );
            }
            for (pipeline_id, details) in &webview_renderer.pipelines {
                let pipeline_id: WebRenderPipelineId = (*pipeline_id).into();
                let updated = &details.updated_values;
                transforms.extend(updated.transforms.iter().filter_map(|(index, value)| {
                    let node = details.scroll_tree.nodes.get(*index)?;
                    let SpatialTreeNodeInfo::ReferenceFrame(frame) = &node.info else {
                        return None;
                    };
                    Some(PropertyValue {
                        key: property_binding_key(pipeline_id, frame.binding?)?,
                        value: *value,
                    })
                }));
                floats.extend(updated.opacities.iter().filter_map(|(place, value)| {
                    Some(PropertyValue {
                        key: property_binding_key(pipeline_id, *place)?,
                        value: *value,
                    })
                }));
            }
        }
        transaction.append_dynamic_properties(DynamicProperties {
            transforms,
            floats,
            colors,
        });
    }

    /// Set the root pipeline for our WebRender scene to a display list that consists of an iframe
    /// for each visible top-level browsing context, applying a transformation on the root for
    /// pinch zoom, page zoom, and HiDPI scaling.
    fn send_root_pipeline_display_list_in_transaction(&self, transaction: &mut Transaction) {
        // Every display list needs a pipeline, but we'd like to choose one that is unlikely
        // to conflict with our content pipelines, which start at (1, 1). (0, 0) is WebRender's
        // dummy pipeline, so we choose (0, 1).
        let root_pipeline = WebRenderPipelineId(0, 1);
        transaction.set_root_pipeline(root_pipeline);

        let mut builder = webrender_api::DisplayListBuilder::new(root_pipeline);
        builder.begin();

        let root_reference_frame = SpatialId::root_reference_frame(root_pipeline);

        let viewport_size = self.rendering_context.size2d().to_f32().to_untyped();
        let viewport_rect = LayoutRect::from_origin_and_size(
            LayoutPoint::zero(),
            LayoutSize::from_untyped(viewport_size),
        );

        let root_clip_id = builder.define_clip_rect(root_reference_frame, viewport_rect);
        let clip_chain_id = builder.define_clip_chain(None, [root_clip_id]);
        for webview_renderer in self.webview_renderers.values() {
            if webview_renderer.hidden() {
                continue;
            }
            let Some(pipeline_id) = webview_renderer.root_pipeline_id else {
                continue;
            };

            let hidpi_scale = webview_renderer
                .device_pixels_per_page_pixel_not_including_pinch_zoom()
                .get();
            let hidpi_scale_reference_frame = builder.push_reference_frame(
                LayoutPoint::zero(),
                root_reference_frame,
                TransformStyle::Flat,
                PropertyBinding::Value(LayoutTransform::scale(hidpi_scale, hidpi_scale, 1.0)),
                ReferenceFrameKind::Transform {
                    is_2d_scale_translation: true,
                    should_snap: true,
                    paired_with_perspective: false,
                },
            );

            let property_binding = PropertyBinding::Binding(
                webview_renderer.pinch_zoom_property_binding_key(),
                webview_renderer.pinch_zoom_transform(),
            );
            let webview_reference_frame = builder.push_reference_frame(
                LayoutPoint::zero(),
                hidpi_scale_reference_frame,
                TransformStyle::Flat,
                property_binding,
                ReferenceFrameKind::Transform {
                    is_2d_scale_translation: true,
                    should_snap: true,
                    paired_with_perspective: false,
                },
            );

            let scaled_webview_rect = webview_renderer.rect /
                webview_renderer.device_pixels_per_page_pixel_not_including_pinch_zoom();
            builder.push_iframe(
                LayoutRect::from_untyped(&scaled_webview_rect.to_untyped()),
                LayoutRect::from_untyped(&scaled_webview_rect.to_untyped()),
                &SpaceAndClipInfo {
                    spatial_id: webview_reference_frame,
                    clip_chain_id,
                },
                pipeline_id.into(),
                true,
            );
        }

        // The scroll bars, over the pages and outside of what two fingers zoom.
        for webview_renderer in self.webview_renderers.values() {
            let bars = webview_renderer
                .page_bars()
                .filter(|_| !webview_renderer.hidden());
            webview_renderer.drawn_bars.set(bars);
            if let Some(bars) = bars &&
                let Some(pipeline_id) = webview_renderer.root_pipeline_id &&
                let Some(details) = webview_renderer.pipelines.get(&pipeline_id)
            {
                scroll_bar::build(
                    &mut builder,
                    root_reference_frame,
                    clip_chain_id,
                    LayoutPoint::new(webview_renderer.rect.min.x, webview_renderer.rect.min.y),
                    &bars,
                    webview_renderer.bar_keys,
                    &webview_renderer.bar_pointer,
                    self.scroll_bar_style.get(),
                    &details.scroll_tree,
                    scroll_bar::root_node(pipeline_id),
                    webview_renderer.zoomed_view(),
                );
            }
        }

        let built_display_list = builder.end();

        // NB: We are always passing 0 as the epoch here, but this doesn't seem to
        // be an issue. WebRender will still update the scene and generate a new
        // frame even though the epoch hasn't changed.
        transaction.set_display_list(WebRenderEpoch(0), built_display_list);
        self.update_transaction_with_all_scroll_offsets(transaction);
        self.add_dynamic_properties_to_transaction(transaction);
    }

    /// Set the root pipeline for our WebRender scene to a display list that consists of an iframe
    /// for each visible top-level browsing context, applying a transformation on the root for
    /// pinch zoom, page zoom, and HiDPI scaling.
    fn send_root_pipeline_display_list(&mut self) {
        let mut transaction = Transaction::new();
        self.send_root_pipeline_display_list_in_transaction(&mut transaction);
        self.generate_frame(&mut transaction, RenderReasons::SCENE);
        self.send_transaction(transaction);
    }

    /// Update the given transaction with the scroll offsets of all active scroll nodes in
    /// the WebRender scene. This is necessary because WebRender does not preserve scroll
    /// offsets between scroll tree modifications. If a display list could potentially
    /// modify a scroll tree branch, WebRender needs to have scroll offsets for that
    /// branch.
    ///
    /// TODO(mrobinson): Could we only send offsets for the branch being modified
    /// and not the entire scene?
    fn update_transaction_with_all_scroll_offsets(&self, transaction: &mut Transaction) {
        for webview_renderer in self.webview_renderers.values() {
            for details in webview_renderer.pipelines.values() {
                for node in details.scroll_tree.nodes.iter() {
                    let (Some(offset), Some(external_id)) = (node.offset(), node.external_id())
                    else {
                        continue;
                    };
                    // Skip scroll offsets that are zero, as they are the default.
                    if offset == LayoutVector2D::zero() {
                        continue;
                    }
                    transaction.set_scroll_offsets(
                        external_id,
                        vec![SampledScrollOffset {
                            offset,
                            generation: 0,
                        }],
                    );
                }
            }
        }
    }

    fn maybe_send_scroll_and_dynamic_property_updates_transaction(
        &mut self,
        dynamic_properties_updated: bool,
        scroll_offset_updates: Vec<ScrollResult>,
    ) {
        let bars_outdated = self.scroll_bars_are_outdated();
        if scroll_offset_updates.is_empty() && !dynamic_properties_updated && !bars_outdated {
            return;
        }

        let mut transaction = Transaction::new();
        if bars_outdated {
            // This adds the values too.
            self.send_root_pipeline_display_list_in_transaction(&mut transaction);
        } else if dynamic_properties_updated || self.has_scroll_bars() {
            self.add_dynamic_properties_to_transaction(&mut transaction);
        }

        for update in scroll_offset_updates {
            transaction.set_scroll_offsets(
                update.external_scroll_id,
                vec![SampledScrollOffset {
                    offset: update.offset,
                    generation: 0,
                }],
            );
        }

        self.generate_frame(
            &mut transaction,
            RenderReasons::ANIMATED_PROPERTY | RenderReasons::APZ,
        );
        self.send_transaction(transaction);
    }

    pub(crate) fn toggle_webrender_debug(&mut self, option: WebRenderDebugOption) {
        let Some(renderer) = self.webrender_renderer.as_mut() else {
            return;
        };
        let mut flags = renderer.get_debug_flags();
        let flag = match option {
            WebRenderDebugOption::Profiler => {
                webrender::DebugFlags::PROFILER_DBG |
                    webrender::DebugFlags::GPU_TIME_QUERIES |
                    webrender::DebugFlags::GPU_SAMPLE_QUERIES
            },
            WebRenderDebugOption::TextureCacheDebug => webrender::DebugFlags::TEXTURE_CACHE_DBG,
            WebRenderDebugOption::RenderTargetDebug => webrender::DebugFlags::RENDER_TARGET_DBG,
        };
        flags.toggle(flag);
        if self
            .drawing
            .guard(|| renderer.set_debug_flags(flags))
            .is_none()
        {
            return;
        }

        let mut txn = Transaction::new();
        self.generate_frame(&mut txn, RenderReasons::TESTING);
        self.send_transaction(txn);
    }

    pub(crate) fn decrement_pending_frames(&self) {
        self.pending_frames.set(self.pending_frames.get() - 1);
    }

    pub(crate) fn report_memory(&self) -> MemoryReport {
        self.drawing
            .guard(|| {
                self.webrender_api
                    .report_memory(MallocSizeOfOps::new(servo_allocator::usable_size, None))
            })
            .unwrap_or_default()
    }

    pub(crate) fn change_running_animations_state(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        animation_state: embedder_traits::AnimationState,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return;
        };
        if !webview_renderer.change_pipeline_running_animations_state(pipeline_id, animation_state)
        {
            return;
        }
        if !self
            .animation_refresh_driver_observer
            .notify_animation_state_changed(webview_renderer)
        {
            return;
        }

        self.refresh_driver
            .add_observer(self.animation_refresh_driver_observer.clone());
    }

    pub(crate) fn set_frame_tree_for_webview(&mut self, frame_tree: &SendableFrameTree) {
        debug!("{}: Setting frame tree for webview", frame_tree.pipeline.id);

        let webview_id = frame_tree.pipeline.webview_id;
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            warn!(
                "Attempted to set frame tree on unknown WebView (perhaps closed?): {webview_id:?}"
            );
            return;
        };

        webview_renderer.set_frame_tree(frame_tree);
        self.send_root_pipeline_display_list();
        // A screenshot may wait for a page that has just been left.
        self.screenshot_taker
            .prepare_screenshot_requests_for_render(&*self);
    }

    pub(crate) fn set_throttled(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        throttled: bool,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return;
        };
        if !webview_renderer.set_throttled(pipeline_id, throttled) {
            return;
        }

        if self
            .animation_refresh_driver_observer
            .notify_animation_state_changed(webview_renderer)
        {
            self.refresh_driver
                .add_observer(self.animation_refresh_driver_observer.clone());
        }
    }

    pub(crate) fn notify_pipeline_exited(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        pipeline_exit_source: PipelineExitSource,
    ) {
        debug!("Paint got pipeline exited: {webview_id:?} {pipeline_id:?}",);
        let fully_exited =
            self.webview_renderers
                .get_mut(&webview_id)
                .is_some_and(|webview_renderer| {
                    webview_renderer.pipeline_exited(pipeline_id, pipeline_exit_source)
                });
        // A screenshot may wait for a page that is closing.
        self.screenshot_taker
            .prepare_screenshot_requests_for_render(&*self);

        // Once every part of Servo has finished with this `Pipeline`, drop its
        // retained scene state (built display list, spatial/clip data) from
        // WebRender as well. Without this, `Scene.pipelines` accumulates one
        // entry per navigation for the lifetime of the process.
        if fully_exited {
            self.remove_fonts_of_ended_processes();
            // The constellation names it in no further reply to a screenshot request.
            if let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) {
                webview_renderer.left_pipelines.remove(&pipeline_id);
            }
            self.embedded_pages.remove(pipeline_id.into());
            self.record.remove_display_list(pipeline_id.into());
            let mut transaction = Transaction::new();
            transaction.remove_pipeline(pipeline_id.into());
            self.send_transaction(transaction);
        }
    }

    pub(crate) fn send_initial_pipeline_transaction(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: WebRenderPipelineId,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return warn!("Could not find WebView for incoming display list");
        };

        let starting_epoch = Epoch(0);
        let details = webview_renderer.ensure_pipeline_details(pipeline_id.into());
        details.display_list_epoch = Some(starting_epoch);
        details.forget_list();
        self.embedded_pages.remove(pipeline_id);

        self.record
            .set_display_list(pipeline_id, starting_epoch.into(), Default::default());
        let mut txn = Transaction::new();
        txn.set_display_list(starting_epoch.into(), (pipeline_id, Default::default()));

        self.generate_frame(&mut txn, RenderReasons::SCENE);
        self.send_transaction(txn);
    }

    pub(crate) fn scroll_node_to_offset(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: WebRenderPipelineId,
        offset: LayoutVector2D,
        external_scroll_id: webrender_api::ExternalScrollId,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return;
        };

        let pipeline_id = pipeline_id.into();
        webview_renderer.cancel_scroll_glide(pipeline_id, external_scroll_id);
        let Some(pipeline_details) = webview_renderer.pipelines.get_mut(&pipeline_id) else {
            return;
        };

        let Some(offset) = pipeline_details
            .scroll_tree
            .set_scroll_offset_for_node_with_external_scroll_id(
                external_scroll_id,
                offset,
                ScrollType::Script,
            )
        else {
            // The renderer should be fully up-to-date with script at this point and script
            // should never try to scroll to an invalid location.
            warn!("Could not scroll node with id: {external_scroll_id:?}");
            return;
        };

        let mut transaction = Transaction::new();
        transaction.set_scroll_offsets(
            external_scroll_id,
            vec![SampledScrollOffset {
                offset,
                generation: 0,
            }],
        );
        if self.scroll_bars_are_outdated() {
            self.send_root_pipeline_display_list_in_transaction(&mut transaction);
        } else if self.has_scroll_bars() {
            self.add_dynamic_properties_to_transaction(&mut transaction);
        }

        self.generate_frame(&mut transaction, RenderReasons::APZ);
        self.send_transaction(transaction);
    }

    /// Move the glides of this `WebView` on. Returns whether some are still on their way.
    pub(crate) fn advance_scroll_glides(&mut self, webview_id: WebViewId) -> bool {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return false;
        };
        let scroll_results = webview_renderer.advance_scroll_glides(Instant::now());
        let keep_observing = webview_renderer.keep_observing_scroll_glides();
        // A driven node gets its next frame also when this one moved nothing.
        let driving = webview_renderer.autoscroll_driving();
        self.maybe_send_scroll_and_dynamic_property_updates_transaction(driving, scroll_results);
        keep_observing
    }

    pub(crate) fn start_autoscroll(
        &mut self,
        webview_id: WebViewId,
        point: DevicePoint,
    ) -> Option<(bool, bool)> {
        self.webview_renderers
            .get_mut(&webview_id)?
            .start_autoscroll(&self.webrender_api, point)
    }

    pub(crate) fn set_autoscroll_speed(&mut self, webview_id: WebViewId, speed: DeviceVector2D) {
        if let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) {
            webview_renderer.set_autoscroll_speed(speed);
            // The first frame: a speed moves nothing until one is painted.
            let driving = webview_renderer.autoscroll_driving();
            self.maybe_send_scroll_and_dynamic_property_updates_transaction(driving, Vec::new());
        }
    }

    pub(crate) fn stop_autoscroll(&mut self, webview_id: WebViewId) {
        if let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) {
            webview_renderer.stop_autoscroll();
        }
    }

    pub(crate) fn scroll_node_by_key(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        external_scroll_id: webrender_api::ExternalScrollId,
        delta: LayoutVector2D,
        repeat: bool,
        glide: u32,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return;
        };
        let scroll_results = webview_renderer.scroll_node_by_key(
            pipeline_id,
            external_scroll_id,
            delta,
            repeat,
            Instant::now(),
        );
        webview_renderer.answer_glide(pipeline_id, external_scroll_id, glide);
        self.maybe_send_scroll_and_dynamic_property_updates_transaction(false, scroll_results);
    }

    pub(crate) fn smooth_scroll_node(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        external_scroll_id: webrender_api::ExternalScrollId,
        offset: LayoutVector2D,
        glide: u32,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return;
        };
        let scroll_results =
            webview_renderer.smooth_scroll_node(pipeline_id, external_scroll_id, offset);
        webview_renderer.answer_glide(pipeline_id, external_scroll_id, glide);
        self.maybe_send_scroll_and_dynamic_property_updates_transaction(false, scroll_results);
    }

    pub(crate) fn stop_scroll_glide(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        external_scroll_id: webrender_api::ExternalScrollId,
        offset: LayoutVector2D,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return;
        };
        let scroll_results =
            webview_renderer.stop_scroll_glide(pipeline_id, external_scroll_id, offset);
        self.maybe_send_scroll_and_dynamic_property_updates_transaction(false, scroll_results);
    }

    pub(crate) fn scroll_viewport_by_key(
        &mut self,
        webview_id: WebViewId,
        delta: LayoutVector2D,
        repeat: bool,
        glide: u32,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return;
        };
        let (pinch_zoom_result, scroll_results) =
            webview_renderer.scroll_viewport_by_key(delta, repeat);
        webview_renderer.answer_viewport_glide(glide);
        let did_pinch_zoom = pinch_zoom_result == PinchZoomResult::DidPinchZoom;
        self.maybe_send_scroll_and_dynamic_property_updates_transaction(
            did_pinch_zoom,
            scroll_results,
        );
    }

    pub(crate) fn update_epoch(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        epoch: Epoch,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return warn!("Could not find WebView for Epoch update.");
        };
        webview_renderer
            .ensure_pipeline_details(pipeline_id)
            .display_list_epoch = Some(Epoch(epoch.0));

        // A screenshot request may already have the epoch that script reported as ready. Script
        // tells the Constellation it is ready and the renderer about the new epoch over two
        // different paths (in a content process: the Constellation's channel and the renderer's
        // own), so the readiness reply can arrive first. Then the request waits for display lists
        // that are already here, and nothing looks at it again until the next frame, which an idle
        // page never has. Look at it now.
        self.screenshot_taker
            .prepare_screenshot_requests_for_render(&*self);
    }

    /// Changes values of the display list that a pipeline has. They are only taken in here: the
    /// next frame gets the last ones, whatever number of messages came before it.
    pub(crate) fn update_properties(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        list_number: u64,
        update: PropertyUpdate,
    ) {
        let Some(details) = self
            .webview_renderers
            .get_mut(&webview_id)
            .and_then(|webview_renderer| webview_renderer.pipelines.get_mut(&pipeline_id))
        else {
            return;
        };
        if !details.updated_values.take_in(
            details.list_number,
            list_number,
            &details.scroll_tree,
            update,
        ) {
            return debug!("Values for a display list that is not there are dropped");
        }
        self.new_values_waiting = true;
    }

    /// Writes the values that wait into the scroll trees and into `transaction`, once for
    /// all the messages that brought them.
    fn add_waiting_values_to_transaction(&mut self, transaction: &mut Transaction) {
        if !std::mem::take(&mut self.new_values_waiting) {
            return;
        }
        let mut moved_back = Vec::new();
        for (webview_id, webview_renderer) in &mut self.webview_renderers {
            for (pipeline_id, details) in &mut webview_renderer.pipelines {
                let moved = details.updated_values.apply(&mut details.scroll_tree);
                moved_back.extend(
                    moved
                        .into_iter()
                        .flatten()
                        .map(|moved| (*webview_id, *pipeline_id, moved)),
                );
            }
        }
        self.add_dynamic_properties_to_transaction(transaction);
        for (webview_id, pipeline_id, (external_id, offset)) in moved_back {
            transaction.set_scroll_offsets(
                external_id,
                vec![SampledScrollOffset {
                    offset,
                    generation: 0,
                }],
            );
            if let Some(webview_renderer) = self.webview_renderers.get(&webview_id) {
                webview_renderer
                    .send_scroll_positions_to_layout_for_pipeline(pipeline_id, external_id);
            }
        }
    }

    /// A display list whose data follows on two channels. Waits for it without limit, so it is
    /// only for a sender in this process: what a content process sends, the first process reads
    /// on a thread of that process and passes on as `DisplayListReceived`.
    #[servo_tracing::instrument(skip_all)]
    pub(crate) fn handle_new_display_list(
        &mut self,
        webview_id: WebViewId,
        display_list_descriptor: BuiltDisplayListDescriptor,
        display_list_info_receiver: GenericReceiver<PaintDisplayListInfo>,
        display_list_data_receiver: DisplayListDataReceiver,
    ) {
        let Ok(mut display_list_info) = display_list_info_receiver.recv() else {
            return log::error!("Could not receive display list info");
        };
        let Ok(display_list_data) = display_list_data_receiver.recv() else {
            return log::error!("Could not receive display list data");
        };
        // Layout in this process says how large the list is. Nobody has looked at how deep it goes.
        let display_list_depth = std::mem::take(&mut display_list_info.depth);
        self.install_display_list(
            webview_id,
            display_list_descriptor,
            display_list_info,
            display_list_data,
            display_list_depth,
        );
    }

    pub(crate) fn install_display_list(
        &mut self,
        webview_id: WebViewId,
        display_list_descriptor: BuiltDisplayListDescriptor,
        display_list_info: PaintDisplayListInfo,
        display_list_data: SerializableDisplayListPayload,
        display_list_depth: DisplayListDepth,
    ) {
        let items_data = display_list_data.items_data;
        let spatial_tree = display_list_data.spatial_tree;

        let built_display_list = BuiltDisplayList::from_data(
            DisplayListPayload {
                items_data,
                spatial_tree,
            },
            display_list_descriptor,
        );
        let _span = profile_traits::trace_span!("PaintMessage::SendDisplayList").entered();
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return warn!("Could not find WebView for incoming display list");
        };

        let old_scale = webview_renderer.device_pixels_per_page_pixel();
        let pipeline_id = display_list_info.pipeline_id;
        if webview_renderer
            .pipelines
            .get(&pipeline_id.into())
            .is_some_and(|details| details.has_list(display_list_info.list_number))
        {
            return;
        }
        let left_out = match self.embedded_pages.install(
            pipeline_id,
            &display_list_info.iframes,
            display_list_depth,
        ) {
            Ok(left_out) => left_out,
            Err(reason) => {
                return warn!("The display list of {pipeline_id:?} {reason}");
            },
        };
        // Their lists leave the scene below, and are to be taken when they come again.
        for page in &left_out {
            if let Some(details) = webview_renderer.pipelines.get_mut(&(*page).into()) {
                details.forget_list();
            }
        }
        let details = webview_renderer.ensure_pipeline_details(pipeline_id.into());

        details.install_new_scroll_tree_and_iframes(
            display_list_info.scroll_tree,
            display_list_info.iframes,
        );
        details.viewport_scale = Some(display_list_info.viewport_details.hidpi_scale_factor);
        details.blocks_everywhere = display_list_info.blocks_everywhere;
        details.layout_outstanding = display_list_info.layout_outstanding;
        details.list_number = display_list_info.list_number;
        // The new list says its own values: those that were given to the old one must go.
        let had_updated_values = !std::mem::take(&mut details.updated_values).is_empty();

        let epoch = display_list_info.epoch.into();
        let first_reflow = display_list_info.first_reflow;
        if details.first_paint_metric == PaintMetricState::Waiting &&
            display_list_info
                .paint_timing_report
                .contains(PaintTimingReport::FirstPaint)
        {
            details.first_paint_metric =
                PaintMetricState::Seen(epoch, first_reflow, display_list_info.paint_timing_info);
        }

        if details.first_contentful_paint_metric == PaintMetricState::Waiting &&
            display_list_info
                .paint_timing_report
                .contains(PaintTimingReport::FirstContentfulPaint)
        {
            details.first_contentful_paint_metric =
                PaintMetricState::Seen(epoch, first_reflow, display_list_info.paint_timing_info);
        }

        if let Some(lcp_candidate) = display_list_info.lcp_candidate {
            details.lcp_candidates.push_back((
                epoch,
                lcp_candidate,
                display_list_info.paint_timing_info,
            ));
        }

        let container_timing_candidates = display_list_info.container_timing_candidates;
        if !container_timing_candidates.is_empty() {
            details
                .container_timing_candidates
                .push_back((epoch, container_timing_candidates));
        }

        details.animations.handle_new_display_list(
            display_list_info.caret_property_binding,
            &self.web_content_animator,
        );

        let mut transaction = Transaction::new();
        let is_root_pipeline = Some(pipeline_id.into()) == webview_renderer.root_pipeline_id;
        let scale_changed =
            is_root_pipeline && old_scale != webview_renderer.device_pixels_per_page_pixel();
        // A new length of a scroll bar's thumb goes in one transaction with the page's list.
        let new_root_list = scale_changed || self.scroll_bars_are_outdated();
        if new_root_list {
            self.send_root_pipeline_display_list_in_transaction(&mut transaction);
        }

        self.record
            .set_display_list(pipeline_id, epoch, built_display_list.clone());
        transaction.set_display_list(epoch, (pipeline_id, built_display_list));
        for page in left_out {
            warn!(
                "The display list of {page:?} is too deep or too large for its place, or too \
                 large for the window"
            );
            self.record.remove_display_list(page);
            transaction.remove_pipeline(page);
        }

        self.update_transaction_with_all_scroll_offsets(&mut transaction);
        if had_updated_values || self.has_scroll_bars() {
            self.add_dynamic_properties_to_transaction(&mut transaction);
        }
        self.send_transaction(transaction);
    }

    pub(crate) fn generate_frame_for_script(&mut self) {
        // If canvas images for this rendering update are still in flight,
        // return and let `update_images` generate the frame.
        self.frame_delayer.set_pending_frame(true);

        if !self.frame_delayer.ready_to_generate_frame() {
            return;
        }

        let mut transaction = Transaction::new();
        self.generate_frame(&mut transaction, RenderReasons::SCENE);
        self.send_transaction(transaction);

        let waiting_pipelines = self.frame_delayer.take_waiting_pipelines();

        self.send_to_constellation(
            EmbedderToConstellationMessage::NoLongerWaitingOnAsynchronousImageUpdates(
                waiting_pipelines,
            ),
        );

        self.frame_delayer.set_pending_frame(false);
        self.screenshot_taker
            .prepare_screenshot_requests_for_render(self)
    }

    fn serializable_image_data_to_image_data_maybe_caching(
        &mut self,
        key: ImageKey,
        data: SerializableImageData,
        is_animated_image: bool,
    ) -> ImageData {
        match data {
            SerializableImageData::Raw(shared_memory) => {
                let data = shared_memory.into_arc_vec();
                if is_animated_image {
                    self.animation_image_cache.insert(key, Arc::clone(&data));
                }
                ImageData::Raw(data)
            },
            SerializableImageData::External(image) => ImageData::External(image),
        }
    }

    pub(crate) fn update_images(&mut self, updates: SmallVec<[ImageUpdate; 1]>) {
        let mut txn = Transaction::new();
        for update in updates {
            match update {
                ImageUpdate::AddImage(key, description, data, is_animated_image) => {
                    let data = self.serializable_image_data_to_image_data_maybe_caching(
                        key,
                        data,
                        is_animated_image,
                    );
                    self.record.set_image(key, description, data.clone());
                    txn.add_image(key, description, data, None);
                },
                ImageUpdate::AddImages(bundle) => {
                    for (key, descriptor, data) in bundle.iter() {
                        let data = ImageData::new(data.to_vec());
                        self.record.set_image(key, descriptor, data.clone());
                        txn.add_image(key, descriptor, data, None);
                    }
                },
                ImageUpdate::DeleteImage(key) => {
                    txn.delete_image(key);
                    self.record.delete_image(key);
                    self.frame_delayer.delete_image(key);
                    self.animation_image_cache.remove(&key);
                },
                ImageUpdate::UpdateImage(key, desc, data, epoch) => {
                    if let Some(epoch) = epoch {
                        self.frame_delayer.update_image(key, epoch);
                    }
                    let data: ImageData = data.into();
                    self.record.update_image(key, desc, data.clone());
                    txn.update_image(key, desc, data, &DirtyRect::All)
                },
                ImageUpdate::UpdateImageForAnimation(image_key, desc) => {
                    let Some(image) =
                        animation_frame(&self.animation_image_cache, image_key, &desc)
                    else {
                        continue;
                    };
                    self.record.update_image(image_key, desc, image.clone());
                    txn.update_image(image_key, desc, image, &DirtyRect::All);
                },
            }
        }

        if self.frame_delayer.ready_to_generate_frame() {
            self.frame_delayer.set_pending_frame(false);
            self.generate_frame(&mut txn, RenderReasons::SCENE);
            let waiting_pipelines = self.frame_delayer.take_waiting_pipelines();

            self.send_to_constellation(
                EmbedderToConstellationMessage::NoLongerWaitingOnAsynchronousImageUpdates(
                    waiting_pipelines,
                ),
            );

            self.screenshot_taker
                .prepare_screenshot_requests_for_render(&*self);
        }

        self.send_transaction(txn);
    }

    pub(crate) fn delay_new_frames_for_canvas(
        &mut self,
        pipeline_id: PipelineId,
        canvas_epoch: Epoch,
        image_keys: Vec<ImageKey>,
    ) {
        self.frame_delayer
            .add_delay(pipeline_id, canvas_epoch, image_keys);
    }

    pub(crate) fn add_font(
        &mut self,
        font_key: FontKey,
        data: Arc<GenericSharedMemory>,
        index: u32,
    ) {
        // In single process mode, this avoids a copy, as it only clones the
        // GenericSharedMemory which has cheap clones.
        let data = Arc::unwrap_or_clone(data).into_arc_vec();
        self.add_to_known_fonts(webrender::AddFont::Raw(font_key, data, index));
    }

    pub(crate) fn add_system_font(&mut self, font_key: FontKey, native_handle: NativeFontHandle) {
        self.add_to_known_fonts(webrender::AddFont::Native(font_key, native_handle));
    }

    fn add_to_known_fonts(&mut self, font: webrender::AddFont) {
        if let Some(transaction) = self.fonts.add(font) {
            self.send_transaction(transaction);
        }
    }

    /// What [`crate::font_resources::new_font_keys`] takes the keys of this window from.
    pub(crate) fn fonts_of_the_window(&mut self) -> (IdNamespace, &mut KnownFonts) {
        (self.webrender_api.get_namespace_id(), &mut self.fonts)
    }

    pub(crate) fn add_font_instance(
        &mut self,
        instance_key: FontInstanceKey,
        font_key: FontKey,
        size: f32,
        font_instance_options: FontInstanceOptions,
        font_instance_platform_options: FontInstancePlatformOptions,
        variations: Vec<FontVariation>,
    ) {
        let variations = if pref!(layout_css_font_variations_enabled) {
            variations
        } else {
            vec![]
        };

        if let Some(transaction) = self.fonts.add_instance(
            instance_key,
            font_key,
            size,
            font_instance_options,
            font_instance_platform_options,
            variations,
        ) {
            self.send_transaction(transaction);
        }
    }

    pub(crate) fn remove_fonts(&mut self, keys: Vec<FontKey>, instance_keys: Vec<FontInstanceKey>) {
        if let Some(transaction) = self.fonts.remove(keys, instance_keys) {
            self.send_transaction(transaction);
        }
    }

    /// A content process has ended: its fonts go once none of its pages is here (#1501).
    pub(crate) fn fonts_of_an_ended_process(
        &mut self,
        pipelines: Vec<PipelineId>,
        keys: Vec<FontKey>,
        instance_keys: Vec<FontInstanceKey>,
    ) {
        self.fonts.process_ended(pipelines, keys, instance_keys);
        self.remove_fonts_of_ended_processes();
    }

    pub(crate) fn remove_fonts_of_ended_processes(&mut self) {
        let webviews = &self.webview_renderers;
        let ended = self.fonts.take_ended(|pipeline| {
            webviews
                .values()
                .any(|webview| webview.pipelines.contains_key(&pipeline))
        });
        for (keys, instance_keys) in ended {
            self.remove_fonts(keys, instance_keys);
        }
    }

    pub(crate) fn font_key_numbers_held(&self) -> usize {
        self.fonts.numbers_held()
    }

    pub(crate) fn set_viewport_description(
        &mut self,
        webview_id: WebViewId,
        viewport_description: ViewportDescription,
    ) {
        if let Some(webview) = self.webview_renderers.get_mut(&webview_id) {
            webview.set_viewport_description(viewport_description);
        }
    }

    pub(crate) fn handle_screenshot_readiness_reply(
        &self,
        webview_id: WebViewId,
        expected_epochs: FxHashMap<PipelineId, Epoch>,
    ) {
        self.screenshot_taker
            .handle_screenshot_readiness_reply(webview_id, expected_epochs, self);
    }

    pub(crate) fn add_webview(
        &mut self,
        webview: Box<dyn WebViewTrait>,
        viewport_details: ViewportDetails,
    ) {
        let property_binding_key = self.generate_property_binding_key();
        let bar_keys = self.generate_bar_keys();
        self.webview_renderers
            .entry(webview.id())
            .or_insert(WebViewRenderer::new(
                webview,
                viewport_details,
                self.embedder_to_constellation_sender.clone(),
                self.refresh_driver.clone(),
                self.webrender_document,
                property_binding_key,
                bar_keys,
                self.drawing.clone(),
            ));
    }

    pub(crate) fn remove_webview(&mut self, webview_id: WebViewId) {
        if self.take_webview(webview_id).is_none() {
            return warn!("Tried removing unknown WebView: {webview_id:?}");
        }
        // A process may have ended while its page was still in this `WebView`.
        self.remove_fonts_of_ended_processes();
    }

    /// Takes a `WebView` out of this painter, with what this painter holds of its pages alone.
    /// Screenshots of it that were asked for fail. The caller then removes the fonts of ended
    /// processes ([`Painter::remove_fonts_of_ended_processes`]), once a painter that it makes
    /// for the `WebView` has copied them.
    pub(crate) fn take_webview(&mut self, webview_id: WebViewId) -> Option<TakenWebView> {
        self.screenshot_taker
            .fail_requests_for_removed_webview(webview_id);
        let renderer = self.webview_renderers.remove(&webview_id)?;

        let mut display_lists = Vec::new();
        let mut embedded_pages = EmbeddedPages::default();
        let mut transaction = Transaction::new();
        for pipeline_id in renderer.pipelines.keys() {
            self.embedded_pages
                .move_page(pipeline_id.into(), &mut embedded_pages);
            if let Some((epoch, list)) = self.record.take_display_list(pipeline_id.into()) {
                display_lists.push((pipeline_id.into(), epoch, list));
            }
            transaction.remove_pipeline(pipeline_id.into());
        }
        self.send_transaction(transaction);

        self.send_root_pipeline_display_list();
        Some(TakenWebView {
            renderer,
            display_lists,
            embedded_pages,
        })
    }

    /// Stops the wait for canvas images of pages that have left this painter, which may end,
    /// and has their scripts told so. The painter that they are in draws them when they ask.
    pub(crate) fn stop_waiting_for(&mut self, pipelines: &FxHashSet<PipelineId>) {
        let waiting = self.frame_delayer.stop_waiting_for(pipelines);
        if !waiting.is_empty() {
            self.send_to_constellation(
                EmbedderToConstellationMessage::NoLongerWaitingOnAsynchronousImageUpdates(waiting),
            );
        }
    }

    /// Puts in a `WebView` that another painter of the same id has given up. Its pages are
    /// drawn from the display lists that came with it, at the size of this painter's context.
    pub(crate) fn put_webview(&mut self, taken: TakenWebView) {
        let TakenWebView {
            mut renderer,
            display_lists,
            mut embedded_pages,
        } = taken;
        let property_binding_key = self.generate_property_binding_key();
        renderer.move_to(
            self.refresh_driver.clone(),
            self.webrender_document,
            self.drawing.clone(),
            property_binding_key,
            self.generate_bar_keys(),
        );
        let size = self.rendering_context.size();
        let rect = Rect::from(Size2D::new(size.width as f32, size.height as f32)).to_box2d();
        renderer.set_rect(rect);
        renderer.webview.notify_viewport_updated();

        let mut transaction = Transaction::new();
        transaction.set_document_view(rect.to_i32());
        for (pipeline_id, epoch, list) in display_lists {
            embedded_pages.move_page(pipeline_id, &mut self.embedded_pages);
            self.record
                .set_display_list(pipeline_id, epoch, list.clone());
            transaction.set_display_list(epoch, (pipeline_id, list));
        }
        self.send_transaction(transaction);

        if self
            .animation_refresh_driver_observer
            .notify_animation_state_changed(&renderer)
        {
            self.refresh_driver
                .add_observer(self.animation_refresh_driver_observer.clone());
        }
        self.webview_renderers.insert(renderer.id, renderer);
        self.web_content_animator.schedule_timer_if_necessary();
        self.send_root_pipeline_display_list();
        self.set_needs_repaint(RepaintReason::Resize);
    }

    pub(crate) fn is_empty(&mut self) -> bool {
        self.webview_renderers.is_empty()
    }

    pub(crate) fn set_webview_hidden(
        &mut self,
        webview_id: WebViewId,
        hidden: bool,
    ) -> Result<(), UnknownWebView> {
        debug!("Setting WebView visiblity for {webview_id:?} to hidden={hidden}");
        let Some(webview_renderer) = self.webview_renderer_mut(webview_id) else {
            return Err(UnknownWebView(webview_id));
        };
        if !webview_renderer.set_hidden(hidden) {
            return Ok(());
        }
        self.send_root_pipeline_display_list();
        Ok(())
    }

    pub(crate) fn set_hidpi_scale_factor(
        &mut self,
        webview_id: WebViewId,
        new_scale_factor: Scale<f32, DeviceIndependentPixel, DevicePixel>,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return;
        };
        if !webview_renderer.set_hidpi_scale_factor(new_scale_factor) {
            return;
        }
        webview_renderer.webview.notify_viewport_updated();

        self.send_root_pipeline_display_list();
        self.set_needs_repaint(RepaintReason::Resize);
    }

    pub(crate) fn set_screen_size(
        &mut self,
        webview_id: WebViewId,
        new_size: Size2D<f32, DevicePixel>,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            return;
        };
        webview_renderer.set_screen_size(new_size);
    }

    /// Follows the rendering context, which has been resized to `new_size`.
    pub(crate) fn rendering_context_resized(&mut self, new_size: PhysicalSize<u32>) {
        let new_size = Size2D::new(new_size.width as f32, new_size.height as f32);
        let new_viewport_rect = Rect::from(new_size).to_box2d();
        for webview_renderer in self.webview_renderers.values_mut() {
            webview_renderer.set_rect(new_viewport_rect);
            webview_renderer.webview.notify_viewport_updated();
        }

        let mut transaction = Transaction::new();
        transaction.set_document_view(new_viewport_rect.to_i32());
        self.send_transaction(transaction);

        self.send_root_pipeline_display_list();
        self.set_needs_repaint(RepaintReason::Resize);
    }

    pub(crate) fn set_page_zoom(&mut self, webview_id: WebViewId, new_zoom: f32) {
        if let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) &&
            webview_renderer.set_page_zoom(Scale::new(new_zoom))
        {
            webview_renderer.webview.notify_viewport_updated();
        }
    }

    pub(crate) fn page_zoom(&self, webview_id: WebViewId) -> f32 {
        self.webview_renderers
            .get(&webview_id)
            .map(|webview_renderer| webview_renderer.page_zoom.get())
            .unwrap_or(1.)
    }

    pub(crate) fn notify_input_event(
        &mut self,
        webview_id: WebViewId,
        event: InputEventAndId,
    ) -> bool {
        let script_wait_timer = &self.script_wait_timer;
        self.webview_renderers
            .get_mut(&webview_id)
            .is_some_and(|webview_renderer| {
                match &event.event {
                    InputEvent::MouseMove(event) => {
                        // We only track the last mouse move position for non-touch events.
                        if !event.is_compatibility_event_for_touch {
                            let event_point = event
                                .point
                                .as_device_point(webview_renderer.device_pixels_per_page_pixel());
                            self.last_mouse_move_position = Some(event_point);
                        }
                    },
                    InputEvent::MouseLeftViewport(_) => {
                        self.last_mouse_move_position = None;
                    },
                    _ => {},
                }

                let sent = webview_renderer.notify_input_event(
                    &self.webrender_api,
                    &self.needs_repaint,
                    event,
                );
                // What is under a pointer on a scroll bar is not asked for its cursor.
                if webview_renderer.bar_pointer.has_the_pointer() {
                    self.last_mouse_move_position = None;
                }
                if let Some(wait) = webview_renderer.take_new_script_wait() {
                    script_wait_timer.schedule(wait);
                }
                sent
            })
    }

    pub(crate) fn notify_scroll_event(
        &mut self,
        webview_id: WebViewId,
        scroll: Scroll,
        point: WebViewPoint,
    ) {
        if let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) {
            webview_renderer.notify_scroll_event(scroll, point);
        }
    }

    pub(crate) fn adjust_pinch_zoom(
        &mut self,
        webview_id: WebViewId,
        pinch_zoom_delta: f32,
        center: DevicePoint,
    ) {
        if let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) {
            webview_renderer.adjust_pinch_zoom(pinch_zoom_delta, center);
        }
    }

    pub(crate) fn pinch_zoom(&self, webview_id: WebViewId) -> f32 {
        self.webview_renderers
            .get(&webview_id)
            .map(|webview_renderer| webview_renderer.pinch_zoom().zoom_factor().0)
            .unwrap_or(1.)
    }

    pub(crate) fn device_pixels_per_page_pixel(
        &self,
        webview_id: WebViewId,
    ) -> Scale<f32, CSSPixel, DevicePixel> {
        self.webview_renderers
            .get(&webview_id)
            .map(WebViewRenderer::device_pixels_per_page_pixel)
            .unwrap_or_default()
    }

    pub(crate) fn request_screenshot(
        &self,
        webview_id: WebViewId,
        rect: Option<WebViewRect>,
        callback: Box<dyn FnOnce(Result<RgbaImage, ScreenshotCaptureError>) + 'static>,
    ) {
        // A request between a loss and the renewal waits for the new WebRender.
        if self.drawing.has_ended() && !self.is_renewing() {
            self.screenshot_taker.fail_new_request(callback);
            // Nothing else may happen for a long time, and the callback waits for a turn.
            self.drawing.wake();
            return;
        }

        let Some(webview) = self.webview_renderers.get(&webview_id) else {
            return;
        };

        let rect = rect.map(|rect| rect.as_device_rect(webview.device_pixels_per_page_pixel()));
        self.screenshot_taker
            .request_screenshot(webview_id, rect, callback);
        self.send_to_constellation(EmbedderToConstellationMessage::RequestScreenshotReadiness(
            webview_id,
        ));
    }

    pub(crate) fn notify_input_event_handled(
        &mut self,
        webview_id: WebViewId,
        input_event_id: InputEventId,
        result: InputEventResult,
    ) {
        let Some(webview_renderer) = self.webview_renderers.get_mut(&webview_id) else {
            warn!("Handled input event for unknown webview: {webview_id}");
            return;
        };
        webview_renderer.notify_input_event_handled(&self.needs_repaint, input_event_id, result);
    }

    pub(crate) fn refresh_cursor(&self) {
        let Some(last_mouse_move_position) = self.last_mouse_move_position else {
            return;
        };

        let Some(hit_test_result) = Self::hit_test_at_point_with_api_and_document(
            &self.webrender_api,
            self.webrender_document,
            &self.drawing,
            last_mouse_move_position,
        )
        .first()
        .cloned() else {
            return;
        };

        if let Err(error) = self.embedder_to_constellation_sender.send(
            EmbedderToConstellationMessage::RefreshCursor(hit_test_result.pipeline_id),
        ) {
            warn!("Sending event to constellation failed ({:?}).", error);
        }
    }

    pub(crate) fn handle_new_webrender_frame_ready(&self, repaint_needed: bool) {
        if repaint_needed {
            self.refresh_cursor()
        }

        // A glide moves on when a frame is painted, also after one that looks like the last.
        if repaint_needed ||
            self.animation_callbacks_running() ||
            self.webview_renderers
                .values()
                .any(WebViewRenderer::scroll_glides_running)
        {
            self.set_needs_repaint(RepaintReason::NewWebRenderFrame);
        }

        // If we received a new frame and a repaint isn't necessary, it may be that this
        // is the last frame that was pending. In that case, trigger a manual repaint so
        // that the screenshot can be taken at the end of the repaint procedure.
        if !repaint_needed {
            self.screenshot_taker
                .maybe_trigger_paint_for_screenshot(self);
        }
    }

    pub(crate) fn webviews_needing_repaint(&self) -> Vec<WebViewId> {
        if self.needs_repaint() {
            self.webview_renderers
                .values()
                .map(|webview_renderer| webview_renderer.id)
                .collect()
        } else {
            Vec::new()
        }
    }

    pub(crate) fn scroll_trees_memory_usage(
        &self,
        ops: &mut malloc_size_of::MallocSizeOfOps,
    ) -> usize {
        self.webview_renderers
            .values()
            .map(|renderer| renderer.scroll_trees_memory_usage(ops))
            .sum::<usize>()
    }
}

/// How long a frame waits for the canvas images that belong to it, at most, when pages run in
/// processes of their own. After that it is drawn with the pictures that the canvases had before,
/// and the new ones are drawn when they come. The images come from other threads, at the word of a
/// page's process: a process that announces an image and does not send it must not stop the window,
/// which other pages share.
///
/// With every page in this process nobody can do that, and a frame waits as long as it takes: a
/// slow picture then holds a screenshot back, and is not missing from it.
const CANVAS_IMAGE_WAIT: Duration = Duration::from_secs(1);

/// A timer that wakes the event loop, so that [`Painter::perform_updates`] looks at how long a
/// frame has waited. At most one is under way.
struct CanvasImageTimer {
    event_loop_waker: Box<dyn EventLoopWaker>,
    timer_refresh_driver: Rc<TimerRefreshDriver>,
    scheduled: Arc<AtomicBool>,
}

impl CanvasImageTimer {
    fn schedule(&self, after: Duration) {
        if self.scheduled.swap(true, Ordering::Relaxed) {
            return;
        }
        let scheduled = self.scheduled.clone();
        let event_loop_waker = self.event_loop_waker.clone_box();
        self.timer_refresh_driver.queue_timer(
            after,
            Box::new(move || {
                scheduled.store(false, Ordering::Relaxed);
                event_loop_waker.wake();
            }),
        );
    }
}

/// Wakes the event loop, so that [`Painter::perform_updates`] looks at how long input has
/// waited for script or for a layout, or whether a held track of a scroll bar goes on.
struct ScriptWaitTimer {
    event_loop_waker: Box<dyn EventLoopWaker>,
    timer_refresh_driver: Rc<TimerRefreshDriver>,
}

impl ScriptWaitTimer {
    fn schedule(&self, after: Duration) {
        let event_loop_waker = self.event_loop_waker.clone_box();
        self.timer_refresh_driver
            .queue_timer(after, Box::new(move || event_loop_waker.wake()));
    }
}

/// A struct that is reponsible for delaying frame requests until all new canvas images
/// for a particular "update the rendering" call in the `ScriptThread` have been
/// sent to WebRender.
///
/// These images may be updated in WebRender asynchronously in the canvas task. A frame
/// is then requested if:
///
///  - The renderer has received a GenerateFrame message from a `ScriptThread`.
///  - All pending image updates have finished and have been noted in the [`FrameDelayer`], or,
///    when pages run in processes of their own, the frame has waited for them for
///    [`CANVAS_IMAGE_WAIT`].
#[derive(Default)]
pub(crate) struct FrameDelayer {
    /// The latest [`Epoch`] of canvas images that have been sent to WebRender. Note
    /// that this only records the `Epoch`s for canvases and only ones that are involved
    /// in "update the rendering".
    image_epochs: FxHashMap<ImageKey, Epoch>,
    /// A map of all pending canvas images
    pending_canvas_images: FxHashMap<ImageKey, Epoch>,
    /// The canvas images that a frame was drawn without, because they did not come in time. When
    /// one comes, it needs a frame of its own.
    late_canvas_images: FxHashMap<ImageKey, Epoch>,
    /// Whether or not we have a pending frame.
    pub(crate) pending_frame: bool,
    /// Since when we have a pending frame.
    pending_since: Option<Instant>,
    /// How long a pending frame waits for canvas images at most. `None`: until they are there.
    longest_wait: Option<Duration>,
    /// A list of pipelines that should be notified when we are no longer waiting for
    /// canvas images.
    waiting_pipelines: FxHashSet<PipelineId>,
}

impl FrameDelayer {
    /// `multiprocess`: whether pages run in processes of their own.
    fn new(multiprocess: bool) -> Self {
        Self {
            longest_wait: multiprocess.then_some(CANVAS_IMAGE_WAIT),
            ..Default::default()
        }
    }

    /// The delayer of a further painter of the same id: the same images are in its WebRender,
    /// and it waits for nothing yet.
    fn sibling(&self) -> Self {
        Self {
            image_epochs: self.image_epochs.clone(),
            longest_wait: self.longest_wait,
            ..Default::default()
        }
    }

    /// Returns those of `pipelines` that waited, and forgets them.
    fn stop_waiting_for(&mut self, pipelines: &FxHashSet<PipelineId>) -> Vec<PipelineId> {
        self.waiting_pipelines
            .extract_if(|pipeline| pipelines.contains(pipeline))
            .collect()
    }

    pub(crate) fn delete_image(&mut self, image_key: ImageKey) {
        self.image_epochs.remove(&image_key);
        self.pending_canvas_images.remove(&image_key);
        self.late_canvas_images.remove(&image_key);
    }

    pub(crate) fn update_image(&mut self, image_key: ImageKey, epoch: Epoch) {
        self.image_epochs.insert(image_key, epoch);
        if self
            .late_canvas_images
            .get(&image_key)
            .is_some_and(|late| *late <= epoch)
        {
            self.late_canvas_images.remove(&image_key);
            self.set_pending_frame(true);
        }
        let Entry::Occupied(entry) = self.pending_canvas_images.entry(image_key) else {
            return;
        };
        if *entry.get() <= epoch {
            entry.remove();
        }
    }

    pub(crate) fn add_delay(
        &mut self,
        pipeline_id: PipelineId,
        canvas_epoch: Epoch,
        image_keys: Vec<ImageKey>,
    ) {
        for image_key in image_keys.into_iter() {
            // If we've already seen the necessary epoch for this image, do not
            // start waiting for it.
            if self
                .image_epochs
                .get(&image_key)
                .is_some_and(|epoch_seen| *epoch_seen >= canvas_epoch)
            {
                continue;
            }
            self.pending_canvas_images.insert(image_key, canvas_epoch);
        }
        self.waiting_pipelines.insert(pipeline_id);
    }

    /// Whether it is time to request WebRender to build a frame. This is true
    /// when there is a frame pending to generate and the `Painter` is not waiting on
    /// any pending canvas results.
    pub(crate) fn ready_to_generate_frame(&self) -> bool {
        self.pending_frame && self.pending_canvas_images.is_empty()
    }

    pub(crate) fn set_pending_frame(&mut self, value: bool) {
        self.pending_frame = value;
        // What is asked for while a frame waits does not make it wait for longer.
        self.pending_since = value.then(|| self.pending_since.unwrap_or_else(Instant::now));
    }

    /// When a frame that waits for canvas images is to be drawn without them, if ever.
    fn deadline(&self) -> Option<Instant> {
        if self.pending_canvas_images.is_empty() {
            return None;
        }
        Some(self.pending_since? + self.longest_wait?)
    }

    /// Stop waiting for the pending canvas images, if a frame has waited for them until the
    /// [`Self::deadline`]. Returns whether that is so: the frame is then ready.
    fn give_up_on_late_images(&mut self, now: Instant) -> bool {
        if self.deadline().is_none_or(|deadline| now < deadline) {
            return false;
        }
        self.late_canvas_images
            .extend(self.pending_canvas_images.drain());
        true
    }

    pub(crate) fn take_waiting_pipelines(&mut self) -> Vec<PipelineId> {
        self.waiting_pipelines.drain().collect()
    }
}

/// The paint status of a particular pipeline in a [`Painter`]. This is used to trigger metrics
/// in script (via the constellation) when display lists are received.
///
/// See <https://w3c.github.io/paint-timing/#first-contentful-paint>.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PaintMetricState {
    /// The painter is still waiting to process a display list which triggers this metric.
    Waiting,
    /// The painter has processed the display list which will trigger this event, marked the Servo
    /// instance ready to paint, and is waiting for the given epoch to actually be rendered.
    /// Carries the paint timing info of the display list that triggered this metric.
    Seen(
        WebRenderEpoch,
        bool, /* first_reflow */
        PaintTimingInfo,
    ),
    /// The metric has been sent to the constellation and no more work needs to be done.
    Sent,
}

/// Whether `glGetError` says that the context is lost: `GL_CONTEXT_LOST`, which `gleam` does not
/// name.
fn is_loss(error: gleam::gl::GLenum) -> bool {
    error == 0x0507
}

/// Hook implementation to boost webrender thread priority.
struct BoostWebRenderThread;
/// How many scenes the scene builders of this process have built, for tests of what needs a
/// new frame and no new scene.
pub(crate) static SCENES_BUILT: AtomicUsize = AtomicUsize::new(0);

/// The hooks of the scene builder, which owns them: so this hears of its end (#968).
struct SceneBuilderThreadHooks(DrawingWatch);

impl Drop for SceneBuilderThreadHooks {
    fn drop(&mut self) {
        self.0.end_if_panicking();
    }
}

impl RenderBackendHooks for BoostWebRenderThread {
    fn init_thread(&self) {
        servo_base::threadboost::boost_thread(ThreadPriority::Elevated, BoostAffinity::Boost);
    }
}

impl SceneBuilderHooks for SceneBuilderThreadHooks {
    fn register(&self) {
        servo_base::threadboost::boost_thread(ThreadPriority::Elevated, BoostAffinity::Boost);
    }

    fn pre_scene_build(&self) {}

    fn pre_scene_swap(&self) {}

    fn post_scene_swap(
        &self,
        _document_id: &Vec<DocumentId>,
        _info: webrender::PipelineInfo,
        _schedule_frame: bool,
    ) {
        SCENES_BUILT.fetch_add(1, Ordering::Relaxed);
    }

    fn post_resource_update(&self, _document_ids: &Vec<DocumentId>) {}

    fn post_empty_scene_build(&self) {}

    fn poke(&self) {}

    fn deregister(&self) {}
}

/// The pixels of an animated image for the frame that `descriptor` describes. `None` if there is
/// no such image, or if the frame does not lie within it: a content process says where the frame
/// is, and only the painter knows how long the image is.
fn animation_frame(
    images: &FxHashMap<ImageKey, Arc<Vec<u8>>>,
    key: ImageKey,
    descriptor: &ImageDescriptor,
) -> Option<ImageData> {
    let Some(image) = images.get(&key) else {
        error!("Could not find image key in image cache.");
        return None;
    };
    if let Err(reason) = check_image_descriptor(descriptor, image.len()) {
        error!("Leaving out a frame of an animated image: {reason}");
        return None;
    }
    Some(ImageData::new_shared(image.clone()))
}

#[cfg(test)]
mod tests {
    use servo_base::id::TEST_PIPELINE_ID;
    use webrender_api::{IdNamespace, ImageDescriptorFlags, ImageFormat};

    use super::*;

    struct NoWake;

    impl EventLoopWaker for NoWake {
        fn clone_box(&self) -> Box<dyn EventLoopWaker> {
            Box::new(NoWake)
        }

        fn wake(&self) {}
    }

    #[test]
    fn a_scene_builder_that_panics_ends_drawing() {
        let drawing = DrawingWatch::new(Box::new(NoWake));
        let hooks = SceneBuilderThreadHooks(drawing.clone());
        let thread = std::thread::spawn(move || {
            let _hooks = hooks;
            panic!("the scene builder ends");
        });
        assert!(thread.join().is_err());
        assert!(drawing.has_ended());
    }

    #[test]
    fn a_frame_of_an_animation_lies_within_its_image() {
        // Two frames of 2 by 2 pixels.
        let key = ImageKey::new(IdNamespace(1), 1);
        let images = FxHashMap::from_iter([(key, Arc::new(vec![0; 32]))]);
        let has_frame_at = |key, offset| {
            let mut descriptor =
                ImageDescriptor::new(2, 2, ImageFormat::BGRA8, ImageDescriptorFlags::empty());
            descriptor.offset = offset;
            animation_frame(&images, key, &descriptor).is_some()
        };
        assert!(has_frame_at(key, 0));
        assert!(has_frame_at(key, 16));
        assert!(!has_frame_at(key, 17));
        assert!(!has_frame_at(key, -1));
        assert!(!has_frame_at(ImageKey::new(IdNamespace(1), 2), 0));
    }

    /// A delayer with a frame that waits for the image `key`, of epoch 2.
    fn delayer_waiting_for(key: ImageKey, multiprocess: bool) -> FrameDelayer {
        let mut delayer = FrameDelayer::new(multiprocess);
        delayer.add_delay(TEST_PIPELINE_ID, Epoch(2), vec![key]);
        delayer.set_pending_frame(true);
        assert!(!delayer.ready_to_generate_frame());
        delayer
    }

    #[test]
    fn a_frame_waits_for_a_canvas_image_for_a_second_and_not_longer() {
        assert_eq!(CANVAS_IMAGE_WAIT, Duration::from_secs(1));
        let key = ImageKey::new(IdNamespace(1), 1);
        let mut delayer = delayer_waiting_for(key, true);
        let since = delayer.pending_since.expect("a frame waits");
        let after = |milliseconds| since + Duration::from_millis(milliseconds);

        assert!(!delayer.give_up_on_late_images(after(999)));
        assert!(!delayer.ready_to_generate_frame());

        // More of the same does not put it off.
        let other = ImageKey::new(IdNamespace(1), 2);
        delayer.add_delay(TEST_PIPELINE_ID, Epoch(3), vec![key, other]);
        delayer.set_pending_frame(true);
        assert_eq!(delayer.deadline(), Some(after(1000)));

        assert!(delayer.give_up_on_late_images(after(1000)));
        assert!(delayer.ready_to_generate_frame());
        assert_eq!(delayer.take_waiting_pipelines(), vec![TEST_PIPELINE_ID]);

        // The next frame has a second of its own.
        delayer.set_pending_frame(false);
        assert_eq!(delayer.pending_since, None);
        assert!(!delayer.give_up_on_late_images(after(5000)));
    }

    #[test]
    fn with_every_page_in_one_process_a_frame_waits_until_the_image_is_there() {
        let key = ImageKey::new(IdNamespace(1), 1);
        let mut delayer = delayer_waiting_for(key, false);
        let since = delayer.pending_since.expect("a frame waits");

        assert_eq!(delayer.deadline(), None);
        assert!(!delayer.give_up_on_late_images(since + Duration::from_secs(3600)));
        assert!(!delayer.ready_to_generate_frame());

        delayer.update_image(key, Epoch(2));
        assert!(delayer.ready_to_generate_frame());
    }

    /// Says when it was woken.
    #[derive(Clone)]
    struct WakeTimes(crossbeam_channel::Sender<Instant>);

    impl EventLoopWaker for WakeTimes {
        fn clone_box(&self) -> Box<dyn EventLoopWaker> {
            Box::new(self.clone())
        }

        fn wake(&self) {
            let _ = self.0.send(Instant::now());
        }
    }

    #[test]
    fn the_timer_of_a_wait_wakes_the_event_loop_once_for_each_wait() {
        const AFTER: Duration = Duration::from_millis(200);
        let (sender, wakes) = crossbeam_channel::unbounded();
        let next_wake = || wakes.recv_timeout(Duration::from_secs(30));
        let timer = CanvasImageTimer {
            event_loop_waker: Box::new(WakeTimes(sender)),
            timer_refresh_driver: Rc::new(TimerRefreshDriver::default()),
            scheduled: Default::default(),
        };

        // The thread of the timers is held up until both calls are made, so that the second one
        // surely comes while the first timer is under way.
        let (release, held) = crossbeam_channel::bounded::<()>(0);
        timer.timer_refresh_driver.queue_timer(
            Duration::ZERO,
            Box::new(move || {
                let _ = held.recv();
            }),
        );
        let start = Instant::now();
        timer.schedule(AFTER);
        timer.schedule(Duration::ZERO);
        drop(release);
        let first = next_wake().expect("the first wait ends");
        assert!(first >= start + AFTER, "woken too early");

        // The next wait has a timer of its own.
        let start = Instant::now();
        timer.schedule(AFTER);
        let second = next_wake().expect("the second wait ends");
        assert!(second >= start + AFTER, "woken too early");

        // This ends the thread of the timers.
        drop(timer);
        assert!(wakes.try_recv().is_err(), "two waits, two wakes");
    }

    #[test]
    fn a_canvas_image_that_comes_late_is_drawn() {
        let key = ImageKey::new(IdNamespace(1), 1);
        let late = || {
            let mut delayer = delayer_waiting_for(key, true);
            let deadline = delayer.deadline().expect("a frame waits");
            assert!(delayer.give_up_on_late_images(deadline));
            delayer.set_pending_frame(false);
            delayer
        };
        let mut delayer = late();
        delayer.update_image(key, Epoch(1));
        assert!(!delayer.ready_to_generate_frame(), "an older picture");
        delayer.update_image(key, Epoch(2));
        assert!(delayer.ready_to_generate_frame());

        // Once.
        delayer.set_pending_frame(false);
        delayer.update_image(key, Epoch(3));
        assert!(!delayer.ready_to_generate_frame());

        // One that is deleted does not come any more.
        let mut delayer = late();
        delayer.delete_image(key);
        delayer.update_image(key, Epoch(2));
        assert!(!delayer.ready_to_generate_frame());
    }
}
