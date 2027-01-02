/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::HashMap;
use std::env;
use std::fs::create_dir_all;
use std::rc::Rc;
#[cfg(feature = "webgl")]
use std::sync::Arc;
#[cfg(feature = "webgl")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "webgl")]
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bitflags::bitflags;
use crossbeam_channel::Sender;
use dpi::PhysicalSize;
use embedder_traits::{
    EventLoopWaker, InputEventAndId, InputEventId, InputEventResult, PipelineRect,
    ScreenshotCaptureError, Scroll, ScrollBarStyle, ShutdownState, ViewportDetails, WebViewPoint,
    WebViewRect,
};
use euclid::{Scale, Size2D};
use image::RgbaImage;
use log::{debug, warn};
use paint_api::rendering_context::RenderingContext;
use paint_api::{
    PaintMessage, PaintProxy, PainterSurfmanDetails, PainterSurfmanDetailsMap,
    WebRenderExternalImageIdManager, WebViewTrait, image_keys_in_a_batch,
};
use profile_traits::mem::{
    ProcessReports, ProfilerRegistration, Report, ReportKind, perform_memory_report,
};
use profile_traits::path;
use profile_traits::time::{self as profile_time};
use servo_base::generic_channel::{self, GenericSender, RoutedReceiver};
use servo_base::id::{PainterId, PipelineId, WebViewId};
#[cfg(feature = "webgl")]
use servo_canvas_traits::webgl::{WebGLContextId, WebGLThreads};
use servo_config::pref;
use servo_constellation_traits::EmbedderToConstellationMessage;
use servo_geometry::DeviceIndependentPixel;
use style_traits::CSSPixel;
#[cfg(feature = "webgl")]
use surfman::Device;
#[cfg(feature = "webgl")]
use surfman::chains::SwapChains;
#[cfg(feature = "webgl")]
use webgl::WebGLComm;
#[cfg(feature = "webgl")]
use webgl::webgl_thread::WebGLContextBusyMap;
#[cfg(feature = "webgpu")]
use webgpu::canvas_context::WebGpuExternalImageMap;
use webrender::{CaptureBits, MemoryReport};
use webrender_api::units::{DevicePixel, DevicePoint, DeviceRect, DeviceVector2D};
use webrender_api::{FontInstanceKey, FontKey, ImageKey};
#[cfg(feature = "webxr")]
use webxr::WebXrRegistry;

use crate::InitialPaintState;
use crate::font_resources::new_font_keys;
use crate::painter::Painter;
use crate::webview_renderer::UnknownWebView;

/// An option to control what kind of WebRender debugging is enabled while Servo is running.
#[derive(Copy, Clone)]
pub enum WebRenderDebugOption {
    Profiler,
    TextureCacheDebug,
    RenderTargetDebug,
}

/// Keeps track of all webgl related elements
#[cfg(feature = "webgl")]
pub struct WebGLPaint {
    /// A [`HashMap`] of `WebGLContextId` to a usage count. This count indicates when
    /// WebRender is still rendering the context. This is used to ensure properly clean
    /// up of all Surfman `Surface`s.
    pub(crate) busy_webgl_contexts_map: WebGLContextBusyMap,

    /// Set once: the WebGL thread makes and restores no more contexts.
    no_more_contexts: Arc<AtomicBool>,

    /// The [`WebGLThreads`] for this renderer.
    webgl_threads: WebGLThreads,

    /// A [`JoinHandle`] for joining the WebGL thread once the exit message is sent.
    webgl_join_handle: Cell<Option<JoinHandle<()>>>,

    /// The shared [`SwapChains`] used by [`WebGLThreads`] for this renderer.
    pub(crate) swap_chains: SwapChains<WebGLContextId, Device>,
}

#[cfg(feature = "webgl")]
impl WebGLPaint {
    fn shutdown(&self) {
        self.webgl_threads.exit();
        if let Some(webgl_join_handle) = self.webgl_join_handle.take() &&
            webgl_join_handle.join().is_err()
        {
            warn!("Could not join WebGLThread.");
        }
    }
}

/// Callbacks to the embedder that wait for [`Paint`] to no longer be borrowed, so that they can
/// call back into Servo. See [`Paint::take_pending_callbacks`].
pub(crate) type PendingCallbacks = Rc<RefCell<Vec<Box<dyn FnOnce()>>>>;

/// [`Paint`] is Servo's rendering subsystem. It has a few responsibilities:
///
/// 1. Maintain a WebRender instance for each [`RenderingContext`] that Servo knows about.
///    [`RenderingContext`]s are per-`WebView`, but more than one `WebView` can use the same
///    [`RenderingContext`]. This allows multiple `WebView`s to share the same WebRender
///    instance which is more efficient. This is useful for tabbed web browsers.
/// 2. Receive display lists from the layout of all of the currently active `Pipeline`s
///    (frames). These display lists are sent to WebRender, and new frames are generated.
///    Once the frame is ready the [`Painter`] for the WebRender instance will ask libservo
///    to inform the embedder that a new frame is ready so that it can trigger a paint.
/// 3. Drive animation and animation callback updates. Animation updates should ideally be
///    coordinated with the system vsync signal, so the `RefreshDriver` is exposed in the
///    API to allow the embedder to do this. The [`Painter`] then asks its `WebView`s to
///    update their rendering, which triggers layouts.
/// 4. Eagerly handle scrolling and touch events. In order to avoid latency when handling
///    these kind of actions, each [`Painter`] will eagerly process touch events and
///    perform panning and zooming operations on their WebRender contents -- informing the
///    WebView contents asynchronously.
///
/// `Paint` and all of its contained structs should **never** block on the Constellation,
/// because sometimes the Constellation blocks on us.
pub struct Paint {
    /// When graphics devices were lost, for all windows: they share a driver.
    device_losses: RefCell<Vec<Instant>>,

    /// Whether the processor has taken over from a lost device: `Some(true)` until the
    /// embedder has been told, which happens once.
    moved_to_processor: Cell<Option<bool>>,

    /// All of the [`Painters`] for this [`Paint`]. Each [`Painter`] handles painting to
    /// a single [`RenderingContext`].
    painters: Vec<Rc<RefCell<Painter>>>,

    /// See [`PendingCallbacks`].
    pub(crate) pending_callbacks: PendingCallbacks,

    /// Set when a painter's drawing has ended and the embedder has not been told.
    drawing_stopped: Cell<bool>,

    /// A [`PaintProxy`] which can be used to allow other parts of Servo to communicate
    /// with this [`Paint`].
    pub(crate) paint_proxy: PaintProxy,

