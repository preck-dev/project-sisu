/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::{Cell, RefCell};
use std::collections::hash_map::Entry;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use embedder_traits::{
    AnimationState, InputEvent, InputEventAndId, InputEventId, InputEventResult, MouseButton,
    MouseButtonAction, PaintHitTestResult, ScriptBlocks, Scroll, TouchAction, TouchEvent,
    TouchEventType, ViewportDetails, WebViewPoint, WheelEvent,
};
use euclid::{Box2D, Rect, Scale, Size2D, Vector2D};
use log::{debug, warn};
use malloc_size_of::MallocSizeOf;
use paint_api::display_list::ScrollType;
use paint_api::viewport_description::{
    DEFAULT_PAGE_ZOOM, MAX_PAGE_ZOOM, MIN_PAGE_ZOOM, ViewportDescription,
};
use paint_api::{PipelineExitSource, SendableFrameTree, WebViewTrait};
use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::id::{PipelineId, WebViewId};
use servo_config::pref;
use servo_constellation_traits::{
    EmbedderToConstellationMessage, ScrollStateUpdate, WindowSizeType,
};
use servo_geometry::{DeviceIndependentPixel, FastLayoutTransform, au_rect_to_f32_rect};
use style_traits::CSSPixel;
use webrender::RenderApi;
use webrender_api::units::{
    Au, DevicePixel, DevicePoint, DeviceRect, DeviceVector2D, LayoutTransform, LayoutVector2D,
    RectExt,
};
use webrender_api::{DocumentId, ExternalScrollId, PropertyBindingKey, ScrollLocation};

use crate::drawing::DrawingWatch;
use crate::paint::RepaintReason;
use crate::painter::Painter;
use crate::pinch_zoom::PinchZoom;
use crate::pipeline_details::PipelineDetails;
use crate::refresh_driver::BaseRefreshDriver;
use crate::scroll_bar::{self, BarKeys, BarPointer, PageBars, Taken, ZoomedView};
use crate::scroll_glide::{GlideRefreshDriverObserver, ScrollGlides, Source};
use crate::touch::{
    MoveDispatch, PanPolicyInput, PendingTouchInputEvent, TouchHandler, TouchIdMoveTracking,
    TouchMoveAllowed, TouchSequenceState,
};

#[derive(Clone, Copy)]
pub(crate) struct ScrollEvent {
    /// Scroll by this offset, or to Start or End
    pub scroll: Scroll,
    /// Scroll the scroll node that is found at this point.
    pub point: DevicePoint,
    /// The kind of input that originated this scroll. `Touch` respects `touch-action`
    /// restrictions; `InputEvents` (mouse wheel, keyboard) does not.
    pub scroll_type: ScrollType,
    /// Whether this is a step of a wheel, which waits for a layout that is outstanding when it
    /// finds nothing to scroll.
    pub from_wheel: bool,
}

/// A step of a wheel that found nothing to scroll while the page had a layout outstanding
/// (issue #2627). It is tried once more.
struct HeldStep {
    step: ScrollEvent,
    glide: bool,
    /// What the step was over when it came.
    hits: Vec<PaintHitTestResult>,
    deadline: Instant,
}

#[derive(Clone, Copy)]
pub(crate) enum ScrollZoomEvent {
    /// A pinch zoom event that magnifies the view by the given factor from the given
    /// center point.
    PinchZoom(f32, DevicePoint),
    /// A scroll event that scrolls the scroll node at the given location by the
    /// given amount.
    Scroll(ScrollEvent),
    /// A step of a wheel, which the scroll node at the given location glides to.
    Glide(ScrollEvent),
}

#[derive(Clone, Debug)]
pub(crate) struct ScrollResult {
    pub hit_test_result: PaintHitTestResult,
    /// The [`ExternalScrollId`] of the node that was actually scrolled.
    ///
    /// Note that this is an inclusive ancestor of `external_scroll_id` in
    /// [`Self::hit_test_result`].
    pub external_scroll_id: ExternalScrollId,
    pub offset: LayoutVector2D,
}

#[derive(Debug, PartialEq)]
pub(crate) enum PinchZoomResult {
    DidPinchZoom,
    DidNotPinchZoom,
}

/// Whether steps of the wheel and of keys glide: neither the setting for websites nor the
/// system asks for less motion.
fn scroll_glides_allowed() -> bool {
    pref!(layout_scroll_glide_enabled) && !pref!(layout_prefers_reduced_motion)
}

/// A renderer for a libservo `WebView`. This is essentially the [`ServoRenderer`]'s interface to a
/// libservo `WebView`, but the code here cannot depend on libservo in order to prevent circular
/// dependencies, which is why we store a `dyn WebViewTrait` here instead of the `WebView` itself.
pub(crate) struct WebViewRenderer {
    /// The [`WebViewId`] of the `WebView` associated with this [`WebViewDetails`].
    pub id: WebViewId,
    /// The renderer's view of the embedding layer `WebView` as a trait implementation,
    /// so that the renderer doesn't need to depend on the embedding layer. This avoids
    /// a dependency cycle.
    pub webview: Box<dyn WebViewTrait>,
    /// The root [`PipelineId`] of the currently displayed page in this WebView.
    pub root_pipeline_id: Option<PipelineId>,
    /// Pipelines that were in the frame tree and are no longer, because another page took their
    /// place or they are closing. What they draw next may never arrive.
    pub left_pipelines: FxHashSet<PipelineId>,
    /// The rectangle of the [`WebView`] in device pixels, which is the viewport.
    pub rect: DeviceRect,
    /// Tracks details about each active pipeline that `Paint` knows about.
    pub pipelines: FxHashMap<PipelineId, PipelineDetails>,
    /// Pending scroll/zoom events.
    pending_scroll_zoom_events: Vec<ScrollZoomEvent>,
    /// A map of pending wheel events. These are events that have been sent to script,
    /// but are waiting for processing. When they are handled by script, they may trigger
    /// scroll events depending on whether `preventDefault()` was called on the event.
    pending_wheel_events: FxHashMap<InputEventId, (WheelEvent, Instant)>,
    /// How long input that has just begun to wait, for script or for layout, waits at most,
    /// until the timer for it is set.
    new_script_wait: Option<Duration>,
    /// The steps of the wheel that wait for a layout.
    held_steps: Vec<HeldStep>,
    /// The mouse buttons that were pressed on the page and not yet released, each with what
    /// was hit and where the viewport of that document began. While the first of them stands,
    /// moves and buttons are for its document, wherever the pointer is.
    pressed_buttons: Vec<(MouseButton, PaintHitTestResult, DeviceVector2D)>,
    /// The scroll nodes that are on their way after a step of a wheel.
    scroll_glides: ScrollGlides,
    /// Whether the [`BaseRefreshDriver`] has an observer that moves them on.
    observing_scroll_glides: bool,
    /// The nodes of which script last heard that they are still on their way. It waits for
    /// one more report before it says that their scroll ended. Each with the number of the
    /// last glide that script asked for, or zero.
    told_unfinished: RefCell<Vec<(PipelineId, ExternalScrollId, u32)>>,
    /// Touch input state machine
    touch_handler: TouchHandler,
    /// "Desktop-style" zoom that resizes the viewport to fit the window.
    pub page_zoom: Scale<f32, CSSPixel, DeviceIndependentPixel>,
    /// "Mobile-style" zoom that does not reflow the page. When there is no [`PinchZoom`] a
    /// zoom factor of 1.0 is implied and the [`PinchZoom::transform`] will be the identity.
    pinch_zoom: PinchZoom,
    /// The HiDPI scale factor for the `WebView` associated with this renderer. This is controlled
    /// by the embedding layer.
    hidpi_scale_factor: Scale<f32, DeviceIndependentPixel, DevicePixel>,
    /// Whether or not this [`WebViewRenderer`] is hidden.
    hidden: bool,
    /// Whether or not this [`WebViewRenderer`] isn't throttled and has a pipeline with
    /// active animations or animation frame callbacks.
    animating: bool,
    /// A [`ViewportDescription`] for this [`WebViewRenderer`], which contains the limitations
    /// and initial values for zoom derived from the `viewport` meta tag in web content.
    viewport_description: ViewportDescription,
    /// The dimensions of the screen on which this WebView is rendering.
    screen_size: Size2D<f32, DevicePixel>,
    /// The [`PropertyBindingKey`] that this [`WebViewRenderer`] uses for pinch zoom.
    pinch_zoom_property_binding_key: PropertyBindingKey<LayoutTransform>,
    /// What the pointer does with the scroll bars of the page.
    pub(crate) bar_pointer: BarPointer,
    /// The page of which layout was last told that its thumb is held.
    told_bar_held: Option<PipelineId>,
    /// The bars that the display list of `Paint` has now.
    pub(crate) drawn_bars: Cell<Option<PageBars>>,
    pub(crate) bar_keys: BarKeys,
    /// Whether a part of the page fills the screen, which then has no scroll bar.
    fullscreen: bool,

    //
    // Data that is shared with the parent renderer.
    //
    /// The channel on which messages can be sent to the constellation.
    embedder_to_constellation_sender: Sender<EmbedderToConstellationMessage>,
    /// The [`BaseRefreshDriver`] which manages the painting of `WebView`s during animations.
    refresh_driver: Rc<BaseRefreshDriver>,
    /// The active webrender document.
    webrender_document: DocumentId,
    /// Whether WebRender's threads still draw: a hit test asks one of them.
    drawing: DrawingWatch,
}

impl WebViewRenderer {
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn new(
        renderer_webview: Box<dyn WebViewTrait>,
        viewport_details: ViewportDetails,
        embedder_to_constellation_sender: Sender<EmbedderToConstellationMessage>,
        refresh_driver: Rc<BaseRefreshDriver>,
        webrender_document: DocumentId,
        pinch_zoom_property_binding_key: PropertyBindingKey<LayoutTransform>,
        bar_keys: BarKeys,
        drawing: DrawingWatch,
    ) -> Self {
        let hidpi_scale_factor = viewport_details.hidpi_scale_factor;
        let size = viewport_details.size * viewport_details.hidpi_scale_factor;
        let rect = DeviceRect::from_origin_and_size(DevicePoint::origin(), size);
        let webview_id = renderer_webview.id();
        Self {
            id: webview_id,
            webview: renderer_webview,
            root_pipeline_id: None,
            left_pipelines: Default::default(),
            rect,
            pipelines: Default::default(),
            touch_handler: TouchHandler::new(webview_id),
            pending_scroll_zoom_events: Default::default(),
            pending_wheel_events: Default::default(),
            new_script_wait: None,
            held_steps: Default::default(),
            pressed_buttons: Default::default(),
            scroll_glides: Default::default(),
            observing_scroll_glides: false,
            told_unfinished: Default::default(),
            page_zoom: DEFAULT_PAGE_ZOOM,
            pinch_zoom: PinchZoom::new(rect),
            hidpi_scale_factor: Scale::new(hidpi_scale_factor.0),
            hidden: false,
            animating: false,
            viewport_description: Default::default(),
            screen_size: viewport_details.device_size,
            embedder_to_constellation_sender,
            refresh_driver,
            webrender_document,
            pinch_zoom_property_binding_key,
            bar_pointer: Default::default(),
            told_bar_held: None,
            drawn_bars: Default::default(),
            bar_keys,
            fullscreen: false,
            drawing,
        }
    }

    /// Takes up all that is a painter's own, when this `WebView` moves to another one.
    pub(crate) fn move_to(
        &mut self,
        refresh_driver: Rc<BaseRefreshDriver>,
        document: DocumentId,
        drawing: DrawingWatch,
        pinch_zoom_property_binding_key: PropertyBindingKey<LayoutTransform>,
        bar_keys: BarKeys,
    ) {
        self.refresh_driver = refresh_driver;
        self.bar_keys = bar_keys;
        self.set_webrender(document, drawing);
        self.pinch_zoom_property_binding_key = pinch_zoom_property_binding_key;
        self.observing_scroll_glides = false;
        self.observe_scroll_glides(false);
    }

    /// Takes up the document and the watch of a new WebRender.
    pub(crate) fn set_webrender(&mut self, document: DocumentId, drawing: DrawingWatch) {
        self.webrender_document = document;
        self.drawing = drawing;
    }

    fn hit_test(&self, webrender_api: &RenderApi, point: DevicePoint) -> Vec<PaintHitTestResult> {
        Painter::hit_test_at_point_with_api_and_document(
            webrender_api,
            self.webrender_document,
            &self.drawing,
            point,
        )
    }

    pub(crate) fn animation_callbacks_running(&self) -> bool {
        self.pipelines
            .values()
            .any(PipelineDetails::animation_callbacks_running)
    }

    /// Whether this [`WebViewRenderer`] is animating. Note that hidden `WebView`s
    /// are never considered to be animating.
    pub(crate) fn animating(&self) -> bool {
        self.animating && !self.hidden()
    }