    /// An [`EventLoopWaker`] used to wake up the main embedder event loop when the renderer needs
    /// to run.
    pub(crate) event_loop_waker: Box<dyn EventLoopWaker>,

    /// Tracks whether we are in the process of shutting down, or have shut down and
    /// should shut down `Paint`. This is shared with the `Servo` instance.
    shutdown_state: Rc<Cell<ShutdownState>>,

    /// What the system wishes of the scroll bars, for the painters of all windows.
    pub(crate) scroll_bar_style: Rc<Cell<ScrollBarStyle>>,

    /// The port on which we receive messages.
    paint_receiver: RoutedReceiver<PaintMessage>,

    /// The channel on which messages can be sent to the constellation.
    pub(crate) embedder_to_constellation_sender: Sender<EmbedderToConstellationMessage>,

    /// The [`WebRenderExternalImageIdManager`] used to generate new `ExternalImageId`s.
    webrender_external_image_id_manager: WebRenderExternalImageIdManager,

    /// A [`HashMap`] of [`PainterId`] to the Surfaman types (`Device`, `Adapter`) that
    /// are specific to a particular [`Painter`].
    pub(crate) painter_surfman_details_map: PainterSurfmanDetailsMap,

    #[cfg(feature = "webgl")]
    /// Keeps track of all webgl related elements.
    pub(crate) webgl_paint: WebGLPaint,

    /// The channel on which messages can be sent to the time profiler.
    time_profiler_chan: profile_time::ProfilerChan,

    /// A handle to the memory profiler which will automatically unregister
    /// when it's dropped.
    _mem_profiler_registration: ProfilerRegistration,

    /// Some XR devices want to run on the main thread.
    #[cfg(feature = "webxr")]
    webxr_main_thread: RefCell<webxr::MainThreadRegistry>,

    /// An map of external images shared between all `WebGpuExternalImages`.
    #[cfg(feature = "webgpu")]
    webgpu_image_map: std::cell::OnceCell<WebGpuExternalImageMap>,
}

/// Why we need to be repainted. This is used for debugging.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct RepaintReason(u8);

bitflags! {
    impl RepaintReason: u8 {
        /// We're performing the single repaint in headless mode.
        const ReadyForScreenshot = 1 << 0;
        /// We're performing a repaint to run an animation.
        const ChangedAnimationState = 1 << 1;
        /// A new WebRender frame has arrived.
        const NewWebRenderFrame = 1 << 2;
        /// The window has been resized and will need to be synchronously repainted.
        const Resize = 1 << 3;
        /// A fling has started and a repaint needs to happen to process the animation.
        const StartedFlinging = 1 << 4;
        /// A blinking text caret requires a redraw.
        const BlinkingCaret = 1 << 5;
        /// The observers of the refresh driver wait for a paint after the next frame start.
        const FrameStart = 1 << 6;
    }
}

impl Paint {
    pub fn new(state: InitialPaintState) -> Rc<RefCell<Self>> {
        let registration = state.mem_profiler_chan.prepare_memory_reporting(
            "paint".into(),
            state.paint_proxy.clone(),
            PaintMessage::CollectMemoryReport,
        );

        let webrender_external_image_id_manager = WebRenderExternalImageIdManager::default();
        let painter_surfman_details_map = PainterSurfmanDetailsMap::default();
        // A context that the WebGL thread gives up by itself: a call of the driver failed, or
        // the context has met a reset.
        #[cfg(feature = "webgl")]
        let constellation = state.embedder_to_constellation_sender.clone();
        #[cfg(feature = "webgl")]
        let tell_of_lost = move |lost| {
            if let Err(error) =
                constellation.send(EmbedderToConstellationMessage::WebGLContextsLost(lost))
            {
                warn!("Could not tell of lost WebGL contexts: {error:?}");
            }
        };
        #[cfg(feature = "webgl")]
        let WebGLComm {
            webgl_threads,
            swap_chains,
            busy_webgl_context_map,
            no_more_contexts,
            #[cfg(feature = "webxr")]
            webxr_layer_grand_manager,
            join_handle: webgl_join_handle,
        } = WebGLComm::new(
            state.paint_proxy.cross_process_paint_api.clone(),
            webrender_external_image_id_manager.clone(),
            painter_surfman_details_map.clone(),
            tell_of_lost,
        );

        // Create the WebXR main thread.
        #[cfg(feature = "webxr")]
        let mut webxr_main_thread = webxr::MainThreadRegistry::new(
            state.event_loop_waker.clone(),
            webxr_layer_grand_manager,
        )
        .expect("Failed to create WebXR device registry");
        #[cfg(feature = "webxr")]
        webxr_main_thread.register_fallback(webxr::inline::InlineDiscovery);

        #[cfg(feature = "webgl")]
        let webgl_paint = WebGLPaint {
            busy_webgl_contexts_map: busy_webgl_context_map,
            no_more_contexts,
            webgl_threads,
            webgl_join_handle: Cell::new(Some(webgl_join_handle)),
            swap_chains,
        };
        Rc::new(RefCell::new(Paint {
            painters: Default::default(),
            device_losses: Default::default(),
            moved_to_processor: Default::default(),
            pending_callbacks: Default::default(),
            drawing_stopped: Default::default(),
            paint_proxy: state.paint_proxy,
            event_loop_waker: state.event_loop_waker,
            shutdown_state: state.shutdown_state,
            scroll_bar_style: Default::default(),
            paint_receiver: state.receiver,
            embedder_to_constellation_sender: state.embedder_to_constellation_sender.clone(),
            webrender_external_image_id_manager,
            #[cfg(feature = "webgl")]
            webgl_paint,
            time_profiler_chan: state.time_profiler_chan,
            _mem_profiler_registration: registration,
            painter_surfman_details_map,
            #[cfg(feature = "webxr")]
            webxr_main_thread: RefCell::new(webxr_main_thread),
            #[cfg(feature = "webgpu")]
            webgpu_image_map: Default::default(),
        }))
    }

    #[cfg(feature = "webxr")]
    pub fn register_webxr_registry(&self, registry: Box<dyn WebXrRegistry>) {
        let mut webxr_main_thread = self.webxr_main_thread.borrow_mut();
        registry.register(&mut webxr_main_thread)
    }

    pub fn register_rendering_context(
        &mut self,
        rendering_context: Rc<dyn RenderingContext>,
    ) -> PainterId {
        if let Some(painter_id) = self.painters.iter().find_map(|painter| {
            let painter = painter.borrow();
            if Rc::ptr_eq(&painter.rendering_context, &rendering_context) {
                Some(painter.painter_id)
            } else {
                None
            }
        }) {
            return painter_id;
        }

        let painter = Painter::new(rendering_context.clone(), self);
        let painter_id = painter.painter_id;
        self.painters.push(Rc::new(RefCell::new(painter)));

        // These are only used to serve WebGL external images, which handles their
        // absence from the map
        let Some(connection) = rendering_context.connection() else {
            warn!("The rendering context has no surfman connection, WebGL will be unavailable");
            return painter_id;
        };
        let Some(adapter) = rendering_context.adapter() else {
            warn!("Could not retrieve surfman adapter, WebGL will be unavailable");
            return painter_id;
        };

        self.painter_surfman_details_map.insert(
            painter_id,
            PainterSurfmanDetails {
                connection,
                adapter,
            },
        );

        painter_id
    }

    /// Puts the connection and adapter of a renewed context in place of the old ones, or
    /// WebGL would open the old adapter again. Says whether there are any.
    ///
    /// The device for contexts that are made from now on is dropped. Where WebGL outlives the
    /// renewal, each context that there is keeps its own and goes on. Elsewhere they are on the
    /// device that is lost, and go: their pages are told.
    pub(crate) fn replace_surfman_details(
        &self,
        painter_id: PainterId,
        rendering_context: &Rc<dyn RenderingContext>,
    ) -> bool {
        // In place before the WebGL thread is asked: what it does from then on, a restore of a
        // lost context among it, is on the new adapter.
        self.painter_surfman_details_map.remove(painter_id);
        let replaced = match (rendering_context.connection(), rendering_context.adapter()) {
            (Some(connection), Some(adapter)) => {
                self.painter_surfman_details_map.insert(
                    painter_id,
                    PainterSurfmanDetails {
                        connection,
                        adapter,
                    },
                );
                true
            },
            _ => false,
        };
        // The WebGL thread keeps a device for each painter.
        #[cfg(feature = "webgl")]
        match self
            .webgl_paint
            .webgl_threads
            .clear_painter_resources(painter_id, !rendering_context.webgl_outlives_renewal())
        {
            Some(lost) if !lost.is_empty() => {
                if let Err(error) = self
                    .embedder_to_constellation_sender
                    .send(EmbedderToConstellationMessage::WebGLContextsLost(lost))
                {
                    warn!("Could not tell of lost WebGL contexts: {error:?}");
                }
            },
            Some(_) => {},
            None => warn!("Could not clear {painter_id:?} resources in WebGLThread"),
        }

        replaced
    }

    fn remove_painter(&mut self, removed: &Rc<RefCell<Painter>>) {
        let painter_id = removed.borrow().painter_id;
        if self.painters.iter().any(|painter| {
            !Rc::ptr_eq(painter, removed) && painter.borrow().painter_id == painter_id
        }) {
            // What is kept by id is the others' too.
            self.painters
                .retain(|painter| !Rc::ptr_eq(painter, removed));
            return;
        }

        // The shared details map must be removed first in order to avoid the creation of new
        // devices after `clear_painter_resources` is called.
        self.painter_surfman_details_map.remove(painter_id);

        #[cfg(feature = "webgl")]
        if self
            .webgl_paint
            .webgl_threads
            .clear_painter_resources(painter_id, false)
            .is_none()
        {
            warn!("Could not clear {painter_id:?} resources in WebGLThread");
        }

        // This is called last so that the surfman `Device` is dropped on this thread.
        self.painters
            .retain(|painter| !Rc::ptr_eq(painter, removed));
    }

    /// The painter that has this `WebView`; of one that none has, the first of its id.
    fn holder(&self, webview_id: WebViewId) -> Option<&Rc<RefCell<Painter>>> {
        let painter_id = PainterId::from(webview_id);
        self.painters
            .iter()
            .find(|painter| painter.borrow().webview_renderers.contains_key(&webview_id))
            .or_else(|| {
                self.painters
                    .iter()
                    .find(|painter| painter.borrow().painter_id == painter_id)
            })
    }