    pub(crate) fn hidden(&self) -> bool {
        self.hidden
    }

    /// Forget the press that stands: its release will not come.
    pub(crate) fn cancel_press(&mut self) {
        self.pressed_buttons.clear();
        self.bar_pointer.cancel();
        self.tell_of_held_scroll_bar();
    }

    /// Set whether this [`WebViewRenderer`] is in the hidden state or not. Return `true` if the
    /// value changed or `false` otherwise.
    pub(crate) fn set_hidden(&mut self, new_value: bool) -> bool {
        let old_value = std::mem::replace(&mut self.hidden, new_value);
        if new_value == old_value {
            return false;
        }
        self.bar_pointer.reset();
        self.tell_of_held_scroll_bar();
        // The release of a press goes to the web view that is shown then, not to this one.
        if new_value {
            self.cancel_press();
        }

        let _ = self.embedder_to_constellation_sender.send(
            EmbedderToConstellationMessage::SetWebViewHidden(self.id, new_value),
        );
        self.update_animation_state();
        true
    }

    /// Returns the [`PipelineDetails`] for the given [`PipelineId`], creating it if needed.
    pub(crate) fn ensure_pipeline_details(
        &mut self,
        pipeline_id: PipelineId,
    ) -> &mut PipelineDetails {
        self.pipelines
            .entry(pipeline_id)
            .or_insert_with(PipelineDetails::new)
    }

    /// Record that `source` has reported `pipeline_id` as exited. Returns `true`
    /// once every source has done so and the pipeline details have been discarded,
    /// so that the caller can also drop the pipeline's scene state in WebRender.
    pub(crate) fn pipeline_exited(
        &mut self,
        pipeline_id: PipelineId,
        source: PipelineExitSource,
    ) -> bool {
        let pipeline = self.pipelines.entry(pipeline_id);
        let Entry::Occupied(mut pipeline) = pipeline else {
            return false;
        };

        pipeline.get_mut().exited.insert(source);
        self.left_pipelines.insert(pipeline_id);

        // Do not remove pipeline details until both the Constellation and Script have
        // finished processing the pipeline shutdown. This prevents any followup messges
        // from re-adding the pipeline details and creating a zombie.
        if !pipeline.get().exited.is_all() {
            return false;
        }

        // Flush the LCP candidates when exiting pipeline.
        pipeline.get_mut().lcp_candidates.clear();

        pipeline.remove_entry();
        true
    }

    pub(crate) fn set_frame_tree(&mut self, frame_tree: &SendableFrameTree) {
        let before = self.connected_pipeline_ids();
        let pipeline_id = frame_tree.pipeline.id;
        let old_pipeline_id = self.root_pipeline_id.replace(pipeline_id);

        if old_pipeline_id != self.root_pipeline_id {
            debug!(
                "Updating webview ({:?}) from pipeline {:?} to {:?}",
                3, old_pipeline_id, self.root_pipeline_id
            );
        }

        self.set_frame_tree_on_pipeline_details(frame_tree, None);
        if old_pipeline_id != self.root_pipeline_id {
            self.fullscreen = false;
        }

        let now = self.connected_pipeline_ids();
        note_frame_tree_change(&mut self.left_pipelines, &before, &now);

        // A page that comes back from the history, or a new one under a pinch zoom, has not
        // heard of the `VisualViewport` as it is now.
        if old_pipeline_id.is_some_and(|old| old != pipeline_id) {
            self.send_pinch_zoom_infos_to_script();
        }
    }

    fn connected_pipeline_ids(&self) -> FxHashSet<PipelineId> {
        let mut ids = FxHashSet::default();
        self.for_each_connected_pipeline(&mut |details| {
            ids.extend(details.pipeline.as_ref().map(|pipeline| pipeline.id));
        });
        ids
    }

    pub(crate) fn send_scroll_positions_to_layout_for_pipeline(
        &self,
        pipeline_id: PipelineId,
        scrolled_node: ExternalScrollId,
    ) {
        self.send_scroll_report(pipeline_id, scrolled_node, false, None);
    }

    /// Tell script where this node is. With `stopped`, this answers its stopping a glide,
    /// which it waits for, so it is sent also when the node is gone. The same holds with
    /// `answered`, the number of a glide of a node that stands: then nothing scrolled.
    fn send_scroll_report(
        &self,
        pipeline_id: PipelineId,
        scrolled_node: ExternalScrollId,
        stopped: bool,
        answered: Option<u32>,
    ) {
        let mut offsets = self
            .pipelines
            .get(&pipeline_id)
            .map(|details| details.scroll_tree.scroll_offsets())
            .unwrap_or_default();

        // This might be true if we have not received a display list from the layout
        // associated with this pipeline yet. In that case, the layout is not ready to
        // receive scroll offsets anyway, so just save time and prevent other issues by
        // not sending them.
        if offsets.is_empty() && !stopped && answered.is_none() {
            return;
        }
        offsets.retain(|&node, _| node == scrolled_node);

        let unfinished = self.scroll_glides.is_moving(pipeline_id, scrolled_node);
        let heard = self.take_told_unfinished(pipeline_id, scrolled_node);
        let glide = answered.or(heard).unwrap_or(0);
        if unfinished {
            self.told_unfinished
                .borrow_mut()
                .push((pipeline_id, scrolled_node, glide));
        }

        let _ = self.embedder_to_constellation_sender.send(
            EmbedderToConstellationMessage::SetScrollStates(
                pipeline_id,
                ScrollStateUpdate {
                    scrolled_node,
                    offsets,
                    unfinished,
                    stopped,
                    glide,
                    answer_only: answered.is_some(),
                },
            ),
        );
    }

    /// Take the node from those that script heard are on their way. Returns the number of its
    /// last glide, if it was one of them.
    fn take_told_unfinished(&self, pipeline_id: PipelineId, node: ExternalScrollId) -> Option<u32> {
        let mut told_unfinished = self.told_unfinished.borrow_mut();
        let index = told_unfinished
            .iter()
            .position(|&(told_pipeline, told, _)| told_pipeline == pipeline_id && told == node)?;
        Some(told_unfinished.swap_remove(index).2)
    }

    /// Script asked for the glide with this number, and what it asked for has been done.
    /// Script takes the node as gliding until it hears that it stands: the reports of a node
    /// that is on its way will say so, and one that is not gets its answer now.
    pub(crate) fn answer_glide(&self, pipeline_id: PipelineId, node: ExternalScrollId, glide: u32) {
        if self.scroll_glides.is_moving(pipeline_id, node) {
            self.take_told_unfinished(pipeline_id, node);
            self.told_unfinished
                .borrow_mut()
                .push((pipeline_id, node, glide));
        } else {
            self.send_scroll_report(pipeline_id, node, false, Some(glide));
        }
    }

    /// [`Self::answer_glide`] for a key that moves the viewport of the `WebView`.
    pub(crate) fn answer_viewport_glide(&self, glide: u32) {
        if let Some(root) = self.root_pipeline_id {
            self.answer_glide(root, root.root_scroll_id(), glide);
        }
    }

    /// A glide can end without a last move: something stopped it, it had no way to go, or its
    /// area has ended. Script heard that its node was on its way, so say that it stands.
    fn report_stopped_glides(&self) {
        let stopped: Vec<_> = self
            .told_unfinished
            .borrow()
            .iter()
            .filter(|&&(pipeline_id, node, _)| !self.scroll_glides.is_moving(pipeline_id, node))
            .map(|&(pipeline_id, node, _)| (pipeline_id, node))
            .collect();
        for (pipeline_id, node) in stopped {
            self.send_scroll_positions_to_layout_for_pipeline(pipeline_id, node);
        }
    }

    pub(crate) fn set_frame_tree_on_pipeline_details(
        &mut self,
        frame_tree: &SendableFrameTree,
        parent_pipeline_id: Option<PipelineId>,
    ) {
        let pipeline_id = frame_tree.pipeline.id;
        let pipeline_details = self.ensure_pipeline_details(pipeline_id);
        pipeline_details.pipeline = Some(frame_tree.pipeline.clone());
        pipeline_details.parent_pipeline_id = parent_pipeline_id;
        pipeline_details.children = frame_tree
            .children
            .iter()
            .map(|frame_tree| frame_tree.pipeline.id)
            .collect();

        for kid in &frame_tree.children {
            self.set_frame_tree_on_pipeline_details(kid, Some(pipeline_id));
        }
    }

    /// Sets or unsets the animations-running flag for the given pipeline. Returns
    /// true if the pipeline has started animating.
    pub(crate) fn change_pipeline_running_animations_state(
        &mut self,
        pipeline_id: PipelineId,
        animation_state: AnimationState,
    ) -> bool {
        let pipeline_details = self.ensure_pipeline_details(pipeline_id);
        let was_animating = pipeline_details.animating();
        match animation_state {
            AnimationState::AnimationsPresent => {
                pipeline_details.animations_running = true;
            },
            AnimationState::AnimationCallbacksPresent => {
                pipeline_details.animation_callbacks_running = true;
            },
            AnimationState::NoAnimationsPresent => {
                pipeline_details.animations_running = false;
            },
            AnimationState::AnimationCallbacksAbsent => {
                pipeline_details.animation_callbacks_running = false;
            },
        }
        let started_animating = !was_animating && pipeline_details.animating();

        self.update_animation_state();

        // It's important that an animation tick is triggered even if the
        // WebViewRenderer's overall animation state hasn't changed. It's possible that
        // the WebView was animating, but not producing new display lists. In that case,
        // no repaint will happen and thus no repaint will trigger the next animation tick.
        started_animating
    }

    /// Sets or unsets the throttled flag for the given pipeline. Returns
    /// true if the pipeline has started animating.
    pub(crate) fn set_throttled(&mut self, pipeline_id: PipelineId, throttled: bool) -> bool {
        let pipeline_details = self.ensure_pipeline_details(pipeline_id);
        let was_animating = pipeline_details.animating();
        pipeline_details.throttled = throttled;
        let started_animating = !was_animating && pipeline_details.animating();

        // Throttling a pipeline can cause it to be taken into the "not-animating" state.
        self.update_animation_state();

        // It's important that an animation tick is triggered even if the
        // WebViewRenderer's overall animation state hasn't changed. It's possible that
        // the WebView was animating, but not producing new display lists. In that case,
        // no repaint will happen and thus no repaint will trigger the next animation tick.
        started_animating
    }

    fn update_animation_state(&mut self) {
        self.animating = self.pipelines.values().any(PipelineDetails::animating);
        self.webview.set_animating(self.animating());
    }

    pub(crate) fn for_each_connected_pipeline(&self, callback: &mut impl FnMut(&PipelineDetails)) {
        if let Some(root_pipeline_id) = self.root_pipeline_id {
            self.for_each_connected_pipeline_internal(root_pipeline_id, callback);
        }
    }