    pub(crate) fn maybe_painter_of<'a>(
        &'a self,
        webview_id: WebViewId,
    ) -> Option<Ref<'a, Painter>> {
        self.holder(webview_id).map(|painter| painter.borrow())
    }

    fn maybe_painter_of_mut<'a>(&'a self, webview_id: WebViewId) -> Option<RefMut<'a, Painter>> {
        self.holder(webview_id).map(|painter| painter.borrow_mut())
    }

    fn painter_of<'a>(&'a self, webview_id: WebViewId) -> Ref<'a, Painter> {
        self.maybe_painter_of(webview_id)
            .expect("painter_id not found")
    }

    fn painter_of_mut<'a>(&'a self, webview_id: WebViewId) -> RefMut<'a, Painter> {
        self.maybe_painter_of_mut(webview_id)
            .expect("painter_id not found")
    }

    /// Every painter of this id: there is more than one once a `WebView` has moved.
    fn painters_of<'a>(
        &'a self,
        painter_id: PainterId,
    ) -> impl Iterator<Item = RefMut<'a, Painter>> {
        self.painters
            .iter()
            .map(|painter| painter.borrow_mut())
            .filter(move |painter| painter.painter_id == painter_id)
    }

    pub(crate) fn maybe_painter<'a>(&'a self, painter_id: PainterId) -> Option<Ref<'a, Painter>> {
        self.painters
            .iter()
            .map(|painter| painter.borrow())
            .find(|painter| painter.painter_id == painter_id)
    }

    pub(crate) fn painter<'a>(&'a self, painter_id: PainterId) -> Ref<'a, Painter> {
        self.maybe_painter(painter_id)
            .expect("painter_id not found")
    }

    pub fn painter_id(&self) -> PainterId {
        self.painters[0].borrow().painter_id
    }

    pub fn rendering_context_size(&self, painter_id: PainterId) -> Size2D<u32, DevicePixel> {
        self.painter(painter_id).rendering_context.size2d()
    }

    #[cfg(feature = "webgl")]
    pub fn webgl_threads(&self) -> WebGLThreads {
        self.webgl_paint.webgl_threads.clone()
    }

    pub fn webrender_external_image_id_manager(&self) -> WebRenderExternalImageIdManager {
        self.webrender_external_image_id_manager.clone()
    }

    pub fn webxr_running(&self) -> bool {
        #[cfg(feature = "webxr")]
        {
            self.webxr_main_thread.borrow().running()
        }
        #[cfg(not(feature = "webxr"))]
        {
            false
        }
    }

    #[cfg(feature = "webxr")]
    pub fn webxr_main_thread_registry(&self) -> webxr_api::Registry {
        self.webxr_main_thread.borrow().registry()
    }

    #[cfg(feature = "webgpu")]
    pub fn webgpu_image_map(&self) -> WebGpuExternalImageMap {
        self.webgpu_image_map.get_or_init(Default::default).clone()
    }

    pub fn webviews_needing_repaint(&self) -> Vec<WebViewId> {
        self.painters
            .iter()
            .flat_map(|painter| painter.borrow().webviews_needing_repaint())
            .collect()
    }

    pub fn finish_shutting_down(&self) {
        // Drain paint port, sometimes messages contain channels that are blocking
        // another thread from finishing (i.e. SetFrameTree).
        while self.paint_receiver.try_recv().is_ok() {}

        #[cfg(feature = "webgl")]
        self.webgl_paint.shutdown();

        // Tell the profiler, memory profiler, and scrolling timer to shut down.
        if let Some((sender, receiver)) = generic_channel::channel() {
            self.time_profiler_chan
                .send(profile_time::ProfilerMsg::Exit(sender));
            let _ = receiver.recv();
        }
    }

    fn handle_browser_message(&self, msg: PaintMessage) {
        trace_msg_from_constellation!(msg, "{msg:?}");

        match self.shutdown_state() {
            ShutdownState::NotShuttingDown => {},
            ShutdownState::ShuttingDown => {
                self.handle_browser_message_while_shutting_down(msg);
                return;
            },
            ShutdownState::FinishedShuttingDown => {
                // Messages to Paint are ignored after shutdown is complete.
                return;
            },
        }

        match msg {
            PaintMessage::CollectMemoryReport(sender) => {
                self.collect_memory_report(sender);
            },
            PaintMessage::ChangeRunningAnimationsState(
                webview_id,
                pipeline_id,
                animation_state,
            ) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.change_running_animations_state(
                        webview_id,
                        pipeline_id,
                        animation_state,
                    );
                }
            },
            PaintMessage::SetFrameTreeForWebView(webview_id, frame_tree) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.set_frame_tree_for_webview(&frame_tree);
                }
            },
            PaintMessage::SetThrottled(webview_id, pipeline_id, throttled) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.set_throttled(webview_id, pipeline_id, throttled);
                }
            },
            PaintMessage::PipelineExited(webview_id, pipeline_id, pipeline_exit_source) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.notify_pipeline_exited(webview_id, pipeline_id, pipeline_exit_source);
                }
            },
            PaintMessage::NewWebRenderFrameReady(..) => {
                unreachable!("New WebRender frames should be handled in the caller.");
            },
            PaintMessage::SendInitialTransaction(webview_id, pipeline_id) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.send_initial_pipeline_transaction(webview_id, pipeline_id);
                }
            },
            PaintMessage::ScrollNodeToOffset(
                webview_id,
                pipeline_id,
                offset,
                external_scroll_id,
            ) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.scroll_node_to_offset(
                        webview_id,
                        pipeline_id,
                        offset,
                        external_scroll_id,
                    );
                }
            },
            PaintMessage::ScrollNodeByKey(
                webview_id,
                pipeline_id,
                scroll_id,
                delta,
                repeat,
                glide,
            ) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.scroll_node_by_key(
                        webview_id,
                        pipeline_id,
                        scroll_id,
                        delta,
                        repeat,
                        glide,
                    );
                }
            },
            PaintMessage::SmoothScrollNode(webview_id, pipeline_id, scroll_id, offset, glide) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.smooth_scroll_node(webview_id, pipeline_id, scroll_id, offset, glide);
                }
            },
            PaintMessage::StopScrollGlide(webview_id, pipeline_id, scroll_id, offset) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.stop_scroll_glide(webview_id, pipeline_id, scroll_id, offset);
                }
            },
            PaintMessage::ScrollViewportByKey(webview_id, delta, repeat, glide) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.scroll_viewport_by_key(webview_id, delta, repeat, glide);
                }
            },
            PaintMessage::UpdateEpoch {
                webview_id,
                pipeline_id,
                epoch,
            } => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.update_epoch(webview_id, pipeline_id, epoch);
                }
            },
            PaintMessage::UpdateProperties {
                webview_id,
                pipeline_id,
                list_number,
                update,
            } => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.update_properties(webview_id, pipeline_id, list_number, update);
                }
            },
            PaintMessage::SendDisplayList {
                webview_id,
                display_list_descriptor,
                display_list_info_receiver,
                display_list_data_receiver,
            } => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.handle_new_display_list(
                        webview_id,
                        display_list_descriptor,
                        display_list_info_receiver,
                        display_list_data_receiver,
                    );
                }
            },
            PaintMessage::DisplayListReceived {
                webview_id,
                display_list_descriptor,
                display_list_info,
                display_list_data,
                display_list_depth,
            } => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.install_display_list(
                        webview_id,
                        display_list_descriptor,
                        *display_list_info,
                        display_list_data,
                        display_list_depth,
                    );
                }
            },
            PaintMessage::GenerateFrame(painter_ids) => {
                for painter_id in painter_ids {
                    for mut painter in self.painters_of(painter_id) {
                        painter.generate_frame_for_script();
                    }
                }
            },
            PaintMessage::GenerateImageKey(webview_id, result_sender) => {
                self.handle_generate_image_key(webview_id, result_sender);
            },
            PaintMessage::GenerateImageKeysForPipeline(webview_id, pipeline_id, waiting) => {
                self.handle_generate_image_keys_for_pipeline(webview_id, pipeline_id, waiting);
            },
            PaintMessage::UpdateImages(painter_id, updates) => {
                let mut painters = self.painters_of(painter_id).peekable();
                while let Some(mut painter) = painters.next() {
                    if painters.peek().is_none() {
                        painter.update_images(updates);
                        break;
                    }
                    painter.update_images(updates.clone());
                }
            },
            PaintMessage::DelayNewFrameForCanvas(
                webview_id,
                pipeline_id,
                canvas_epoch,
                image_keys,
            ) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.delay_new_frames_for_canvas(pipeline_id, canvas_epoch, image_keys);
                }
            },
            PaintMessage::AddFont(painter_id, font_key, data, index) => {
                debug_assert!(painter_id == font_key.into());

                for mut painter in self.painters_of(painter_id) {
                    painter.add_font(font_key, data.clone(), index);
                }
            },
            PaintMessage::AddSystemFont(painter_id, font_key, native_handle) => {
                debug_assert!(painter_id == font_key.into());

                for mut painter in self.painters_of(painter_id) {
                    painter.add_system_font(font_key, native_handle.clone());
                }
            },
            PaintMessage::AddFontInstance(
                painter_id,
                font_instance_key,
                font_key,
                size,
                font_instance_options,
                font_instance_platform_options,
                variations,
            ) => {
                debug_assert!(painter_id == font_key.into());
                debug_assert!(painter_id == font_instance_key.into());

                for mut painter in self.painters_of(painter_id) {
                    painter.add_font_instance(
                        font_instance_key,
                        font_key,
                        size,
                        font_instance_options,
                        font_instance_platform_options,
                        variations.clone(),
                    );
                }
            },
            PaintMessage::RemoveFonts(painter_id, keys, instance_keys) => {
                for mut painter in self.painters_of(painter_id) {
                    painter.remove_fonts(keys.clone(), instance_keys.clone());
                }
            },
            // Dropping it is the answer.
            PaintMessage::TakenByPainting(..) => {},
            PaintMessage::FontsOfEndedProcess(painter_id, pipelines, keys, instance_keys) => {
                for mut painter in self.painters_of(painter_id) {
                    painter.fonts_of_an_ended_process(
                        pipelines.clone(),
                        keys.clone(),
                        instance_keys.clone(),
                    );
                }
            },
            PaintMessage::GenerateFontKeys(
                number_of_font_keys,
                number_of_font_instance_keys,
                result_sender,
                painter_id,
            ) => {
                self.handle_generate_font_keys(
                    number_of_font_keys,
                    number_of_font_instance_keys,
                    result_sender,
                    painter_id,
                );
            },
            PaintMessage::Viewport(webview_id, viewport_description) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.set_viewport_description(webview_id, viewport_description);
                }
            },
            PaintMessage::ScreenshotReadinessReponse(webview_id, pipelines_and_epochs) => {
                if let Some(painter) = self.maybe_painter_of(webview_id) {
                    painter.handle_screenshot_readiness_reply(webview_id, pipelines_and_epochs);
                }
            },
        }
    }

    pub fn remove_webview(&mut self, webview_id: WebViewId) {
        let painter = self
            .holder(webview_id)
            .expect("painter_id not found")
            .clone();
        {
            let mut painter = painter.borrow_mut();
            painter.remove_webview(webview_id);
            if !painter.is_empty() {
                return;
            }
        }

        self.remove_painter(&painter);
    }

    /// Takes the callbacks to the embedder that `Paint` has queued. They must be called once
    /// `Paint` is no longer borrowed.
    pub fn take_pending_callbacks(&self) -> Vec<Box<dyn FnOnce()>> {
        std::mem::take(&mut *self.pending_callbacks.borrow_mut())
    }

    fn collect_memory_report(&self, sender: profile_traits::mem::ReportsChan) {
        let mut memory_report = MemoryReport::default();
        for painter in &self.painters {
            memory_report += painter.borrow().report_memory();
        }

        let mut reports = vec![
            Report {
                path: path!["webrender", "fonts"],
                kind: ReportKind::ExplicitJemallocHeapSize,
                size: memory_report.fonts,
            },
            Report {
                path: path!["webrender", "images"],
                kind: ReportKind::ExplicitJemallocHeapSize,
                size: memory_report.images,
            },
            Report {
                path: path!["webrender", "display-list"],
                kind: ReportKind::ExplicitJemallocHeapSize,
                size: memory_report.display_list,
            },
        ];

        let font_key_numbers: usize = self
            .painters
            .iter()
            .map(|painter| painter.borrow().font_key_numbers_held())
            .sum();

        perform_memory_report(|ops| {
            let scroll_trees_memory_usage = self
                .painters
                .iter()
                .map(|painter| painter.borrow().scroll_trees_memory_usage(ops))
                .sum();
            reports.push(Report {
                path: path!["paint", "scroll-tree"],
                kind: ReportKind::ExplicitJemallocHeapSize,
                size: scroll_trees_memory_usage,
            });
            reports.push(Report {
                path: path!["paint", "font-keys"],
                kind: ReportKind::ExplicitJemallocHeapSize,
                size: font_key_numbers * size_of::<u32>(),
            });
        });

        sender.send(ProcessReports::new(reports));
    }

    /// Handle messages sent to `Paint` during the shutdown process. In general,
    /// the things `Paint` can do in this state are limited. It's very important to
    /// answer any synchronous messages though as other threads might be waiting on the
    /// results to finish their own shut down process. We try to do as little as possible
    /// during this time.
    ///
    /// When that involves generating WebRender ids, our approach here is to simply
    /// generate them, but assume they will never be used, since once shutting down
    /// `Paint` no longer does any WebRender frame generation.
    fn handle_browser_message_while_shutting_down(&self, msg: PaintMessage) {
        match msg {
            PaintMessage::PipelineExited(webview_id, pipeline_id, pipeline_exit_source) => {
                if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
                    painter.notify_pipeline_exited(webview_id, pipeline_id, pipeline_exit_source);
                }
            },
            PaintMessage::GenerateImageKey(webview_id, result_sender) => {
                self.handle_generate_image_key(webview_id, result_sender);
            },
            PaintMessage::GenerateImageKeysForPipeline(webview_id, pipeline_id, waiting) => {
                self.handle_generate_image_keys_for_pipeline(webview_id, pipeline_id, waiting);
            },
            PaintMessage::GenerateFontKeys(
                number_of_font_keys,
                number_of_font_instance_keys,
                result_sender,
                painter_id,
            ) => {
                self.handle_generate_font_keys(
                    number_of_font_keys,
                    number_of_font_instance_keys,
                    result_sender,
                    painter_id,
                );
            },
            _ => {
                debug!("Ignoring message ({:?} while shutting down", msg);
            },
        }
    }

    pub fn add_webview(
        &self,
        webview: Box<dyn WebViewTrait>,
        rendering_context: &Rc<dyn RenderingContext>,
        viewport_details: ViewportDetails,
    ) {
        let painter_id = webview.id().into();
        // Of the painters of an id, the one that draws into the `WebView`'s own context.
        self.painters
            .iter()
            .map(|painter| painter.borrow_mut())
            .find(|painter| {
                painter.painter_id == painter_id &&
                    Rc::ptr_eq(&painter.rendering_context, rendering_context)
            })
            .expect("painter_id not found")
            .add_webview(webview, viewport_details);
    }

    /// Moves a `WebView` to another rendering context, as to another window. Its pages stay as
    /// they are and are told nothing but a new viewport size, if the context's differs. The
    /// `WebView` is drawn into `rendering_context` from now on.
    ///
    /// Says whether it is. It is not moved into a context whose device is lost, nor while the
    /// painter of either place waits for a new device, when no WebRender can be made or called
    /// there. A loss of the old place that has not been noticed yet does not hold it back.
    pub fn move_webview(
        &mut self,
        webview_id: WebViewId,
        rendering_context: Rc<dyn RenderingContext>,
    ) -> bool {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return false;
        }
        let Some(source) = self.holder(webview_id).cloned() else {
            return false;
        };
        if Rc::ptr_eq(&source.borrow().rendering_context, &rendering_context) {
            return true;
        }
        if rendering_context.is_device_lost() ||
            source.borrow().is_renewing() ||
            self.painters.iter().any(|painter| {
                let painter = painter.borrow();
                Rc::ptr_eq(&painter.rendering_context, &rendering_context) && painter.is_renewing()
            })
        {
            return false;
        }
        // Taken first: a painter is made only for a page that is there to be given to it.
        let Some(taken) = source.borrow_mut().take_webview(webview_id) else {
            return false;
        };
        let pipelines = taken.renderer.pipelines.keys().copied().collect();
        source.borrow_mut().stop_waiting_for(&pipelines);

        let painter_id = webview_id.into();
        let existing = self.painters.iter().find(|painter| {
            let painter = painter.borrow();
            painter.painter_id == painter_id &&
                Rc::ptr_eq(&painter.rendering_context, &rendering_context)
        });
        let target = match existing {
            Some(painter) => painter.clone(),
            None => {
                let painter = source.borrow().sibling(rendering_context, self);
                let painter = Rc::new(RefCell::new(painter));
                self.painters.push(painter.clone());
                painter
            },
        };
        target.borrow_mut().put_webview(taken);

        if source.borrow_mut().is_empty() {
            self.remove_painter(&source);
        } else {
            // Only now: a new painter has copied the fonts that the page's lists name.
            source.borrow_mut().remove_fonts_of_ended_processes();
        }
        true
    }

    pub fn show_webview(&self, webview_id: WebViewId) -> Result<(), UnknownWebView> {
        self.painter_of_mut(webview_id)
            .set_webview_hidden(webview_id, false)
    }

    pub fn hide_webview(&self, webview_id: WebViewId) -> Result<(), UnknownWebView> {
        self.painter_of_mut(webview_id)
            .set_webview_hidden(webview_id, true)
    }

    /// The release of a press that stands on this web view will not come (issue #2688).
    pub fn cancel_press(&self, webview_id: WebViewId) {
        if let Some(webview_renderer) = self
            .painter_of_mut(webview_id)
            .webview_renderer_mut(webview_id)
        {
            webview_renderer.cancel_press();
        }
    }

    pub fn set_hidpi_scale_factor(
        &self,
        webview_id: WebViewId,
        new_scale_factor: Scale<f32, DeviceIndependentPixel, DevicePixel>,
    ) {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return;
        }
        self.painter_of_mut(webview_id)
            .set_hidpi_scale_factor(webview_id, new_scale_factor);
    }

    pub fn resize_rendering_context(&self, webview_id: WebViewId, new_size: PhysicalSize<u32>) {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return;
        }
        let context = self.painter_of(webview_id).rendering_context.clone();
        if context.size() == new_size {
            return;
        }
        if let Err(error) = context.make_current() {
            log::error!("Failed to make the rendering context current: {error:?}");
        }
        context.resize(new_size);
        for painter in &self.painters {
            let mut painter = painter.borrow_mut();
            if Rc::ptr_eq(&painter.rendering_context, &context) {
                painter.rendering_context_resized(new_size);
            }
        }
    }

    pub fn set_screen_size(&self, webview_id: WebViewId, new_size: Size2D<f32, DevicePixel>) {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return;
        }
        self.painter_of_mut(webview_id)
            .set_screen_size(webview_id, new_size);
    }

    pub fn set_page_zoom(&self, webview_id: WebViewId, new_zoom: f32) {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return;
        }
        self.painter_of_mut(webview_id)
            .set_page_zoom(webview_id, new_zoom);
    }

    pub fn page_zoom(&self, webview_id: WebViewId) -> f32 {
        self.painter_of(webview_id).page_zoom(webview_id)
    }

    /// Render the WebRender scene to the active `RenderingContext`.
    pub fn render(&self, webview_id: WebViewId) {
        self.painter_of_mut(webview_id)
            .render(&self.time_profiler_chan);
    }

    /// Get the message receiver for this [`Paint`].
    pub fn receiver(&self) -> &RoutedReceiver<PaintMessage> {
        &self.paint_receiver
    }

    #[servo_tracing::instrument(skip_all)]
    pub fn handle_messages(&self, mut messages: Vec<PaintMessage>) {
        // Pull out the `NewWebRenderFrameReady` messages from the list of messages and handle them
        // at the end of this function. This prevents overdraw when more than a single message of
        // this type of received. In addition, if any of these frames need a repaint, that reflected
        // when calling `handle_new_webrender_frame_ready`.
        let mut saw_webrender_frame_ready_for_painter = HashMap::new();
        let reports = take_frame_reports(&mut messages, |painter_id, generation| {
            self.painters_of(painter_id)
                .any(|painter| painter.webrender_generation == generation)
        });
        for (painter_id, generation, need_repaint) in reports {
            if let Some(painter) = self
                .painters_of(painter_id)
                .find(|painter| painter.webrender_generation == generation)
            {
                painter.decrement_pending_frames();
                *saw_webrender_frame_ready_for_painter
                    .entry((painter_id, generation))
                    .or_insert(need_repaint) |= need_repaint;
            }
        }

        for message in messages {
            self.handle_browser_message(message);
            if self.shutdown_state() == ShutdownState::FinishedShuttingDown {
                return;
            }
        }

        for ((painter_id, generation), repaint_needed) in
            saw_webrender_frame_ready_for_painter.iter()
        {
            if let Some(painter) = self
                .painters_of(*painter_id)
                .find(|painter| painter.webrender_generation == *generation)
            {
                painter.handle_new_webrender_frame_ready(*repaint_needed);
            }
        }
    }

    #[servo_tracing::instrument(skip_all)]
    pub fn perform_updates(&self) -> bool {
        if self.shutdown_state() == ShutdownState::FinishedShuttingDown {
            return false;
        }

        // Run the WebXR main thread
        #[cfg(feature = "webxr")]
        self.webxr_main_thread.borrow_mut().run_one_frame();

        for (index, painter) in self.painters.iter().enumerate() {
            let context = painter.borrow().rendering_context.clone();
            let draws_into_it = |other: &&Rc<RefCell<Painter>>| {
                Rc::ptr_eq(&other.borrow().rendering_context, &context)
            };
            // A lost device is replaced once for each context, at the first of its painters.
            if !self.painters[..index]
                .iter()
                .any(|other| draws_into_it(&other))
            {
                let sharing: Vec<_> = self.painters[index..]
                    .iter()
                    .filter(draws_into_it)
                    .cloned()
                    .collect();
                Painter::follow_adapter(&sharing, self);
                if Painter::go_on_with_renewal(&sharing, self, &mut self.device_losses.borrow_mut()) &&
                    self.moved_to_processor.get().is_none()
                {
                    self.moved_to_processor.set(Some(true));
                }
            }
            let mut painter = painter.borrow_mut();
            if painter.is_renewing() {
                continue;
            }
            if painter.notice_end_of_drawing() {
                self.drawing_stopped.set(true);
            }
            painter.perform_updates();
        }

        self.shutdown_state() != ShutdownState::FinishedShuttingDown
    }

    /// Whether the processor has taken over from a lost device and this has not been said.
    pub fn take_moved_to_processor(&self) -> bool {
        let untold = self.moved_to_processor.get() == Some(true);
        if untold {
            self.moved_to_processor.set(Some(false));
        }
        untold
    }

    /// Whether drawing has ended since this was asked the last time.
    pub fn take_drawing_stopped(&self) -> bool {
        self.drawing_stopped.take()
    }

    /// For the rest of the run, no WebGL context is made or restored.
    pub(crate) fn end_new_webgl_contexts(&self) {
        #[cfg(feature = "webgl")]
        self.webgl_paint
            .no_more_contexts
            .store(true, Ordering::Relaxed);
    }

    /// For the test of what follows when WebRender's drawing thread ends (#968).
    pub fn break_drawing_thread_for_testing(&self, webview_id: WebViewId) {
        self.painter_of_mut(webview_id)
            .break_drawing_thread_for_testing();
    }

    pub fn toggle_webrender_debug(&self, option: WebRenderDebugOption) {
        for painter in &self.painters {
            painter.borrow_mut().toggle_webrender_debug(option);
        }
    }

    pub fn capture_webrender(&self, webview_id: WebViewId) {
        let capture_id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .to_string();
        let available_path = [env::current_dir(), Ok(env::temp_dir())]
            .iter()
            .filter_map(|val| {
                val.as_ref()
                    .map(|dir| dir.join("webrender-captures").join(&capture_id))
                    .ok()
            })
            .find(|val| create_dir_all(val).is_ok());

        let Some(capture_path) = available_path else {
            log::error!("Couldn't create a path for WebRender captures.");
            return;
        };

        log::info!("Saving WebRender capture to {capture_path:?}");
        let painter = self.painter_of(webview_id);
        painter.drawing.guard(|| {
            painter
                .webrender_api
                .save_capture(capture_path, CaptureBits::all())
        });
    }

    /// Returning `false` means this is not going to reach the Constellation,
    /// and we need to directly notify the embedder that input event is handled.
    pub fn notify_input_event(&self, webview_id: WebViewId, event: InputEventAndId) -> bool {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return false;
        }
        self.painter_of_mut(webview_id)
            .notify_input_event(webview_id, event)
    }

    pub fn notify_scroll_event(&self, webview_id: WebViewId, scroll: Scroll, point: WebViewPoint) {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return;
        }
        self.painter_of_mut(webview_id)
            .notify_scroll_event(webview_id, scroll, point);
    }

    /// See `WebView::start_autoscroll`.
    pub fn start_autoscroll(
        &self,
        webview_id: WebViewId,
        point: DevicePoint,
    ) -> Option<(bool, bool)> {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return None;
        }
        self.painter_of_mut(webview_id)
            .start_autoscroll(webview_id, point)
    }

    pub fn set_autoscroll_speed(&self, webview_id: WebViewId, speed: DeviceVector2D) {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return;
        }
        self.painter_of_mut(webview_id)
            .set_autoscroll_speed(webview_id, speed);
    }

    pub fn stop_autoscroll(&self, webview_id: WebViewId) {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return;
        }
        self.painter_of_mut(webview_id).stop_autoscroll(webview_id);
    }

    pub fn adjust_pinch_zoom(
        &self,
        webview_id: WebViewId,
        pinch_zoom_delta: f32,
        center: DevicePoint,
    ) {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return;
        }
        self.painter_of_mut(webview_id)
            .adjust_pinch_zoom(webview_id, pinch_zoom_delta, center);
    }

    /// How many scenes have been built in this process.
    pub fn scenes_built_for_testing(&self) -> usize {
        crate::painter::SCENES_BUILT.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The system wishes something else of the scroll bars.
    pub fn set_scroll_bar_style(&self, style: ScrollBarStyle) {
        if self.shutdown_state() != ShutdownState::NotShuttingDown ||
            self.scroll_bar_style.replace(style) == style
        {
            return;
        }
        for painter in &self.painters {
            painter.borrow_mut().scroll_bar_style_changed();
        }
    }

    /// Whether Shift is held, which a press on the track of a scroll bar asks for.
    pub fn set_shift_held(&self, webview_id: WebViewId, held: bool) {
        if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
            painter.set_shift_held(webview_id, held);
        }
    }

    /// A part of the page fills the screen, or no longer does.
    pub fn set_fullscreen(&self, webview_id: WebViewId, fullscreen: bool) {
        if self.shutdown_state() != ShutdownState::NotShuttingDown {
            return;
        }
        self.painter_of_mut(webview_id)
            .set_fullscreen(webview_id, fullscreen);
    }

    pub fn pinch_zoom(&self, webview_id: WebViewId) -> f32 {
        self.painter_of(webview_id).pinch_zoom(webview_id)
    }

    pub fn device_pixels_per_page_pixel(
        &self,
        webview_id: WebViewId,
    ) -> Scale<f32, CSSPixel, DevicePixel> {
        self.painter_of_mut(webview_id)
            .device_pixels_per_page_pixel(webview_id)
    }

    pub(crate) fn shutdown_state(&self) -> ShutdownState {
        self.shutdown_state.get()
    }

    pub fn request_screenshot(
        &self,
        webview_id: WebViewId,
        rect: Option<WebViewRect>,
        callback: Box<dyn FnOnce(Result<RgbaImage, ScreenshotCaptureError>) + 'static>,
    ) {
        self.painter_of(webview_id)
            .request_screenshot(webview_id, rect, callback);
    }

    pub fn notify_input_event_handled(
        &self,
        webview_id: WebViewId,
        input_event_id: InputEventId,
        result: InputEventResult,
    ) {
        if let Some(mut painter) = self.maybe_painter_of_mut(webview_id) {
            painter.notify_input_event_handled(webview_id, input_event_id, result);
        }
    }

    /// Generate an image key from the appropriate [`Painter`] or, if it is unknown, generate
    /// a dummy image key. The unknown case needs to be handled because requests for keys
    /// could theoretically come after a [`Painter`] has been released. A dummy key is okay
    /// in this case because we will never render again in that case.
    fn handle_generate_image_key(
        &self,
        webview_id: WebViewId,
        result_sender: GenericSender<ImageKey>,
    ) {
        let painter_id = webview_id.into();
        let image_key = self.maybe_painter(painter_id).map_or_else(
            || ImageKey::new(painter_id.into(), 0),
            |painter| painter.generate_image_key(),
        );
        let _ = result_sender.send(image_key);
    }

    /// Generate image keys from the appropriate [`Painter`] or, if it is unknown, generate
    /// dummy image keys. The unknown case needs to be handled because requests for keys
    /// could theoretically come after a [`Painter`] has been released. A dummy key is okay
    /// in this case because we will never render again in that case.
    fn handle_generate_image_keys_for_pipeline(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        waiting: u32,
    ) {
        let painter_id = webview_id.into();
        let painter = self.maybe_painter(painter_id);
        let image_keys = (0..image_keys_in_a_batch(waiting, pref!(image_key_batch_size)))
            .map(|_| {
                painter.as_ref().map_or_else(
                    || ImageKey::new(painter_id.into(), 0),
                    |painter| painter.generate_image_key(),
                )
            })
            .collect();

        let _ = self.embedder_to_constellation_sender.send(
            EmbedderToConstellationMessage::SendImageKeysForPipeline(pipeline_id, image_keys),
        );
    }

    /// Generate font keys from the appropriate [`Painter`] or, if it is unknown, keys that
    /// nothing is drawn with ([`new_font_keys`]). The unknown case needs to be handled because
    /// requests for keys could theoretically come after a [`Painter`] has been released.
    fn handle_generate_font_keys(
        &self,
        number_of_font_keys: usize,
        number_of_font_instance_keys: usize,
        result_sender: GenericSender<(Vec<FontKey>, Vec<FontInstanceKey>)>,
        painter_id: PainterId,
    ) {
        let mut painters = self.painters_of(painter_id);
        let mut first = painters.next();
        let keys = new_font_keys(
            first.as_mut().map(|painter| painter.fonts_of_the_window()),
            painter_id,
            number_of_font_keys,
            number_of_font_instance_keys,
        );
        for mut painter in painters {
            painter.fonts_of_the_window().1.also_given(&keys.0, &keys.1);
        }

        let _ = result_sender.send(keys);
    }

    /// Map the given [`PipelineRect`] into the device coordinates relative to the WebView origin,
    /// returning `None` if the pipeline isn't known or active.
    pub fn map_pipeline_rect_to_device_rect(
        &self,
        webview_id: WebViewId,
        pipeline_rect: PipelineRect,
    ) -> Option<DeviceRect> {
        Some(
            self.maybe_painter_of(webview_id)?
                .webview_renderer(webview_id)?
                .map_rect_to_device_pixel(pipeline_rect.pipeline_id, pipeline_rect.rect),
        )
    }
}

/// Takes the reports of new frames out of `messages` and gives those that count, each with the
/// generation of its WebRender and whether a repaint is needed. A report of a WebRender that has
/// been replaced counts for nothing: `is_current` says whether a painter of that id has one of
/// that generation now. Several painters may share an id, each with a generation of its own.
fn take_frame_reports(
    messages: &mut Vec<PaintMessage>,
    is_current: impl Fn(PainterId, u32) -> bool,
) -> Vec<(PainterId, u32, bool)> {
    let mut reports = Vec::new();
    messages.retain(|message| match message {
        PaintMessage::NewWebRenderFrameReady(
            painter_id,
            _document_id,
            need_repaint,
            generation,
        ) => {
            if is_current(*painter_id, *generation) {
                reports.push((*painter_id, *generation, *need_repaint));
            }
            false
        },
        _ => true,
    });
    reports
}

/// More losses of the graphics device than this within [`LOSSES_COUNTED_FOR`] and the
/// processor is asked to draw: a page may be bringing them about.
const MOST_LOSSES: usize = 6;
/// More than this many, and no WebGL context is restored or made any more, where WebGL is on
/// the device that is lost.
pub(crate) const MOST_LOSSES_WITH_WEBGL: usize = 3;
const LOSSES_COUNTED_FOR: Duration = Duration::from_secs(120);