    fn for_each_connected_pipeline_internal(
        &self,
        pipeline_id: PipelineId,
        callback: &mut impl FnMut(&PipelineDetails),
    ) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };
        callback(pipeline);
        for child_pipeline_id in &pipeline.children {
            self.for_each_connected_pipeline_internal(*child_pipeline_id, callback);
        }
    }

    /// Update touch-based animations (currently just fling) during a `RefreshDriver`-based
    /// frame tick. Returns `true` if we should continue observing frames (the fling is ongoing)
    /// or `false` if we should stop observing frames (the fling has finished).
    pub(crate) fn update_touch_handling_at_new_frame_start(&mut self) -> bool {
        let Some(fling_action) = self.touch_handler.notify_new_frame_start() else {
            return false;
        };

        self.on_scroll_window_event(
            Scroll::Delta((-fling_action.delta).into()),
            fling_action.cursor,
            // Fling is a continuation of a touch pan, so it must respect
            // `touch-action` like the originating touch gesture.
            ScrollType::Touch,
        );
        true
    }

    /// While a button that was pressed on the page is held, moves and buttons go to the
    /// document of the press, also outside its frame and outside the page, with positions in
    /// its own viewport (issue #2688). `None` if this event is not held by a press.
    fn hit_test_for_held_press(
        &mut self,
        render_api: &RenderApi,
        event: &InputEvent,
        point: DevicePoint,
    ) -> Option<PaintHitTestResult> {
        match event {
            InputEvent::MouseMove(event) if !event.is_compatibility_event_for_touch => {},
            InputEvent::MouseButton(event) => {
                // A button cannot be pressed twice: its release was lost, and the press with it.
                if event.action == MouseButtonAction::Down &&
                    self.pressed_buttons
                        .iter()
                        .any(|(pressed, ..)| *pressed == event.button)
                {
                    self.pressed_buttons.clear();
                }
            },
            _ => return None,
        }

        let pipeline_id = self.pressed_buttons.first()?.1.pipeline_id;
        // The frame was removed or shows another document now: the press went with it.
        if !self.connected_pipeline_ids().contains(&pipeline_id) {
            self.pressed_buttons.clear();
            return None;
        }

        let scale = self.device_pixels_per_page_pixel();
        // Where the document of the press is still under the pointer, perhaps below something
        // of another one, painting says where its viewport begins now.
        if let Some(hit) = self
            .hit_test(render_api, point)
            .into_iter()
            .find(|hit| hit.pipeline_id == pipeline_id)
        {
            let origin = point.to_vector() - (hit.point_in_viewport * scale).to_vector();
            for (_, _, pressed_origin) in &mut self.pressed_buttons {
                *pressed_origin = origin;
            }
            return Some(hit);
        }

        let (_, pressed_hit, origin) = self.pressed_buttons.first()?;
        let mut hit = pressed_hit.clone();
        hit.point_in_viewport = (point - *origin) / scale;
        Some(hit)
    }

    /// What two fingers have made of the view, for the scroll bars.
    pub(crate) fn zoomed_view(&self) -> ZoomedView {
        let factor = self.pinch_zoom.zoom_factor().0;
        if factor <= 1. {
            return ZoomedView::NONE;
        }
        // From a length before the magnification to pixels of the page as it is seen.
        let scale = factor / self.device_pixels_per_page_pixel().get();
        let transform = self.pinch_zoom.transform();
        let size = self.rect.size();
        ZoomedView {
            factor,
            shift: (
                -transform.m31 / factor * scale,
                -transform.m32 / factor * scale,
            ),
            most: (
                (size.width - size.width / factor) * scale,
                (size.height - size.height / factor) * scale,
            ),
        }
    }

    /// The scroll bars that the page has now.
    pub(crate) fn page_bars(&self) -> Option<PageBars> {
        if !pref!(gfx_scroll_bars_enabled) || self.fullscreen {
            return None;
        }
        let pipeline_id = self.root_pipeline_id?;
        let tree = &self.pipelines.get(&pipeline_id)?.scroll_tree;
        PageBars::of(
            tree,
            scroll_bar::root_node(pipeline_id),
            self.zoomed_view(),
            self.rect.size(),
            self.hidpi_scale_factor.get(),
        )
    }

    /// Returns whether the value changed.
    pub(crate) fn set_fullscreen(&mut self, fullscreen: bool) -> bool {
        std::mem::replace(&mut self.fullscreen, fullscreen) != fullscreen
    }

    /// Whether this event of the pointer is a scroll bar's, and not the page's.
    fn take_for_scroll_bar(&mut self, event: &InputEvent) -> Taken {
        let device =
            |point: WebViewPoint| point.as_device_point(self.device_pixels_per_page_pixel());
        let page_holds = !self.pressed_buttons.is_empty();
        match event {
            // A finger goes through the bar to the page (SB11).
            InputEvent::MouseMove(event) if !event.is_compatibility_event_for_touch => {
                let point = device(event.point);
                self.bar_pointer.moved(self.page_bars(), point, page_holds)
            },
            InputEvent::MouseButton(event) => {
                let point = device(event.point);
                let bars = self.page_bars();
                match event.action {
                    MouseButtonAction::Down => {
                        let zoomed = self.zoomed_view();
                        let tree = self
                            .root_pipeline_id
                            .and_then(|id| self.pipelines.get(&id))
                            .map(|details| &details.scroll_tree);
                        let taken = self.bar_pointer.pressed(
                            bars,
                            tree,
                            zoomed,
                            self.root_pipeline_id,
                            event.button,
                            point,
                            page_holds,
                        );
                        // A thumb that is taken holds the page: a glide does not go on under it.
                        if self.bar_pointer.is_dragging() {
                            self.scroll_glides.drop_steps();
                            self.report_stopped_glides();
                        }
                        taken
                    },
                    MouseButtonAction::Up => self.bar_pointer.released(bars, event.button, point),
                }
            },
            InputEvent::MouseLeftViewport(_) => self.bar_pointer.left_view(),
            _ => Taken::No,
        }
    }

    /// Tell layout when a thumb is taken or let go, if that is news to it: while one is held,
    /// its lists hold the whole page.
    fn tell_of_held_scroll_bar(&mut self) {
        let held = self.bar_pointer.held_page();
        let told = std::mem::replace(&mut self.told_bar_held, held);
        if told == held {
            return;
        }
        for (pipeline_id, held) in [(told, false), (held, true)] {
            if let Some(pipeline_id) = pipeline_id &&
                let Err(error) = self.embedder_to_constellation_sender.send(
                    EmbedderToConstellationMessage::SetScrollBarHeld(pipeline_id, held),
                )
            {
                warn!("Sending the state of a scroll bar failed ({error:?}).");
            }
        }
    }

    /// Tell the page that the pointer has left it for a scroll bar: its `:hover` ends, and
    /// the pointer is an arrow, at once and not only when script has heard of it.
    fn pointer_leaves_for_scroll_bar(&self) {
        self.webview.set_default_cursor();
        let event: InputEventAndId = InputEvent::MouseLeftViewport(Default::default()).into();
        if let Err(error) = self.embedder_to_constellation_sender.send(
            EmbedderToConstellationMessage::ForwardInputEvent(self.id, event, None),
        ) {
            warn!("Sending event to constellation failed ({error:?}).");
        }
    }

    /// Move the page, and a zoomed view over it, to where a held thumb has them now. Of many
    /// moves of the pointer between two pictures only the last counts.
    pub(crate) fn follow_scroll_bar_drag(&mut self) -> (PinchZoomResult, Vec<ScrollResult>) {
        let zoomed = self.zoomed_view();
        let bars = self.page_bars();
        let tree = self
            .root_pipeline_id
            .and_then(|id| self.pipelines.get(&id))
            .map(|details| &details.scroll_tree);
        let step = self
            .bar_pointer
            .drag_step(bars, tree, zoomed, self.root_pipeline_id);
        // A drag also ends when its bar or its page is gone.
        self.tell_of_held_scroll_bar();
        let Some((axis, by)) = step else {
            return (PinchZoomResult::DidNotPinchZoom, Vec::new());
        };
        let by = match axis {
            scroll_bar::Axis::Vertical => LayoutVector2D::new(0., by),
            scroll_bar::Axis::Horizontal => LayoutVector2D::new(by, 0.),
        };
        // As a wheel: the zoomed view first, and the page for the rest.
        let (pinch_zoom_result, results) = self.scroll_viewport_by_delta(by);
        if pinch_zoom_result == PinchZoomResult::DidPinchZoom && results.is_empty() {
            self.send_pinch_zoom_infos_to_script();
        }
        if pinch_zoom_result == PinchZoomResult::DidPinchZoom {
            self.webview.notify_viewport_updated();
        }
        self.report_stopped_glides();
        (pinch_zoom_result, results)
    }

    /// Take the step that a press on a track asks for at `now`, as the Page Down or Page Up
    /// key does. Returns also when to be asked again.
    pub(crate) fn follow_scroll_bar_track(
        &mut self,
        now: Instant,
    ) -> (PinchZoomResult, Vec<ScrollResult>, Option<Duration>) {
        let zoomed = self.zoomed_view();
        let bars = self.page_bars();
        let root = self.root_pipeline_id;
        let tree = root
            .and_then(|id| self.pipelines.get(&id))
            .map(|details| &details.scroll_tree);
        let on_the_way = root
            .zip(tree)
            .and_then(|(root, tree)| {
                let node = scroll_bar::root_node(root);
                let destination = self.scroll_glides.destination(root, node)?;
                Some(destination - tree.scroll_offset(node)?)
            })
            .unwrap_or_default();
        let step = self
            .bar_pointer
            .track_step(bars, tree, zoomed, root, on_the_way, now);
        let Some((axis, by, repeat)) = step.by else {
            return (PinchZoomResult::DidNotPinchZoom, Vec::new(), step.wait);
        };
        let by = match axis {
            scroll_bar::Axis::Vertical => LayoutVector2D::new(0., by),
            scroll_bar::Axis::Horizontal => LayoutVector2D::new(by, 0.),
        };
        let (pinch_zoom_result, results) = self.scroll_viewport_by_key(by, repeat);
        if pinch_zoom_result == PinchZoomResult::DidPinchZoom {
            if results.is_empty() {
                self.send_pinch_zoom_infos_to_script();
            }
            self.webview.notify_viewport_updated();
        }
        (pinch_zoom_result, results, step.wait)
    }

    fn dispatch_input_event_with_hit_testing(
        &mut self,
        render_api: &RenderApi,
        event: InputEventAndId,
    ) -> Option<Option<(PipelineId, ScriptBlocks)>> {
        let event_point = event
            .event
            .point()
            .map(|point| point.as_device_point(self.device_pixels_per_page_pixel()));
        let is_touch_down = matches!(
            &event.event,
            InputEvent::Touch(TouchEvent {
                event_type: TouchEventType::Down,
                ..
            })
        );
        let hit_test_result = match event_point {
            Some(point) => {
                let hit_test_result = match event.event {
                    InputEvent::Touch(_) => self.touch_handler.get_hit_test_result_cache_value(),
                    _ => None,
                }
                .or_else(|| self.hit_test_for_held_press(render_api, &event.event, point))
                .or_else(|| self.hit_test(render_api, point).into_iter().nth(0));
                if hit_test_result.is_none() {
                    warn!("Empty hit test result for input event, ignoring.");
                    return None;
                }
                hit_test_result
            },
            None => None,
        };

        if let (InputEvent::MouseButton(button_event), Some(point), Some(hit)) =
            (&event.event, event_point, &hit_test_result)
        {
            let button = button_event.button;
            self.pressed_buttons
                .retain(|(pressed, ..)| *pressed != button);
            if button_event.action == MouseButtonAction::Down {
                let scale = self.device_pixels_per_page_pixel();
                let origin = point.to_vector() - (hit.point_in_viewport * scale).to_vector();
                self.pressed_buttons.push((button, hit.clone(), origin));
            }
        }

        // For touch-down, capture the hit node's `touch-action` and scrollable axes
        // from the scroll tree, intersected with the hit test item's restriction, so
        // the pan axis-lock policy can be decided at pan-start.
        if is_touch_down && let Some(hit) = &hit_test_result {
            let policy_input = self
                .pipelines
                .get(&hit.pipeline_id)
                .and_then(|pipeline_details| {
                    pipeline_details
                        .scroll_tree
                        .touch_action_and_scrollable_axes_for(hit.external_scroll_id)
                })
                .map(
                    |(touch_action, scrollable_x, scrollable_y)| PanPolicyInput {
                        touch_action: touch_action.intersect(hit.touch_action),
                        scrollable_x,
                        scrollable_y,
                    },
                );
            if let Some(input) = policy_input {
                self.touch_handler.set_pan_policy_input(input);
            }
        }

        // What a scroll over this place waits for: the listeners there and around it.
        let hit_place = hit_test_result.as_ref().map(|hit| {
            let everywhere = self
                .pipelines
                .get(&hit.pipeline_id)
                .map_or(ScriptBlocks::ALL, |details| details.blocks_everywhere);
            (hit.pipeline_id, everywhere.union(hit.blocks))
        });
        if is_touch_down && let Some((_, blocks)) = hit_place {
            self.touch_handler.note_touch_down_place(blocks.touch);
        }
        if let Err(error) = self.embedder_to_constellation_sender.send(
            EmbedderToConstellationMessage::ForwardInputEvent(self.id, event, hit_test_result),
        ) {
            warn!("Sending event to constellation failed ({error:?}).");
            None
        } else {
            Some(hit_place)
        }
    }

    pub(crate) fn notify_input_event(
        &mut self,
        render_api: &RenderApi,
        repaint_reason: &Cell<RepaintReason>,
        event_and_id: InputEventAndId,
    ) -> bool {
        if let InputEvent::Touch(touch_event) = event_and_id.event {
            return self.on_touch_event(render_api, repaint_reason, touch_event, event_and_id.id);
        }

        let taken = self.take_for_scroll_bar(&event_and_id.event);
        self.tell_of_held_scroll_bar();
        match taken {
            Taken::No => {},
            taken => {
                if taken == Taken::YesAndLeaves {
                    self.pointer_leaves_for_scroll_bar();
                }
                // Not sent: the caller tells the embedder that it is handled.
                return false;
            },
        }

        let id = event_and_id.id;
        let wheel_event = match event_and_id.event {
            InputEvent::Wheel(wheel_event) => Some(wheel_event),
            _ => None,
        };
        let sent = self.dispatch_input_event_with_hit_testing(render_api, event_and_id);

        // A wheel that was not sent gets no answer and moves nothing.
        if let Some(wheel_event) = wheel_event &&
            let Some(place) = sent
        {
            // Where no script could prevent the scroll, it does not wait for script's answer,
            // which comes late while script is busy.
            let at_once = place.is_some_and(|(_, blocks)| !blocks.wheel);
            if at_once {
                self.scroll_by_wheel(wheel_event);
            } else {
                // The answer is handled on this thread, so never before this.
                let deadline = self.begin_script_wait();
                self.pending_wheel_events
                    .insert(id, (wheel_event, deadline));
            }
        }
        sent.is_some()
    }

    fn send_touch_event(
        &mut self,
        render_api: &RenderApi,
        event: TouchEvent,
        id: InputEventId,
    ) -> bool {
        let cancelable = event.is_cancelable();
        let event_type = event.event_type;
        let suppressed = event.suppress_touchmove;

        let input_event_and_id = InputEventAndId {
            event: InputEvent::Touch(event),
            id,
        };

        let result = self
            .dispatch_input_event_with_hit_testing(render_api, input_event_and_id)
            .is_some();

        // We only post-process events that are actually cancelable. Uncancelable ones
        // are processed immediately and can be ignored once they have been sent to the
        // Constellation. Moves within the slop are not post-processed either.
        if cancelable && !suppressed && result {
            // Only what may still hold a scroll back has a time limit.
            let deadline = (matches!(event_type, TouchEventType::Down | TouchEventType::Move) &&
                !self
                    .touch_handler
                    .move_allowed(self.touch_handler.current_sequence_id))
            .then(|| self.begin_script_wait());
            self.touch_handler.add_pending_touch_input_event(
                id,
                event.touch_id,
                event_type,
                deadline,
            );
        }

        result
    }

    pub(crate) fn on_touch_event(
        &mut self,
        render_api: &RenderApi,
        repaint_reason: &Cell<RepaintReason>,
        event: TouchEvent,
        id: InputEventId,
    ) -> bool {
        let result = match event.event_type {
            TouchEventType::Down => self.on_touch_down(render_api, event, id),
            TouchEventType::Move => self.on_touch_move(render_api, event, id),
            TouchEventType::Up => self.on_touch_up(render_api, event, id),
            TouchEventType::Cancel => self.on_touch_cancel(render_api, event, id),
        };

        self.touch_handler
            .add_touch_move_refresh_observer_if_necessary(
                self.refresh_driver.clone(),
                repaint_reason,
            );
        result
    }

    fn on_touch_down(
        &mut self,
        render_api: &RenderApi,
        event: TouchEvent,
        id: InputEventId,
    ) -> bool {
        let point = event
            .point
            .as_device_point(self.device_pixels_per_page_pixel());
        // A finger on the page holds it where it is.
        self.scroll_glides.clear();
        self.report_stopped_glides();
        self.touch_handler.on_touch_down(event.touch_id, point);
        self.send_touch_event(render_api, event, id)
    }

    fn on_touch_move(
        &mut self,
        render_api: &RenderApi,
        mut event: TouchEvent,
        id: InputEventId,
    ) -> bool {
        let point = event
            .point
            .as_device_point(self.device_pixels_per_page_pixel());
        let action = self.touch_handler.on_touch_move(
            event.touch_id,
            point,
            self.device_pixels_per_page_pixel_not_including_pinch_zoom()
                .get(),
        );
        if let Some(action) = action {
            // if first move processed and allowed, we directly process the move event,
            // without waiting for the script handler.
            if self
                .touch_handler
                .move_allowed(self.touch_handler.current_sequence_id)
            {
                // https://w3c.github.io/touch-events/#cancelability
                event.disable_cancelable();
                self.pending_scroll_zoom_events.push(action);
            }
        }
        let mut reached_constellation = false;
        // When the event is touchmove, if the script thread is processing the touch
        // move event, we skip sending the event to the script thread.
        // This prevents the script thread from stacking up for a large amount of time.
        match self
            .touch_handler
            .move_dispatch(self.touch_handler.current_sequence_id, event.pointer_type)
        {
            MoveDispatch::Drop => return false,
            MoveDispatch::WithinSlop => event.suppress_touchmove = true,
            MoveDispatch::Dispatch => {},
        }
        if !self.touch_handler.is_handling_touch_move_for_touch_id(
            self.touch_handler.current_sequence_id,
            event.touch_id,
        ) {
            reached_constellation = self.send_touch_event(render_api, event, id);
            if reached_constellation && event.is_cancelable() && !event.suppress_touchmove {
                self.touch_handler.set_handling_touch_move_for_touch_id(
                    self.touch_handler.current_sequence_id,
                    event.touch_id,
                    TouchIdMoveTracking::Track,
                );
            }
        }
        reached_constellation
    }

    fn on_touch_up(
        &mut self,
        render_api: &RenderApi,
        mut event: TouchEvent,
        id: InputEventId,
    ) -> bool {
        let point = event
            .point
            .as_device_point(self.device_pixels_per_page_pixel());
        // Tag taps so script can generate the compatibility mouse events.
        if self.touch_handler.on_touch_up(event.touch_id, point) {
            event.can_synthesize_mouse_events = true;
        }
        self.send_touch_event(render_api, event, id)
    }

    fn on_touch_cancel(
        &mut self,
        render_api: &RenderApi,
        event: TouchEvent,
        id: InputEventId,
    ) -> bool {
        let point = event
            .point
            .as_device_point(self.device_pixels_per_page_pixel());
        self.touch_handler.on_touch_cancel(event.touch_id, point);
        self.send_touch_event(render_api, event, id)
    }

    fn on_touch_event_processed(
        &mut self,
        pending_touch_input_event: PendingTouchInputEvent,
        result: InputEventResult,
    ) {
        let PendingTouchInputEvent {
            sequence_id,
            event_type,
            touch_id,
            ..
        } = pending_touch_input_event;

        // A move that was allowed because script took too long stays allowed.
        let too_late = self.touch_handler.scrolls_regardless(sequence_id);

        // A touch is left to the paint side only if neither script nor a
        // user agent widget processed it.
        if result.intersects(InputEventResult::DefaultPrevented | InputEventResult::Consumed) &&
            !(too_late && matches!(event_type, TouchEventType::Move))
        {
            debug!(
                "Touch event {:?} in sequence {:?} prevented or consumed",
                event_type, sequence_id
            );
            match event_type {
                TouchEventType::Down => {
                    // prevents both click and move
                    self.touch_handler.prevent_click(sequence_id);
                    self.touch_handler.prevent_move(sequence_id);
                    self.touch_handler
                        .remove_pending_touch_move_actions(sequence_id);
                },
                TouchEventType::Move => {
                    // script thread processed the touch move event, mark this false.
                    if let Some(info) = self.touch_handler.get_touch_sequence_mut(sequence_id) {
                        info.prevent_move = TouchMoveAllowed::Prevented;
                        if let TouchSequenceState::PendingFling { .. } = info.state {
                            info.state = TouchSequenceState::Finished;
                        }
                        self.touch_handler.set_handling_touch_move_for_touch_id(
                            self.touch_handler.current_sequence_id,
                            touch_id,
                            TouchIdMoveTracking::Remove,
                        );
                        self.touch_handler
                            .remove_pending_touch_move_actions(sequence_id);
                    }
                },
                TouchEventType::Up => {
                    // Note: We don't have to consider PendingFling here, since we handle that
                    // in the DefaultAllowed case of the touch_move event.
                    // Note: Removing can and should fail, if we still have an active Fling,
                    let Some(info) = &mut self.touch_handler.get_touch_sequence_mut(sequence_id)
                    else {
                        // The sequence ID could already be removed, e.g. if Fling finished,
                        // before the touch_up event was handled (since fling can start
                        // immediately if move was previously allowed, and clicks are anyway not
                        // happening from fling).
                        return;
                    };
                    match info.state {
                        TouchSequenceState::PendingClick => {
                            info.state = TouchSequenceState::Finished;
                            self.touch_handler.remove_touch_sequence(sequence_id);
                        },
                        TouchSequenceState::Flinging { .. } => {
                            // We can't remove the touch sequence yet
                        },
                        TouchSequenceState::Finished => {
                            self.touch_handler.remove_touch_sequence(sequence_id);
                        },
                        TouchSequenceState::Touching |
                        TouchSequenceState::Panning { .. } |
                        TouchSequenceState::Pinching |
                        TouchSequenceState::MultiTouch |
                        TouchSequenceState::PendingFling { .. } => {
                            // It's possible to transition from Pinch to pan, Which means that
                            // a touch_up event for a pinch might have arrived here, but we
                            // already transitioned to pan or even PendingFling.
                            // We don't need to do anything in these cases though.
                        },
                    }
                },
                TouchEventType::Cancel => {
                    // We could still have pending event handlers, so we remove the pending
                    // actions, and try to remove the touch sequence.
                    self.touch_handler
                        .remove_pending_touch_move_actions(sequence_id);
                    self.touch_handler.try_remove_touch_sequence(sequence_id);
                },
            }
        } else {
            debug!(
                "Touch event {:?} in sequence {:?} allowed",
                event_type, sequence_id
            );
            match event_type {
                TouchEventType::Down => {},
                TouchEventType::Move => {
                    self.pending_scroll_zoom_events.extend(
                        self.touch_handler
                            .take_pending_touch_move_actions(sequence_id),
                    );
                    self.touch_handler.set_handling_touch_move_for_touch_id(
                        self.touch_handler.current_sequence_id,
                        touch_id,
                        TouchIdMoveTracking::Remove,
                    );
                    if let Some(info) = self.touch_handler.get_touch_sequence_mut(sequence_id) &&
                        info.prevent_move == TouchMoveAllowed::Pending
                    {
                        info.prevent_move = TouchMoveAllowed::Allowed;
                        if let TouchSequenceState::PendingFling { velocity, point } = info.state {
                            info.state = TouchSequenceState::Flinging { velocity, point }
                        }
                    }
                },
                TouchEventType::Up => {
                    let Some(info) = self.touch_handler.get_touch_sequence_mut(sequence_id) else {
                        // The sequence was already removed because there is no default action.
                        return;
                    };
                    match info.state {
                        TouchSequenceState::PendingClick => {
                            info.state = TouchSequenceState::Finished;
                            self.touch_handler.remove_touch_sequence(sequence_id);
                        },
                        TouchSequenceState::Flinging { .. } => {
                            // We can't remove the touch sequence yet
                        },
                        TouchSequenceState::Finished => {
                            self.touch_handler.remove_touch_sequence(sequence_id);
                        },
                        TouchSequenceState::Panning { .. } |
                        TouchSequenceState::Pinching |
                        TouchSequenceState::PendingFling { .. } => {
                            // It's possible to transition from Pinch to pan, Which means that
                            // a touch_up event for a pinch might have arrived here, but we
                            // already transitioned to pan or even PendingFling.
                            // We don't need to do anything in these cases though.
                        },
                        TouchSequenceState::MultiTouch | TouchSequenceState::Touching => {
                            // We transitioned to touching from multi-touch or pinching.
                        },
                    }
                },
                TouchEventType::Cancel => {
                    self.touch_handler
                        .remove_pending_touch_move_actions(sequence_id);
                    self.touch_handler.try_remove_touch_sequence(sequence_id);
                },
            }
        }
    }

    pub(crate) fn notify_scroll_event(&mut self, scroll: Scroll, point: WebViewPoint) {
        let point = point.as_device_point(self.device_pixels_per_page_pixel());
        self.on_scroll_window_event(scroll, point, ScrollType::InputEvents);
    }

    fn on_scroll_window_event(
        &mut self,
        scroll: Scroll,
        cursor: DevicePoint,
        scroll_type: ScrollType,
    ) {
        self.pending_scroll_zoom_events
            .push(ScrollZoomEvent::Scroll(ScrollEvent {
                scroll,
                point: cursor,
                scroll_type,
                from_wheel: false,
            }));
    }

    /// Process pending scroll events for this [`WebViewRenderer`]. Returns a tuple containing:
    ///
    ///  - A boolean that is true if a zoom occurred.
    ///  - A [`ScrollResult`] for each scroll node that moved.
    ///
    /// It is up to the caller to ensure that these events update the rendering appropriately.
    pub(crate) fn process_pending_scroll_and_pinch_zoom_events(
        &mut self,
        render_api: &RenderApi,
    ) -> (PinchZoomResult, Vec<ScrollResult>) {
        let released = self.take_released_steps(Instant::now());
        if self.pending_scroll_zoom_events.is_empty() && released.is_empty() {
            return (PinchZoomResult::DidNotPinchZoom, Vec::new());
        }

        // Batch up all scroll events and changes to pinch zoom into a single change, or
        // else we'll do way too much painting.
        let mut combined_scroll_event: Option<ScrollEvent> = None;
        let mut new_pinch_zoom = self.pinch_zoom;
        let device_pixels_per_page_pixel = self.device_pixels_per_page_pixel();
        let mut glide_steps = Vec::new();

        for scroll_event in self.pending_scroll_zoom_events.drain(..) {
            match scroll_event {
                ScrollZoomEvent::PinchZoom(magnification, center) => {
                    let new_factor = self
                        .viewport_description
                        .clamp_zoom(self.pinch_zoom.zoom_factor().0 * magnification);
                    new_pinch_zoom.set_zoom(new_factor, center);
                },
                ScrollZoomEvent::Glide(step) => glide_steps.push(step),
                ScrollZoomEvent::Scroll(scroll_event_info) => {
                    let combined_event = match combined_scroll_event.as_mut() {
                        None => {
                            combined_scroll_event = Some(scroll_event_info);
                            continue;
                        },
                        Some(combined_event) => combined_event,
                    };

                    match (combined_event.scroll, scroll_event_info.scroll) {
                        (Scroll::Delta(old_delta), Scroll::Delta(new_delta)) => {
                            let old_delta =
                                old_delta.as_device_vector(device_pixels_per_page_pixel);
                            let new_delta =
                                new_delta.as_device_vector(device_pixels_per_page_pixel);
                            combined_event.scroll = Scroll::Delta((old_delta + new_delta).into());
                        },
                        (Scroll::Start, _) | (Scroll::End, _) => {
                            // Once we see Start or End, we shouldn't process any more scrolls.
                        },
                        (_, Scroll::Start) | (_, Scroll::End) => {
                            // If this is an event which is scrolling to the start or end of the page,
                            // disregard other pending scrolls.
                            *combined_event = scroll_event_info;
                        },
                    }
                },
            }
        }

        // When zoomed in via pinch zoom, first try to move the center of the zoom and use the rest
        // of the delta for scrolling. This allows moving the zoomed into viewport around in the
        // unzoomed viewport before actually scrolling the underlying layers.
        if let Some(combined_scroll_event) = combined_scroll_event.as_mut() {
            new_pinch_zoom.pan(
                &mut combined_scroll_event.scroll,
                self.device_pixels_per_page_pixel(),
            )
        }

        let mut scroll_results = Vec::new();
        let mut released_glides = Vec::new();
        for held in released {
            if held.glide {
                released_glides.push(held);
            } else {
                // What scrolls at once takes over from the person's glides.
                self.scroll_glides.drop_steps();
                let result = self.scroll_hit_nodes(held.hits, held.step);
                scroll_results.extend(self.finish_scroll(result));
            }
        }

        // What scrolls at once takes over from the person's glides, and from a smooth scroll
        // of the node that it moves.
        if combined_scroll_event.is_some() {
            self.scroll_glides.drop_steps();
        }

        let mut held_back = false;
        let scroll_result = combined_scroll_event.and_then(|combined_event| {
            let hits = self.hit_test_for_scroll(render_api, combined_event.point.to_f32());
            if self.waits_for_layout(&hits, combined_event) {
                self.hold_step(combined_event, false, hits);
                held_back = true;
                return None;
            }
            self.scroll_hit_nodes(hits, combined_event)
        });
        if !held_back {
            scroll_results.extend(self.finish_scroll(scroll_result));
        }
        self.report_stopped_glides();

        // Additionally notify pinch zoom update to the script.
        let pinch_zoom_result = self.set_pinch_zoom(new_pinch_zoom);
        if pinch_zoom_result == PinchZoomResult::DidPinchZoom {
            self.send_pinch_zoom_infos_to_script();
            // Pinch zoom changes the viewport transform without touching the pipeline, so no reflow
            // will occur. Notify the embedding layer so it can refresh the accessibility root node,
            // whose transform scales by the pinch zoom.
            self.webview.notify_viewport_updated();
        }

        if !glide_steps.is_empty() || !released_glides.is_empty() {
            let now = Instant::now();
            for held in released_glides {
                if let Some(delta) = self.glide_delta(held.step) {
                    self.scroll_glides.turn_back(delta, None);
                    self.glide_over_hits(&held.hits, delta, held.step.scroll_type, now);
                }
            }
            for step in glide_steps {
                self.start_glide(render_api, step, now);
            }
            // The first picture moves already.
            let first = self.advance_scroll_glides(now);
            self.observe_scroll_glides(!first.is_empty());
            scroll_results.extend(first);
        }

        (pinch_zoom_result, scroll_results)
    }

    /// Send the scroll node that a step of a wheel at this point moves on its way. The node is
    /// chosen as if the glides that are on their way had arrived, so that a step at the end of
    /// an inner area passes on to the page, as it does without gliding.
    fn start_glide(&mut self, render_api: &RenderApi, step: ScrollEvent, now: Instant) {
        let Some(delta) = self.glide_delta(step) else {
            return;
        };
        self.scroll_glides.turn_back(delta, None);

        let hits = self.hit_test(render_api, step.point);
        if self.waits_for_layout(&hits, step) {
            self.hold_step(step, true, hits);
            return;
        }
        self.glide_over_hits(&hits, delta, step.scroll_type, now);
    }

    /// How far a step of a wheel goes, in the pixels of layout.
    fn glide_delta(&self, step: ScrollEvent) -> Option<LayoutVector2D> {
        let Scroll::Delta(delta) = step.scroll else {
            return None;
        };
        let scale = self.device_pixels_per_page_pixel();
        Some((delta.as_device_vector(scale) / scale).cast_unit())
    }

    /// Whether this step has to wait: it is a wheel's, the page that it is over has a layout
    /// outstanding, and either the innermost box that it is over has nothing to scroll yet, so
    /// that what is behind would move in its place, or nothing at all would move.
    fn waits_for_layout(&self, hits: &[PaintHitTestResult], step: ScrollEvent) -> bool {
        let Some(delta) = self.glide_delta(step) else {
            return false;
        };
        let Some(first) = hits.first() else {
            return false;
        };
        let Some(details) = self.pipelines.get(&first.pipeline_id) else {
            return false;
        };
        // Zoomed in with two fingers, a step first moves what of the page is looked at.
        if !step.from_wheel || !details.layout_outstanding || self.pinch_zoom.zoom_factor().0 != 1.0
        {
            return false;
        }
        if details
            .scroll_tree
            .innermost_box_has_no_room(first.external_scroll_id, delta)
        {
            return true;
        }
        let mut previous_pipeline_id = None;
        !hits.iter().any(|hit| {
            previous_pipeline_id.replace(hit.pipeline_id) != Some(hit.pipeline_id) &&
                self.pipelines.get(&hit.pipeline_id).is_some_and(|details| {
                    details
                        .scroll_tree
                        .scroll_target(hit.external_scroll_id, delta, step.scroll_type, |node| {
                            self.scroll_glides.destination(hit.pipeline_id, node)
                        })
                        .is_some()
                })
        })
    }

    fn hold_step(&mut self, step: ScrollEvent, glide: bool, hits: Vec<PaintHitTestResult>) {
        let limit = Duration::from_millis(pref!(input_wheel_layout_wait_ms).max(0) as u64);
        self.held_steps.push(HeldStep {
            step,
            glide,
            hits,
            deadline: Instant::now() + limit,
        });
        self.new_script_wait = Some(limit);
    }

    /// The held steps that are to be tried now: a new list of the page has brought something
    /// to scroll, or ended what was outstanding, or they have waited long enough.
    fn take_released_steps(&mut self, now: Instant) -> Vec<HeldStep> {
        let mut released = Vec::new();
        for held in std::mem::take(&mut self.held_steps) {
            let there = held.hits.first().is_some_and(|hit| {
                self.pipelines.contains_key(&hit.pipeline_id) &&
                    !self.left_pipelines.contains(&hit.pipeline_id)
            });
            if !there {
                continue;
            }
            if held.deadline <= now || !self.waits_for_layout(&held.hits, held.step) {
                released.push(held);
            } else {
                self.held_steps.push(held);
            }
        }
        released
    }

    /// Glide the innermost node of these that a step by `delta` moves.
    fn glide_over_hits(
        &mut self,
        hits: &[PaintHitTestResult],
        delta: LayoutVector2D,
        scroll_type: ScrollType,
        now: Instant,
    ) {
        let mut previous_pipeline_id = None;
        for hit_test_result in hits {
            let pipeline_id = hit_test_result.pipeline_id;
            if previous_pipeline_id.replace(pipeline_id) == Some(pipeline_id) {
                continue;
            }
            let Some(details) = self.pipelines.get(&pipeline_id) else {
                return;
            };
            let target = details.scroll_tree.scroll_target(
                hit_test_result.external_scroll_id,
                delta,
                scroll_type,
                |node| self.scroll_glides.destination(pipeline_id, node),
            );
            if let Some((node, destination)) = target &&
                let Some(offset) = details.scroll_tree.scroll_offset(node)
            {
                self.scroll_glides
                    .go_to(pipeline_id, node, offset, destination, now);
                return;
            }
        }
    }

    /// Take hold of the innermost area at this point that a person can scroll, to drive it at
    /// a speed (issue #1227). Returns whether it can go sideways and up and down, or `None`
    /// if nothing at the point can move.
    pub(crate) fn start_autoscroll(
        &mut self,
        render_api: &RenderApi,
        point: DevicePoint,
    ) -> Option<(bool, bool)> {
        self.stop_autoscroll();
        // Only the first hit of each pipeline, as for the wheel: the further ones lie behind it.
        let mut previous_pipeline_id = None;
        for hit_test_result in self.hit_test(render_api, point) {
            let pipeline_id = hit_test_result.pipeline_id;
            if previous_pipeline_id.replace(pipeline_id) == Some(pipeline_id) {
                continue;
            }
            let found = self.pipelines.get(&pipeline_id).and_then(|details| {
                details
                    .scroll_tree
                    .scrollable_node_or_ancestor(hit_test_result.external_scroll_id)
            });
            if let Some((node, sideways, up_and_down)) = found {
                self.scroll_glides.drive(pipeline_id, node, Instant::now());
                // The glides that this stopped stand now.
                self.report_stopped_glides();
                return Some((sideways, up_and_down));
            }
        }
        None
    }

    /// Scroll the area of [`Self::start_autoscroll`] at this speed, in device pixels a second.
    pub(crate) fn set_autoscroll_speed(&mut self, speed: DeviceVector2D) {
        let scale = self.device_pixels_per_page_pixel();
        let speed: LayoutVector2D = (speed / scale).cast_unit();
        self.scroll_glides.set_speed(speed, Instant::now());
        self.observe_scroll_glides(false);
    }

    pub(crate) fn stop_autoscroll(&mut self) {
        self.scroll_glides.stop_driving();
    }

    /// Move the scroll nodes that are on their way to where they are at `now`.
    pub(crate) fn advance_scroll_glides(&mut self, now: Instant) -> Vec<ScrollResult> {
        let pipelines = &mut self.pipelines;
        let mut scroll_results = Vec::new();
        self.scroll_glides
            .advance(now, |pipeline_id, node, change, source| {
                let Some(details) = pipelines.get_mut(&pipeline_id) else {
                    return false;
                };
                let Some(offset) = details.scroll_tree.scroll_offset(node).and_then(|offset| {
                    details
                        .scroll_tree
                        .set_scroll_offset_for_node_with_external_scroll_id(
                            node,
                            change.applied_to(offset),
                            // A script may scroll what the person may not.
                            match source {
                                Source::Person => ScrollType::InputEvents,
                                Source::Script => ScrollType::Script,
                            },
                        )
                }) else {
                    return false;
                };
                scroll_results.push(ScrollResult {
                    hit_test_result: PaintHitTestResult {
                        pipeline_id,
                        point_in_viewport: Default::default(),
                        external_scroll_id: node,
                        // Nothing was touched. No restriction.
                        touch_action: TouchAction::Auto,
                        blocks: Default::default(),
                    },
                    external_scroll_id: node,
                    offset,
                });
                true
            });
        for scroll_result in &scroll_results {
            self.send_scroll_positions_to_layout_for_pipeline(
                scroll_result.hit_test_result.pipeline_id,
                scroll_result.external_scroll_id,
            );
        }
        self.report_stopped_glides();
        scroll_results
    }

    /// A scrolling key moves this node by `delta`, as far as it can go. It glides there,
    /// unless the person asks for less motion.
    pub(crate) fn scroll_node_by_key(
        &mut self,
        pipeline_id: PipelineId,
        node: ExternalScrollId,
        delta: LayoutVector2D,
        repeat: bool,
        now: Instant,
    ) -> Vec<ScrollResult> {
        // A content process chooses these numbers, and one that is not finite would never
        // arrive.
        if !delta.x.is_finite() || !delta.y.is_finite() {
            return vec![];
        }
        // Where the node is now, not where the last picture had it.
        let mut scroll_results = self.advance_scroll_glides(now);
        // A key for a node that is not there turns nothing back.
        let found = self
            .pipelines
            .get(&pipeline_id)
            .and_then(|details| details.scroll_tree.scroll_offset(node));
        if found.is_none() {
            return scroll_results;
        }
        self.scroll_glides.turn_back(delta, Some(pipeline_id));
        let pending = self.scroll_glides.destination(pipeline_id, node);
        let Some(details) = self.pipelines.get_mut(&pipeline_id) else {
            return scroll_results;
        };
        let tree = &mut details.scroll_tree;
        let Some(offset) = tree.scroll_offset(node) else {
            return scroll_results;
        };
        let Some((_, destination)) = tree.reachable_offset(
            node,
            pending.unwrap_or(offset) + delta,
            ScrollType::InputEvents,
        ) else {
            return scroll_results;
        };

        if scroll_glides_allowed() {
            self.scroll_glides
                .go_by_key(pipeline_id, node, offset, destination, repeat, now);
            // The first picture moves already.
            let first = self.advance_scroll_glides(now);
            self.observe_scroll_glides(!first.is_empty());
            scroll_results.extend(first);
            return scroll_results;
        }

        self.scroll_glides.cancel(pipeline_id, node);
        let moved = tree.set_scroll_offset_for_node_with_external_scroll_id(
            node,
            destination,
            ScrollType::InputEvents,
        );
        if moved.is_some() {
            self.send_scroll_positions_to_layout_for_pipeline(pipeline_id, node);
        }
        self.report_stopped_glides();
        let Some(offset) = moved else {
            return scroll_results;
        };
        scroll_results.push(ScrollResult {
            hit_test_result: PaintHitTestResult {
                pipeline_id,
                point_in_viewport: Default::default(),
                external_scroll_id: node,
                // Nothing was touched. No restriction.
                touch_action: TouchAction::Auto,
                blocks: Default::default(),
            },
            external_scroll_id: node,
            offset,
        });
        scroll_results
    }

    /// A scrolling key moves the viewport of the `WebView`. A page that is zoomed in with two
    /// fingers jumps, as a scroll first moves what of it is looked at.
    pub(crate) fn scroll_viewport_by_key(
        &mut self,
        delta: LayoutVector2D,
        repeat: bool,
    ) -> (PinchZoomResult, Vec<ScrollResult>) {
        match self.root_pipeline_id {
            Some(root) if scroll_glides_allowed() && self.pinch_zoom.zoom_factor().0 == 1.0 => {
                let scroll_results = self.scroll_node_by_key(
                    root,
                    root.root_scroll_id(),
                    delta,
                    repeat,
                    Instant::now(),
                );
                (PinchZoomResult::DidNotPinchZoom, scroll_results)
            },
            _ => {
                let results = self.scroll_viewport_by_delta(delta);
                self.report_stopped_glides();
                results
            },
        }
    }

    /// Send this node on its way to where a smooth scroll of a script wants it.
    pub(crate) fn smooth_scroll_node(
        &mut self,
        pipeline_id: PipelineId,
        node: ExternalScrollId,
        to: LayoutVector2D,
    ) -> Vec<ScrollResult> {
        // As in `scroll_node_by_key`.
        if !to.x.is_finite() || !to.y.is_finite() {
            return vec![];
        }
        let Some((offset, destination)) = self.pipelines.get(&pipeline_id).and_then(|details| {
            details
                .scroll_tree
                .reachable_offset(node, to, ScrollType::Script)
        }) else {
            return vec![];
        };
        let now = Instant::now();
        self.scroll_glides
            .go_for_script(pipeline_id, node, offset, destination, now);
        let scroll_results = self.advance_scroll_glides(now);
        self.observe_scroll_glides(false);
        scroll_results
    }

    /// A script put this node at `offset` at once, and it may have been gliding. Reports
    /// of the glide may still be on their way to script, so say where the node is after them.
    pub(crate) fn stop_scroll_glide(
        &mut self,
        pipeline_id: PipelineId,
        node: ExternalScrollId,
        offset: LayoutVector2D,
    ) -> Vec<ScrollResult> {
        self.scroll_glides.cancel(pipeline_id, node);
        // A number that is not finite moves nothing, and painting may not know the page.
        // Script waits for an answer all the same: without one it takes no later report.
        let offset = self
            .pipelines
            .get_mut(&pipeline_id)
            .filter(|_| offset.x.is_finite() && offset.y.is_finite())
            .and_then(|details| {
                let tree = &mut details.scroll_tree;
                let moved = tree.set_scroll_offset_for_node_with_external_scroll_id(
                    node,
                    offset,
                    ScrollType::Script,
                );
                moved.or_else(|| tree.scroll_offset(node))
            });
        self.send_scroll_report(pipeline_id, node, true, None);
        let Some(offset) = offset else {
            return vec![];
        };
        vec![ScrollResult {
            hit_test_result: PaintHitTestResult {
                pipeline_id,
                point_in_viewport: Default::default(),
                external_scroll_id: node,
                // Nothing was touched. No restriction.
                touch_action: TouchAction::Auto,
                blocks: Default::default(),
            },
            external_scroll_id: node,
            offset,
        }]
    }

    /// With `moved`, the glides have just moved something that is to be painted: from rest,
    /// that paint does not wait for the clock.
    fn observe_scroll_glides(&mut self, moved: bool) {
        if self.observing_scroll_glides || self.scroll_glides.is_empty() {
            return;
        }
        self.observing_scroll_glides = true;
        let observer = Rc::new(GlideRefreshDriverObserver {
            webview_id: self.id,
        });
        if moved {
            self.refresh_driver.add_observer_starting_now(observer);
        } else {
            self.refresh_driver.add_observer(observer);
        }
    }

    /// Whether to go on moving glides at the next frame. Asked by the observer of the
    /// [`BaseRefreshDriver`], which is removed when the answer is no.
    pub(crate) fn keep_observing_scroll_glides(&mut self) -> bool {
        self.observing_scroll_glides = !self.scroll_glides.is_empty();
        self.observing_scroll_glides
    }

    /// Whether the middle button drives a node at a speed.
    pub(crate) fn autoscroll_driving(&self) -> bool {
        self.scroll_glides.is_driving()
    }

    pub(crate) fn scroll_glides_running(&self) -> bool {
        !self.scroll_glides.is_empty()
    }

    /// Script put this node somewhere: it stays there.
    pub(crate) fn cancel_scroll_glide(&mut self, pipeline_id: PipelineId, node: ExternalScrollId) {
        self.scroll_glides.cancel(pipeline_id, node);
        // No event for the glide: what script does to the node brings its own.
        if let Some(glide) = self.take_told_unfinished(pipeline_id, node) {
            self.send_scroll_report(pipeline_id, node, false, Some(glide));
        }
    }

    /// What a scroll at the given [`DevicePoint`] is over.
    fn hit_test_for_scroll(
        &mut self,
        render_api: &RenderApi,
        cursor: DevicePoint,
    ) -> Vec<PaintHitTestResult> {
        self.touch_handler
            .get_hit_test_result_cache_value()
            .map(|result| vec![result])
            .unwrap_or_else(|| self.hit_test(render_api, cursor))
    }

    /// What follows a scroll that does not glide.
    fn finish_scroll(&mut self, scroll_result: Option<ScrollResult>) -> Option<ScrollResult> {
        if let Some(ref scroll_result) = scroll_result {
            self.scroll_glides.cancel(
                scroll_result.hit_test_result.pipeline_id,
                scroll_result.external_scroll_id,
            );
            self.send_scroll_positions_to_layout_for_pipeline(
                scroll_result.hit_test_result.pipeline_id,
                scroll_result.external_scroll_id,
            );
        } else {
            self.touch_handler.stop_fling_if_needed();
        }
        scroll_result
    }

    /// Apply the [`Scroll`] of a step to the applicable scroll node of what was hit. If a scroll
    /// was performed, returns the hit test result contains [`PipelineId`] of the node scrolled,
    /// the id, and the final scroll delta.
    fn scroll_hit_nodes(
        &mut self,
        hit_test_results: Vec<PaintHitTestResult>,
        step: ScrollEvent,
    ) -> Option<ScrollResult> {
        let scroll_type = step.scroll_type;
        let scroll_location = match step.scroll {
            Scroll::Delta(delta) => {
                let device_pixels_per_page = self.device_pixels_per_page_pixel();
                let calculate_delta =
                    delta.as_device_vector(device_pixels_per_page) / device_pixels_per_page;
                ScrollLocation::Delta(calculate_delta.cast_unit())
            },
            Scroll::Start => ScrollLocation::Start,
            Scroll::End => ScrollLocation::End,
        };

        // Iterate through all hit test results, processing only the first node of each pipeline.
        // This is needed to propagate the scroll events from a pipeline representing an iframe to
        // its ancestor pipelines.
        let mut previous_pipeline_id = None;
        for hit_test_result in hit_test_results {
            let pipeline_details = self.pipelines.get_mut(&hit_test_result.pipeline_id)?;
            if previous_pipeline_id.replace(hit_test_result.pipeline_id) !=
                Some(hit_test_result.pipeline_id)
            {
                let scroll_result = pipeline_details.scroll_tree.scroll_node_or_ancestor(
                    hit_test_result.external_scroll_id,
                    scroll_location,
                    scroll_type,
                );
                if let Some((external_scroll_id, offset)) = scroll_result {
                    // We would like to cache the hit test for the node that that actually scrolls
                    // while panning, which we don't know until right now (as some nodes
                    // might be at the end of their scroll area). In particular, directionality of
                    // scroll matters. That's why this is done here and not as soon as the touch
                    // starts.
                    self.touch_handler.set_hit_test_result_cache_value(
                        hit_test_result.clone(),
                        self.device_pixels_per_page_pixel(),
                    );
                    return Some(ScrollResult {
                        hit_test_result,
                        external_scroll_id,
                        offset,
                    });
                }
            }
        }
        None
    }

    /// Scroll the viewport (root pipeline, root scroll node) of this WebView at once, but
    /// first attempting to pan the pinch zoom viewport.
    fn scroll_viewport_by_delta(
        &mut self,
        delta: LayoutVector2D,
    ) -> (PinchZoomResult, Vec<ScrollResult>) {
        // As in `process_pending_scroll_and_pinch_zoom_events`.
        self.scroll_glides.drop_steps();
        let device_pixels_per_page_pixel = self.device_pixels_per_page_pixel();
        let delta_in_device_pixels = delta.cast_unit() * device_pixels_per_page_pixel;
        let remaining = self.pinch_zoom.pan_with_device_scroll(
            Scroll::Delta(delta_in_device_pixels.into()),
            device_pixels_per_page_pixel,
        );

        let pinch_zoom_result = match remaining == delta_in_device_pixels {
            true => PinchZoomResult::DidNotPinchZoom,
            false => PinchZoomResult::DidPinchZoom,
        };
        if remaining == Vector2D::zero() {
            return (pinch_zoom_result, vec![]);
        }

        let Some(root_pipeline_id) = self.root_pipeline_id else {
            return (pinch_zoom_result, vec![]);
        };
        let Some(root_pipeline) = self.pipelines.get_mut(&root_pipeline_id) else {
            return (pinch_zoom_result, vec![]);
        };

        let remaining = remaining / device_pixels_per_page_pixel;
        let Some((external_scroll_id, offset)) = root_pipeline.scroll_tree.scroll_node_or_ancestor(
            ExternalScrollId(0, root_pipeline_id.into()),
            ScrollLocation::Delta(remaining.cast_unit()),
            // These are initiated only by keyboard events currently.
            ScrollType::InputEvents,
        ) else {
            return (pinch_zoom_result, vec![]);
        };

        let hit_test_result = PaintHitTestResult {
            pipeline_id: root_pipeline_id,
            // It's difficult to get a good value for this as it needs to be piped
            // all the way through script and back here.
            point_in_viewport: Default::default(),
            external_scroll_id,
            // No display list hit test item. No restriction.
            touch_action: TouchAction::Auto,
            blocks: Default::default(),
        };

        self.scroll_glides
            .cancel(root_pipeline_id, external_scroll_id);
        self.send_scroll_positions_to_layout_for_pipeline(root_pipeline_id, external_scroll_id);

        if pinch_zoom_result == PinchZoomResult::DidPinchZoom {
            self.send_pinch_zoom_infos_to_script();
        }

        let scroll_result = ScrollResult {
            hit_test_result,
            external_scroll_id,
            offset,
        };
        (pinch_zoom_result, vec![scroll_result])
    }

    /// Send [`PinchZoom`] update to the script's root pipeline.
    fn send_pinch_zoom_infos_to_script(&self) {
        // Pinch-zoom is applicable only to the root pipeline.
        let Some(pipeline_id) = self.root_pipeline_id else {
            return;
        };

        let pinch_zoom_infos = self.pinch_zoom.get_pinch_zoom_infos_for_script(
            self.device_pixels_per_page_pixel_not_including_pinch_zoom(),
        );

        let _ = self.embedder_to_constellation_sender.send(
            EmbedderToConstellationMessage::UpdatePinchZoomInfos(pipeline_id, pinch_zoom_infos),
        );
    }

    pub(crate) fn pinch_zoom(&self) -> PinchZoom {
        self.pinch_zoom
    }

    fn set_pinch_zoom(&mut self, requested_pinch_zoom: PinchZoom) -> PinchZoomResult {
        if requested_pinch_zoom == self.pinch_zoom {
            return PinchZoomResult::DidNotPinchZoom;
        }

        self.pinch_zoom = requested_pinch_zoom;
        PinchZoomResult::DidPinchZoom
    }

    pub(crate) fn pinch_zoom_property_binding_key(&self) -> PropertyBindingKey<LayoutTransform> {
        self.pinch_zoom_property_binding_key
    }

    /// Set the page zoom for this renderer, returning `true` if the value actually changed.
    pub(crate) fn set_page_zoom(
        &mut self,
        new_page_zoom: Scale<f32, CSSPixel, DeviceIndependentPixel>,
    ) -> bool {
        let new_page_zoom = new_page_zoom.clamp(MIN_PAGE_ZOOM, MAX_PAGE_ZOOM);
        let old_zoom = std::mem::replace(&mut self.page_zoom, new_page_zoom);
        if old_zoom == self.page_zoom {
            return false;
        }
        self.send_window_size_message();
        // The size of the `VisualViewport` is in CSS pixels, so it changes with the zoom.
        self.send_pinch_zoom_infos_to_script();
        true
    }

    /// The scale to use when displaying this [`WebViewRenderer`] in WebRender
    /// including both viewport scale (page zoom and hidpi scale) as well as any
    /// pinch zoom applied. This is based on the latest display list received,
    /// as page zoom changes are applied asynchronously and the rendered view
    /// should reflect the latest display list.
    pub(crate) fn device_pixels_per_page_pixel(&self) -> Scale<f32, CSSPixel, DevicePixel> {
        let viewport_scale = self
            .root_pipeline_id
            .and_then(|pipeline_id| self.pipelines.get(&pipeline_id))
            .and_then(|pipeline| pipeline.viewport_scale)
            .unwrap_or_else(|| self.page_zoom * self.hidpi_scale_factor);
        viewport_scale * self.pinch_zoom.zoom_factor()
    }

    /// The current viewport scale (hidpi scale and page zoom and not pinch
    /// zoom) based on the current setting of the WebView. Note that this may
    /// not be the rendered viewport zoom as that is based on the latest display
    /// list and zoom changes are applied asynchronously.
    pub(crate) fn device_pixels_per_page_pixel_not_including_pinch_zoom(
        &self,
    ) -> Scale<f32, CSSPixel, DevicePixel> {
        self.page_zoom * self.hidpi_scale_factor
    }

    /// Adjust the pinch zoom of the [`WebView`] by the given zoom delta.
    pub(crate) fn adjust_pinch_zoom(&mut self, magnification: f32, center: DevicePoint) {
        if magnification == 1.0 {
            return;
        }

        self.pending_scroll_zoom_events
            .push(ScrollZoomEvent::PinchZoom(magnification, center));
    }

    fn send_window_size_message(&self) {
        // The device pixel ratio used by the style system should include the scale from page pixels
        // to device pixels, but not including any pinch zoom.
        let device_pixel_ratio = self.device_pixels_per_page_pixel_not_including_pinch_zoom();
        // From <https://www.w3.org/TR/css-viewport-1/#actual-viewport>:
        // This is the viewport you get after processing the viewport <meta> tag.
        let layout_viewport = self.rect.size().to_f32() /
            (device_pixel_ratio * Scale::new(self.viewport_description.initial_scale.get()));
        let _ = self.embedder_to_constellation_sender.send(
            EmbedderToConstellationMessage::ChangeViewportDetails(
                self.id,
                ViewportDetails {
                    hidpi_scale_factor: device_pixel_ratio,
                    size: layout_viewport,
                    device_size: self.screen_size,
                },
                WindowSizeType::Resize,
            ),
        );
    }

    /// Set the `hidpi_scale_factor` for this renderer, returning `true` if the value actually changed.
    pub(crate) fn set_hidpi_scale_factor(
        &mut self,
        new_scale: Scale<f32, DeviceIndependentPixel, DevicePixel>,
    ) -> bool {
        let old_scale_factor = std::mem::replace(&mut self.hidpi_scale_factor, new_scale);
        if self.hidpi_scale_factor == old_scale_factor {
            return false;
        }

        self.send_window_size_message();
        self.send_pinch_zoom_infos_to_script();
        true
    }

    /// Set the `screen_size` for this renderer, returning `true` if the value actually changed.
    pub(crate) fn set_screen_size(&mut self, new_size: Size2D<f32, DevicePixel>) -> bool {
        if self.screen_size == new_size {
            return false;
        }
        self.screen_size = new_size;

        self.send_window_size_message();
        true
    }

    /// Set the `rect` for this renderer, returning `true` if the value actually changed.
    pub(crate) fn set_rect(&mut self, new_rect: DeviceRect) -> bool {
        let old_rect = std::mem::replace(&mut self.rect, new_rect);
        if old_rect.size() != self.rect.size() {
            self.send_window_size_message();
            self.pinch_zoom.resize_unscaled_viewport(new_rect);
            self.send_pinch_zoom_infos_to_script();
        }
        old_rect != self.rect
    }

    pub fn set_viewport_description(&mut self, viewport_description: ViewportDescription) {
        self.viewport_description = viewport_description;
        self.send_window_size_message();
        self.adjust_pinch_zoom(
            self.viewport_description.initial_scale.get(),
            DevicePoint::origin(),
        );
    }

    pub(crate) fn scroll_trees_memory_usage(
        &self,
        ops: &mut malloc_size_of::MallocSizeOfOps,
    ) -> usize {
        self.pipelines
            .values()
            .map(|pipeline| pipeline.scroll_tree.size_of(ops))
            .sum::<usize>()
    }

    pub(crate) fn notify_input_event_handled(
        &mut self,
        repaint_reason: &Cell<RepaintReason>,
        id: InputEventId,
        result: InputEventResult,
    ) {
        if let Some(pending_touch_input_event) =
            self.touch_handler.take_pending_touch_input_event(id)
        {
            self.on_touch_event_processed(pending_touch_input_event, result);
            self.touch_handler
                .add_touch_move_refresh_observer_if_necessary(
                    self.refresh_driver.clone(),
                    repaint_reason,
                );
        }

        if let Some((wheel_event, _)) = self.pending_wheel_events.remove(&id) &&
            !result.contains(InputEventResult::DefaultPrevented)
        {
            self.scroll_by_wheel(wheel_event);
        }
    }

    /// Note that input now waits for script, and return until when it does at most.
    fn begin_script_wait(&mut self) -> Instant {
        let limit = Duration::from_millis(pref!(input_event_script_wait_ms).max(0) as u64);
        self.new_script_wait = Some(limit);
        Instant::now() + limit
    }

    /// The time for which a timer is to be set, if input has begun to wait for script since
    /// this was asked the last time.
    pub(crate) fn take_new_script_wait(&mut self) -> Option<Duration> {
        self.new_script_wait.take()
    }

    /// Scroll for the input that has waited for script for too long. What script answers
    /// later no longer changes the scroll.
    pub(crate) fn stop_waiting_for_script(
        &mut self,
        now: Instant,
        repaint_reason: &Cell<RepaintReason>,
    ) {
        let mut late: Vec<_> = self
            .pending_wheel_events
            .iter()
            .filter(|(_, (_, deadline))| *deadline <= now)
            .map(|(id, (_, deadline))| (*deadline, *id))
            .collect();
        late.sort_by_key(|(deadline, _)| *deadline);
        for (_, id) in late {
            if let Some((wheel_event, _)) = self.pending_wheel_events.remove(&id) {
                self.scroll_by_wheel(wheel_event);
            }
        }

        let allowed = self.touch_handler.allow_what_waited_too_long(now);
        if !allowed.is_empty() {
            self.pending_scroll_zoom_events.extend(allowed);
            self.touch_handler
                .add_touch_move_refresh_observer_if_necessary(
                    self.refresh_driver.clone(),
                    repaint_reason,
                );
        }
    }

    fn scroll_by_wheel(&mut self, wheel_event: WheelEvent) {
        // A scroll delta for a wheel event is the inverse of the wheel delta.
        let scroll_delta =
            DeviceVector2D::new(-wheel_event.delta.x as f32, -wheel_event.delta.y as f32);
        let scroll = Scroll::Delta(scroll_delta.into());
        // With less motion the page jumps. So does a page that is zoomed in with two
        // fingers, where a scroll first moves what of it is looked at.
        let step = ScrollEvent {
            scroll,
            point: wheel_event
                .point
                .as_device_point(self.device_pixels_per_page_pixel()),
            scroll_type: ScrollType::InputEvents,
            from_wheel: true,
        };
        let glides =
            wheel_event.glide && scroll_glides_allowed() && self.pinch_zoom.zoom_factor().0 == 1.0;
        self.pending_scroll_zoom_events.push(if glides {
            ScrollZoomEvent::Glide(step)
        } else {
            ScrollZoomEvent::Scroll(step)
        });
    }

    /// Get the transform applied for pinch zooming of this [`WebViewRenderer`].
    pub(crate) fn pinch_zoom_transform(&self) -> LayoutTransform {
        LayoutTransform::from_untyped(&self.pinch_zoom.transform().to_untyped().to_3d())
    }

    pub(crate) fn root_transform(&self) -> LayoutTransform {
        let pinch_zoom_transform = self.pinch_zoom.transform().to_untyped();
        let device_pixels_per_page_pixel_not_including_pinch_zoom = self
            .device_pixels_per_page_pixel_not_including_pinch_zoom()
            .get();

        LayoutTransform::scale(
            device_pixels_per_page_pixel_not_including_pinch_zoom,
            device_pixels_per_page_pixel_not_including_pinch_zoom,
            1.0,
        )
        .then(&LayoutTransform::from_untyped(
            &pinch_zoom_transform.to_3d(),
        ))
    }

    /// If the pipeline is in the current frame tree, find its parent [`PipelineId`] and
    /// [`PipelineDetails`]. If it is not in the current frame tree return `None`.
    pub(crate) fn parent_pipeline(
        &self,
        pipeline_id: PipelineId,
    ) -> Option<(PipelineId, &PipelineDetails)> {
        let parent_id = self.pipelines.get(&pipeline_id)?.parent_pipeline_id?;
        let parent = self.pipelines.get(&parent_id)?;
        parent
            .children
            .contains(&pipeline_id)
            .then_some((parent_id, parent))
    }

    /// Map a rectangle in pipeline viewport coordinates in the pipeline specified by the given
    /// [`PipelineId`] into device coordinates relative to the WebView origin.
    pub(crate) fn map_rect_to_device_pixel(
        &self,
        mut pipeline_id: PipelineId,
        rect: Rect<Au, CSSPixel>,
    ) -> DeviceRect {
        let mut transform = FastLayoutTransform::identity();
        while Some(pipeline_id) != self.root_pipeline_id {
            let Some((parent_pipeline_id, parent_details)) = self.parent_pipeline(pipeline_id)
            else {
                break;
            };
            let Some((iframe_spatial_node, iframe_rect)) =
                parent_details.iframes.get(&(pipeline_id.into()))
            else {
                break;
            };

            let pipeline_transform = &parent_details
                .scroll_tree
                .cumulative_node_to_root_transform(*iframe_spatial_node);
            transform = transform
                .then_translate(iframe_rect.top_left().to_vector())
                .then(pipeline_transform);

            pipeline_id = parent_pipeline_id;
        }

        let transform = transform.to_transform().then(&self.root_transform());
        let rect = transform
            .outer_transformed_rect(&au_rect_to_f32_rect(rect.cast_unit()))
            .unwrap_or_default()
            .to_box2d()
            .cast_unit();
        let webview_max_point = DevicePoint::zero() + self.rect.size().to_vector();
        Box2D::new(
            rect.min.clamp(DevicePoint::zero(), webview_max_point),
            rect.max.clamp(DevicePoint::zero(), webview_max_point),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnknownWebView(pub WebViewId);

/// Brings `left` up to date when the pipelines in a frame tree change from `before` to `now`.
/// One that comes back, as with Back, is no longer left.
pub(crate) fn note_frame_tree_change(
    left: &mut FxHashSet<PipelineId>,
    before: &FxHashSet<PipelineId>,
    now: &FxHashSet<PipelineId>,
) {
    left.extend(before.difference(now));
    left.retain(|pipeline_id| !now.contains(pipeline_id));
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, LazyCell};

    use embedder_traits::{EventLoopWaker, MouseButtonEvent, RefreshDriver, ScreenGeometry};
    use paint_api::display_list::{
        AxesScrollSensitivity, ScrollableNodeInfo, SpatialTreeNodeInfo, TouchAction,
    };
    use servo_base::id::TEST_WEBVIEW_ID;
    use webrender_api::units::{DeviceSize, LayoutSize};
    use webrender_api::{IdNamespace, PipelineId as WebRenderPipelineId};

    use super::*;

    struct Nothing;

    impl WebViewTrait for Nothing {
        fn id(&self) -> WebViewId {
            TEST_WEBVIEW_ID
        }

        fn screen_geometry(&self) -> Option<ScreenGeometry> {
            None
        }

        fn set_animating(&self, _: bool) {}

        fn notify_viewport_updated(&self) {}
        fn set_default_cursor(&self) {}
    }

    impl EventLoopWaker for Nothing {
        fn clone_box(&self) -> Box<dyn EventLoopWaker> {
            Box::new(Nothing)
        }

        fn wake(&self) {}
    }

    impl RefreshDriver for Nothing {
        fn observe_next_frame(&self, _: Box<dyn Fn() + Send + 'static>) {}
    }

    const START: LayoutVector2D = LayoutVector2D::new(100.0, 100.0);

    fn page(number: u32) -> PipelineId {
        PipelineId::from(WebRenderPipelineId(1, number))
    }

    fn node(page: PipelineId) -> ExternalScrollId {
        ExternalScrollId(0, page.into())
    }

    /// A renderer with two pages, each with a node at [`START`] that can scroll both ways.
    fn renderer() -> WebViewRenderer {
        let (renderer, heard) = renderer_and_what_it_says();
        // Kept open, so that what the renderer says can be sent.
        std::mem::forget(heard);
        renderer
    }

    fn renderer_and_what_it_says() -> (
        WebViewRenderer,
        crossbeam_channel::Receiver<EmbedderToConstellationMessage>,
    ) {
        let (constellation, heard) = crossbeam_channel::unbounded();
        let refresh_driver = BaseRefreshDriver::new(
            Box::new(Nothing),
            Some(Rc::new(Nothing)),
            &LazyCell::new(|| unreachable!()),
        );
        let mut renderer = WebViewRenderer::new(
            Box::new(Nothing),
            ViewportDetails::default(),
            constellation,
            Rc::new(refresh_driver),
            DocumentId::new(IdNamespace(1), 1),
            PropertyBindingKey::new(1),
            BarKeys(2),
            DrawingWatch::new(Box::new(Nothing)),
        );
        for page in [page(1), page(2)] {
            renderer
                .ensure_pipeline_details(page)
                .scroll_tree
                .add_scroll_tree_node(
                    None,
                    SpatialTreeNodeInfo::Scroll(ScrollableNodeInfo {
                        external_id: node(page),
                        content_rect: LayoutSize::new(1000.0, 1000.0).into(),
                        clip_rect: LayoutSize::new(100.0, 100.0).into(),
                        scroll_sensitivity: AxesScrollSensitivity {
                            x: ScrollType::Script | ScrollType::InputEvents,
                            y: ScrollType::Script | ScrollType::InputEvents,
                        },
                        touch_action: TouchAction::Auto,
                        offset: START,
                        offset_changed: Cell::new(false),
                    }),
                );
        }
        (renderer, heard)
    }

    /// Whether the node of each report that was heard since the last call is still on its way.
    fn unfinished(
        heard: &crossbeam_channel::Receiver<EmbedderToConstellationMessage>,
    ) -> Vec<bool> {
        heard
            .try_iter()
            .filter_map(|message| match message {
                EmbedderToConstellationMessage::SetScrollStates(_, update) => {
                    Some(update.unfinished)
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_thumb_that_is_taken_stops_a_glide() {
        let mut preferences = servo_config::prefs::get().clone();
        preferences.gfx_scroll_bars_enabled = true;
        servo_config::prefs::set(preferences);
        let mut renderer = renderer();
        renderer.root_pipeline_id = Some(page(1));
        // The default is 0, which would leave the bar without a zone.
        renderer.hidpi_scale_factor = Scale::new(1.0);
        renderer.rect = DeviceRect::from_size(DeviceSize::new(500.0, 500.0));
        renderer.scroll_viewport_by_key(LayoutVector2D::new(0.0, 500.0), false);
        assert!(renderer.scroll_glides_running());

        let bars = renderer.page_bars().unwrap();
        let bar = bars.vertical.unwrap();
        let tree = &renderer.pipelines[&page(1)].scroll_tree;
        let position = scroll_bar::position(
            tree,
            node(page(1)),
            ZoomedView::NONE,
            scroll_bar::Axis::Vertical,
        )
        .unwrap();
        let middle = bars.thumb_start(bar, position) + bar.thumb / 2.0;
        renderer.take_for_scroll_bar(&InputEvent::MouseButton(MouseButtonEvent::new(
            MouseButtonAction::Down,
            MouseButton::Primary,
            DevicePoint::new(495.0, middle).into(),
        )));
        assert!(renderer.bar_pointer.is_dragging());
        assert!(!renderer.scroll_glides_running());
    }

    #[test]
    fn a_smooth_scroll_to_where_the_node_is_reports_that_it_stands() {
        let (mut renderer, heard) = renderer_and_what_it_says();
        let far = START + LayoutVector2D::new(0.0, 500.0);
        renderer.smooth_scroll_node(page(1), node(page(1)), far);
        assert_eq!(unfinished(&heard), [true]);

        let here = offset(&renderer, page(1)).unwrap();
        renderer.smooth_scroll_node(page(1), node(page(1)), here);
        assert_eq!(unfinished(&heard), [false]);

        // Nothing was on its way: nothing to say.
        renderer.smooth_scroll_node(page(1), node(page(1)), here);
        assert!(unfinished(&heard).is_empty());
    }

    /// The number of the glide, whether the node is on its way and whether nothing scrolled,
    /// of each report that was heard since the last call.
    fn glides(
        heard: &crossbeam_channel::Receiver<EmbedderToConstellationMessage>,
    ) -> Vec<(u32, bool, bool)> {
        heard
            .try_iter()
            .filter_map(|message| match message {
                EmbedderToConstellationMessage::SetScrollStates(_, update) => {
                    Some((update.glide, update.unfinished, update.answer_only))
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_glide_that_script_asked_for_is_heard_to_end() {
        let (mut renderer, heard) = renderer_and_what_it_says();
        let node_1 = node(page(1));
        let far = START + LayoutVector2D::new(0.0, 500.0);

        // On its way: the reports of the move say that it ended, with the number.
        renderer.smooth_scroll_node(page(1), node_1, far);
        renderer.answer_glide(page(1), node_1, 7);
        assert_eq!(glides(&heard), [(0, true, false)]);
        renderer.advance_scroll_glides(Instant::now() + Duration::from_secs(5));
        assert_eq!(glides(&heard), [(7, false, false)]);

        // No way to go.
        renderer.smooth_scroll_node(page(1), node_1, far);
        renderer.answer_glide(page(1), node_1, 8);
        assert_eq!(glides(&heard), [(8, false, true)]);

        // A page that painting does not know.
        renderer.answer_glide(page(3), node(page(3)), 9);
        assert_eq!(glides(&heard), [(9, false, true)]);

        // A script moves the node by itself.
        renderer.smooth_scroll_node(page(1), node_1, START);
        renderer.answer_glide(page(1), node_1, 10);
        glides(&heard);
        renderer.cancel_scroll_glide(page(1), node_1);
        assert_eq!(glides(&heard), [(10, false, true)]);

        // A finger stops it, as it stops every glide.
        renderer.smooth_scroll_node(page(1), node_1, far);
        renderer.answer_glide(page(1), node_1, 11);
        glides(&heard);
        renderer.scroll_glides.clear();
        renderer.report_stopped_glides();
        assert_eq!(glides(&heard), [(11, false, false)]);
    }

    fn offset(renderer: &WebViewRenderer, page: PipelineId) -> Option<LayoutVector2D> {
        renderer.pipelines[&page]
            .scroll_tree
            .scroll_offset(node(page))
    }

    /// What each report that was heard since the last call says: the nodes whose offsets it
    /// holds, and whether it answers a stop.
    fn told(
        heard: &crossbeam_channel::Receiver<EmbedderToConstellationMessage>,
    ) -> Vec<(Vec<ExternalScrollId>, bool)> {
        heard
            .try_iter()
            .filter_map(|message| match message {
                EmbedderToConstellationMessage::SetScrollStates(_, update) => {
                    Some((update.offsets.keys().copied().collect(), update.stopped))
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_report_holds_only_the_node_that_it_is_for_and_a_stop_is_always_answered() {
        let (mut renderer, heard) = renderer_and_what_it_says();
        let other = ExternalScrollId(7, page(1).into());
        renderer
            .ensure_pipeline_details(page(1))
            .scroll_tree
            .add_scroll_tree_node(
                None,
                SpatialTreeNodeInfo::Scroll(ScrollableNodeInfo {
                    external_id: other,
                    content_rect: LayoutSize::new(1000.0, 1000.0).into(),
                    clip_rect: LayoutSize::new(100.0, 100.0).into(),
                    scroll_sensitivity: AxesScrollSensitivity {
                        x: ScrollType::Script | ScrollType::InputEvents,
                        y: ScrollType::Script | ScrollType::InputEvents,
                    },
                    touch_action: TouchAction::Auto,
                    offset: START,
                    offset_changed: Cell::new(false),
                }),
            );

        renderer.smooth_scroll_node(page(1), node(page(1)), LayoutVector2D::zero());
        assert_eq!(told(&heard), [(vec![node(page(1))], false)]);

        renderer.stop_scroll_glide(page(1), node(page(1)), START);
        assert_eq!(told(&heard), [(vec![node(page(1))], true)]);

        let gone = ExternalScrollId(9, page(1).into());
        renderer.stop_scroll_glide(page(1), gone, START);
        assert_eq!(told(&heard), [(vec![], true)]);

        // A page that painting does not know.
        renderer.stop_scroll_glide(page(3), node(page(3)), START);
        assert_eq!(told(&heard), [(vec![], true)]);
    }

    #[test]
    fn a_key_turns_back_only_the_glides_of_its_page() {
        let mut renderer = renderer();
        let now = Instant::now();
        let down = LayoutVector2D::new(0.0, 500.0);
        renderer.scroll_node_by_key(page(1), node(page(1)), down, false, now);
        renderer.scroll_node_by_key(page(2), node(page(2)), down, false, now);
        let moving = |renderer: &WebViewRenderer, number| {
            renderer
                .scroll_glides
                .is_moving(page(number), node(page(number)))
        };

        // A node that is not there.
        let missing = ExternalScrollId(7, page(1).into());
        renderer.scroll_node_by_key(page(1), missing, -down, false, now);
        assert!(moving(&renderer, 1) && moving(&renderer, 2));

        // A node of the first page, the other way: its glide turns, the other one goes on.
        renderer.scroll_node_by_key(page(1), node(page(1)), -down, false, now);
        assert!(moving(&renderer, 2));
        assert!(
            renderer
                .scroll_glides
                .destination(page(1), node(page(1)))
                .is_some_and(|destination| destination.y < START.y)
        );
    }

    /// Numbers that are not finite, one in each direction.
    const NOT_FINITE: [LayoutVector2D; 4] = [
        LayoutVector2D::new(f32::NAN, 0.0),
        LayoutVector2D::new(0.0, f32::NAN),
        LayoutVector2D::new(f32::INFINITY, 0.0),
        LayoutVector2D::new(0.0, f32::INFINITY),
    ];

    fn assert_nothing_happened(renderer: &WebViewRenderer, results: Vec<ScrollResult>) {
        assert!(results.is_empty());
        assert!(renderer.scroll_glides.is_empty());
        assert_eq!(offset(renderer, page(1)), Some(START));
    }

    #[test]
    fn a_key_by_a_number_that_is_not_finite_does_nothing() {
        for delta in NOT_FINITE {
            let mut renderer = renderer();
            let results =
                renderer.scroll_node_by_key(page(1), node(page(1)), delta, false, Instant::now());
            assert_nothing_happened(&renderer, results);
        }
    }

    #[test]
    fn a_smooth_scroll_to_a_number_that_is_not_finite_does_nothing() {
        for to in NOT_FINITE {
            let mut renderer = renderer();
            let results = renderer.smooth_scroll_node(page(1), node(page(1)), to);
            assert_nothing_happened(&renderer, results);
        }
    }

    #[test]
    fn stopping_at_a_number_that_is_not_finite_moves_nothing_and_is_answered() {
        for at in NOT_FINITE {
            let (mut renderer, heard) = renderer_and_what_it_says();
            // A glide of the node, which the stop ends before its first move.
            renderer.scroll_glides.go_for_script(
                page(1),
                node(page(1)),
                START,
                LayoutVector2D::zero(),
                Instant::now(),
            );
            let results = renderer.stop_scroll_glide(page(1), node(page(1)), at);
            assert_nothing_happened(&renderer, results);
            assert_eq!(told(&heard), [(vec![node(page(1))], true)]);
        }
    }
}