/// Notes, at `now`, the loss of a device that was taken at `device_since`. A device that is
/// older than a loss already counted went with it: one reset of a driver is noticed by each
/// window in turn. Says whether there have been too many losses.
pub(crate) fn note_loss(losses: &mut Vec<Instant>, device_since: Instant, now: Instant) -> bool {
    losses.retain(|loss| now.duration_since(*loss) < LOSSES_COUNTED_FOR);
    if losses.iter().all(|loss| *loss <= device_since) {
        losses.push(now);
    }
    losses.len() > MOST_LOSSES
}

#[cfg(test)]
mod loss_tests {
    use webrender_api::{DocumentId, IdNamespace};

    use super::*;

    #[test]
    fn a_report_of_a_replaced_webrender_does_not_count() {
        let painter = PainterId::next();
        let gone = PainterId::next();
        let report = |painter, need_repaint, generation| {
            PaintMessage::NewWebRenderFrameReady(
                painter,
                DocumentId::new(IdNamespace(1), 1),
                need_repaint,
                generation,
            )
        };
        let mut messages = vec![
            report(painter, true, 1),
            report(painter, false, 2),
            report(painter, true, 3),
            report(gone, true, 2),
        ];
        // Two painters share the id, with the generations 2 and 3.
        let reports = take_frame_reports(&mut messages, |asked, generation| {
            asked == painter && [2, 3].contains(&generation)
        });
        assert_eq!(reports, [(painter, 2, false), (painter, 3, true)]);
        assert!(messages.is_empty(), "no report is left to be handled");
    }

    #[test]
    fn the_seventh_loss_in_two_minutes_is_one_too_many() {
        let start = Instant::now();
        let at = |second| start + Duration::from_secs(second);
        let mut losses = Vec::new();
        // Each device is taken after the loss before it.
        for loss in 0..6 {
            assert!(!note_loss(&mut losses, at(2 * loss), at(2 * loss + 1)));
        }
        assert!(note_loss(&mut losses, at(12), at(13)));
        assert!(!note_loss(&mut losses, at(299), at(300)));
    }

    #[test]
    fn one_reset_with_many_windows_counts_once() {
        let start = Instant::now();
        let at = |second| start + Duration::from_secs(second);
        let mut losses = Vec::new();
        for window in 0..20 {
            assert!(!note_loss(&mut losses, at(0), at(10 + window)));
        }
        assert_eq!(losses.len(), 1);
        // The device that one of them took afterwards is lost: that is another loss.
        assert!(!note_loss(&mut losses, at(11), at(40)));
        assert_eq!(losses.len(), 2);
    }
}
