/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The interface to the `paint` crate, which helps to break dependency cycles.

use std::collections::HashMap;
use std::fmt::{Debug, Error, Formatter};

use crossbeam_channel::Sender;
use embedder_traits::{AnimationState, EventLoopWaker};
use euclid::{Rect, Scale, Size2D};
use log::warn;
use malloc_size_of_derive::MallocSizeOf;
use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use servo_base::Epoch;
use servo_base::id::{PainterId, PipelineId, WebViewId};
use smallvec::SmallVec;
use strum::IntoStaticStr;
use style_traits::CSSPixel;
use surfman::{Adapter, Connection};
use webrender_api::{DocumentId, FontInstancePlatformOptions, FontVariation};

pub mod display_list;
pub mod rendering_context;
pub mod scene_work;
pub mod viewport_description;
mod window_adapter;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bitflags::bitflags;
use display_list::{DisplayListDepth, PaintDisplayListInfo, PropertyUpdate};
use embedder_traits::ScreenGeometry;
use euclid::default::Size2D as UntypedSize2D;
use profile_traits::mem::{OpaqueSender, ReportsChan};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{
    self, GenericCallback, GenericReceiver, GenericSender, GenericSharedMemory, ReceiveResult,
    RouterGroup, SendError, TryReceiveError,
};
pub use webrender_api::ExternalImageSource;
use webrender_api::units::{DevicePixel, LayoutVector2D, TexelRect};
use webrender_api::{
    BuiltDisplayList, BuiltDisplayListDescriptor, ExternalImage, ExternalImageData,
    ExternalImageHandler, ExternalImageId, ExternalScrollId, FontInstanceKey, FontInstanceOptions,
    FontKey, ImageData, ImageDescriptor, ImageFormat, ImageKey, NativeFontHandle,
    PipelineId as WebRenderPipelineId,
};

use crate::viewport_description::ViewportDescription;

/// How far an arrow key scrolls.
pub const LINE_SCROLL_DISTANCE: f32 = 76.0;

/// How far Page Down and a press on the track of a scroll bar go in a viewport of this
/// height: all of it but two lines, so that one finds one's place. In a viewport of two lines
/// or less that would be nothing or backwards, so it is half of it there.
pub fn page_scroll_distance(viewport: f32) -> f32 {
    let distance = viewport - 2.0 * LINE_SCROLL_DISTANCE;
    if distance > 0.0 {
        distance
    } else {
        viewport / 2.0
    }
}

/// The number in a key that answers a request for a font or instance key which nothing will
/// ever be drawn with: the window is gone, or the request is refused. WebRender counts a
/// painter's keys up from 0, so this is the number of no other key (#1031). A font or instance
/// that is added under it is left out, by the paint gate and by painting.
pub const UNUSED_KEY_NUMBER: u32 = u32::MAX;

/// The font key of that kind for `painter_id`.
pub fn unused_font_key(painter_id: PainterId) -> FontKey {
    FontKey::new(painter_id.into(), UNUSED_KEY_NUMBER)
}

/// The font instance key of that kind for `painter_id`.
pub fn unused_font_instance_key(painter_id: PainterId) -> FontInstanceKey {
    FontInstanceKey::new(painter_id.into(), UNUSED_KEY_NUMBER)
}

/// Sends messages to `Paint`.
#[derive(Clone)]
pub struct PaintProxy {
    pub sender: Sender<Result<PaintMessage, SendError>>,
    /// Access to [`Self::sender`] that is possible to send across an IPC
    /// channel. These messages are routed via the router thread to
    /// [`Self::sender`].
    pub cross_process_paint_api: CrossProcessPaintApi,
    pub event_loop_waker: Box<dyn EventLoopWaker>,
}

impl OpaqueSender<PaintMessage> for PaintProxy {
    fn send(&self, message: PaintMessage) {
        PaintProxy::send(self, message)
    }
}

impl PaintProxy {
    pub fn send(&self, msg: PaintMessage) {
        self.route_msg(Ok(msg))
    }

    /// Helper method to route a deserialized IPC message to the receiver.
    ///
    /// This method is a temporary solution, and will be removed when migrating
    /// to `GenericChannel`.
    pub fn route_msg(&self, msg: Result<PaintMessage, SendError>) {
        if let Err(err) = self.sender.send(msg) {
            warn!("Failed to send response ({:?}).", err);
        }
        self.event_loop_waker.wake();
    }
}

/// Messages from (or via) the constellation thread to `Paint`.
#[derive(Deserialize, IntoStaticStr, Serialize)]
pub enum PaintMessage {
    /// Alerts `Paint` that the given pipeline has changed whether it is running animations.
    ChangeRunningAnimationsState(WebViewId, PipelineId, AnimationState),
    /// Updates the frame tree for the given webview.
    SetFrameTreeForWebView(WebViewId, SendableFrameTree),
    /// Set whether to use less resources by stopping animations.
    SetThrottled(WebViewId, PipelineId, bool),
    /// WebRender has produced a new frame. This message informs `Paint` that
    /// the frame is ready. It contains a bool to indicate if it needs to composite, the
    /// `DocumentId` of the new frame and the `PainterId` of the associated painter.
    /// The last is the number of the painter's WebRender instance. No two have the same.
    NewWebRenderFrameReady(PainterId, DocumentId, bool, u32),
    /// Script or the Constellation is notifying the renderer that a Pipeline has finished
    /// shutting down. The renderer will not discard the Pipeline until both report that
    /// they have fully shut it down, to avoid recreating it due to any subsequent
    /// messages.
    PipelineExited(WebViewId, PipelineId, PipelineExitSource),
    /// Inform WebRender of the existence of this pipeline.
    SendInitialTransaction(WebViewId, WebRenderPipelineId),
    /// Scroll the given node ([`ExternalScrollId`]) to the provided offset. This
    /// will only adjust the node's scroll position and will *not* do panning in
    /// the pinch zoom viewport.
    ScrollNodeToOffset(
        WebViewId,
        WebRenderPipelineId,
        LayoutVector2D,
        ExternalScrollId,
    ),
    /// A scrolling key moves a node by this much. `true` for a repeat of a held key.
    ScrollNodeByKey(
        WebViewId,
        PipelineId,
        ExternalScrollId,
        LayoutVector2D,
        bool,
        u32,
    ),
    /// A script scrolls a node to this offset smoothly. The number here, and in the two
    /// requests for a key, says which glide this is; the reports of the node hand it back.
    SmoothScrollNode(WebViewId, PipelineId, ExternalScrollId, LayoutVector2D, u32),
    /// A script scrolls a node, which may be gliding, to this offset at once.
    StopScrollGlide(WebViewId, PipelineId, ExternalScrollId, LayoutVector2D),
    /// A scrolling key moves the viewport of a `WebView` by this much, as
    /// [`PaintMessage::ScrollNodeByKey`].
    ScrollViewportByKey(WebViewId, LayoutVector2D, bool, u32),
    /// Update the rendering epoch of the given `Pipeline`.
    UpdateEpoch {
        /// The [`WebViewId`] that this display list belongs to.
        webview_id: WebViewId,
        /// The [`PipelineId`] of the `Pipeline` to update.
        pipeline_id: PipelineId,
        /// The new [`Epoch`] value.
        epoch: Epoch,
    },
    /// Inform WebRender of a new display list for the given pipeline.
    SendDisplayList {
        /// The [`WebViewId`] that this display list belongs to.
        webview_id: WebViewId,
        /// A descriptor of this display list used to construct this display list from raw data.
        display_list_descriptor: BuiltDisplayListDescriptor,
        /// A [`GenericReceiver`] used to send the [`PaintDisplayListInfo`].
        display_list_info_receiver: GenericReceiver<PaintDisplayListInfo>,
        /// Used to send the serialized  version of `DisplayListPayload.
        display_list_data_receiver: DisplayListDataReceiver,
    },
    /// A [`PaintMessage::SendDisplayList`] with its data in the place of the channels: what the
    /// first process makes of one that a content process sent, once it has read the data, so
    /// that the thread that paints waits for no content process. Only the first process sends it.
    DisplayListReceived {
        /// The [`WebViewId`] that this display list belongs to.
        webview_id: WebViewId,
        /// A descriptor of this display list used to construct this display list from raw data.
        display_list_descriptor: BuiltDisplayListDescriptor,
        /// The information about the display list.
        display_list_info: Box<PaintDisplayListInfo>,
        /// The serialized `DisplayListPayload`.
        display_list_data: SerializableDisplayListPayload,
        /// How deep the display list goes, and where in it the embedded pages are.
        display_list_depth: DisplayListDepth,
    },
    /// Change values of the display list that a pipeline has, in the place of a new list.
    UpdateProperties {
        /// The [`WebViewId`] of the list.
        webview_id: WebViewId,
        /// The `Pipeline` of the list.
        pipeline_id: PipelineId,
        /// [`PaintDisplayListInfo::list_number`] of the list. Another list is not changed.
        list_number: u64,
        update: PropertyUpdate,
    },
    /// Ask the renderer to generate a frame for the current set of display lists
    /// from the given `PainterId`s that have been sent to the renderer.
    GenerateFrame(Vec<PainterId>),
    /// Create a new image key. The result will be returned via the
    /// provided channel sender.
    GenerateImageKey(WebViewId, GenericSender<ImageKey>),
    /// The same as the above but it will be forwarded to the pipeline instead
    /// of send via a channel.
    GenerateImageKeysForPipeline(WebViewId, PipelineId, u32),
    /// Perform a resource update operation.
    UpdateImages(PainterId, SmallVec<[ImageUpdate; 1]>),
    /// Pause all pipeline display list processing for the given pipeline until the
    /// following image updates have been received. This is used to ensure that canvas
    /// elements have had a chance to update their rendering and send the image update to
    /// the renderer before their associated display list is actually displayed.
    DelayNewFrameForCanvas(WebViewId, PipelineId, Epoch, Vec<ImageKey>),

    /// Generate a new batch of font keys which can be used to allocate
    /// keys asynchronously.
    GenerateFontKeys(
        usize,
        usize,
        GenericSender<(Vec<FontKey>, Vec<FontInstanceKey>)>,
        PainterId,
    ),
    /// Add a font with the given data and font key.
    AddFont(PainterId, FontKey, Arc<GenericSharedMemory>, u32),
    /// Add a system font with the given font key and handle.
    AddSystemFont(PainterId, FontKey, NativeFontHandle),
    /// Add an instance of a font with the given instance key.
    AddFontInstance(
        PainterId,
        FontInstanceKey,
        FontKey,
        f32,
        FontInstanceOptions,
        FontInstancePlatformOptions,
        Vec<FontVariation>,
    ),
    /// Remove the given font resources from our WebRender instance.
    RemoveFonts(PainterId, Vec<FontKey>, Vec<FontInstanceKey>),
    /// A content process has ended: it had these pages, and had not deleted these keys of this
    /// window's (#1501). The first process sends it itself.
    FontsOfEndedProcess(
        PainterId,
        Vec<PipelineId>,
        Vec<FontKey>,
        Vec<FontInstanceKey>,
    ),
    /// Measure the current memory usage associated with `Paint`.
    /// The report must be sent on the provided channel once it's complete.
    CollectMemoryReport(ReportsChan),
    /// A top-level frame has parsed a viewport metatag and is sending the new constraints.
    Viewport(WebViewId, ViewportDescription),
    /// Let `Paint` know that the given WebView is ready to have a screenshot taken
    /// after the given pipeline's epochs have been rendered.
    ScreenshotReadinessReponse(WebViewId, FxHashMap<PipelineId, Epoch>),
    /// Not a message. The gate of a content process puts it behind every batch that it passes
    /// on, and does not put the next one before painting has taken this one, or the queue is
    /// gone: either drops the sender (#719). It is never serialized, so no process can send one.
    ///
    /// **Keep it last.** serde writes a variant with its place among all variants and reads the
    /// number as a place among those that are not skipped: a variant behind a skipped one would
    /// be read as the next one.
    #[serde(skip)]
    TakenByPainting(Sender<()>),
}

impl Debug for PaintMessage {
    fn fmt(&self, formatter: &mut Formatter) -> Result<(), Error> {
        let string: &'static str = self.into();
        write!(formatter, "{string}")
    }
}

#[derive(Deserialize, Serialize)]
pub struct SendableFrameTree {
    pub pipeline: CompositionPipeline,
    pub children: Vec<SendableFrameTree>,
}

/// The subset of the pipeline that is needed for layer composition.
#[derive(Clone, Deserialize, Serialize)]
pub struct CompositionPipeline {
    pub id: PipelineId,
    pub webview_id: WebViewId,
}

/// A serializable version of `DisplayListPayload`.
#[derive(Serialize, Deserialize)]
pub struct SerializableDisplayListPayload {
    /// Serde encoded bytes of the display list' `DisplayItems` and their supporting data.
    #[serde(with = "items_bytes")]
    pub items_data: Vec<u8>,

    #[serde(with = "serde_bytes")]
    pub spatial_tree: Vec<u8>,
}

/// The receiving end of the data of a display list.
///
/// The data of a long list is in shared memory. On Windows the handle of that memory is in the
/// first process from the moment the data is sent, and if the message is never read it stays
/// there until the sender ends. So a receiver that is dropped takes a message that has arrived and
/// closes what it brought, without copying the shared memory and without waiting for more.
#[derive(Debug, Deserialize, Serialize)]
pub struct DisplayListDataReceiver(Option<GenericReceiver<SerializableDisplayListPayload>>);

impl From<GenericReceiver<SerializableDisplayListPayload>> for DisplayListDataReceiver {
    fn from(receiver: GenericReceiver<SerializableDisplayListPayload>) -> Self {
        Self(Some(receiver))
    }
}

impl DisplayListDataReceiver {
    fn receiver(&self) -> &GenericReceiver<SerializableDisplayListPayload> {
        self.0.as_ref().expect("only taken when it is dropped")
    }

    /// As [`GenericReceiver::recv`].
    pub fn recv(&self) -> ReceiveResult<SerializableDisplayListPayload> {
        self.receiver().recv()
    }

    /// As [`GenericReceiver::try_recv_timeout`].
    pub fn try_recv_timeout(
        &self,
        timeout: Duration,
    ) -> Result<SerializableDisplayListPayload, TryReceiveError> {
        self.receiver().try_recv_timeout(timeout)
    }

    /// Drop the receiver, but on Windows wait up to `wait` for the data first: a list that is
    /// not wanted may be given up while its sender is about to write the data.
    pub fn discard_within(mut self, wait: Duration) {
        #[cfg(windows)]
        if let Some(receiver) = self.0.take().and_then(GenericReceiver::into_ipc) {
            // As `()`, nothing of the message is read, and its shared memory is closed with it.
            let _ = receiver.to_opaque().to::<()>().try_recv_timeout(wait);
        }
        #[cfg(not(windows))]
        let _ = (&mut self, wait);
    }
}

/// Elsewhere the system closes what is in a message that is never read.
#[cfg(windows)]
impl Drop for DisplayListDataReceiver {
    fn drop(&mut self) {
        if let Some(receiver) = self.0.take().and_then(GenericReceiver::into_ipc) {
            // Never waits for the sender: the gate drops lists on the thread that all processes
            // share. `try_recv` would wait for the rest of a message that has begun.
            receiver.discard();
        }
    }
}

/// Above this many bytes, the items of a display list go to another process in shared memory.
const ITEMS_IN_SHARED_MEMORY_ABOVE: usize = 64 * 1024;

/// The most bytes of items that are taken from shared memory. The receiver copies them, and a
/// sender can name a large region without having written it. The lists of the very long page of
/// issue #1285 have 8.1 MB.
pub const MOST_SHARED_ITEMS_BYTES: usize = 256 * 1024 * 1024;

/// How the items of a display list are written for another process. A very long page has megabytes
/// of them, several times for each letter that is typed, and copying those through the channel is
/// slow ([#1285](https://github.com/preck-dev/project-sisu/issues/1285)). The receiver copies
/// them out of the shared memory before it reads them: the sender can still write into it.
mod items_bytes {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use servo_base::generic_channel::GenericSharedMemory;

    #[derive(Serialize)]
    enum Written<'a> {
        Inline(#[serde(with = "serde_bytes")] &'a [u8]),
        Shared(GenericSharedMemory),
    }

    #[derive(Deserialize)]
    enum Read {
        Inline(#[serde(with = "serde_bytes")] Vec<u8>),
        Shared(GenericSharedMemory),
    }

    pub(super) fn serialize<S: Serializer>(items: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        if items.len() > super::ITEMS_IN_SHARED_MEMORY_ABOVE {
            Written::Shared(GenericSharedMemory::from_bytes(items))
        } else {
            Written::Inline(items)
        }
        .serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        Ok(match Read::deserialize(deserializer)? {
            Read::Inline(items) => items,
            Read::Shared(items) if items.len() <= super::MOST_SHARED_ITEMS_BYTES => items.to_vec(),
            Read::Shared(_) => {
                return Err(serde::de::Error::custom(
                    "a display list has too many bytes of items",
                ));
            },
        })
    }
}

/// The most image keys that a pipeline gets for one request because images wait for them.
pub const MOST_IMAGE_KEYS_FOR_WAITING_IMAGES: u64 = 100;

/// How many image keys `Paint` makes for a pipeline where `waiting` images wait for one. Each
/// batch takes a round trip over the constellation and the page's busy script thread, so ten at a
/// time kept a page with 1,500 images from finishing its load in a minute (issue #1656). The
/// bound is `Paint`'s: `waiting` is what a content process says, and each image that is added
/// holds a descriptor of the first process while it waits for painting. `batch_size` (the
/// preference `image_key_batch_size`) is the least.
pub fn image_keys_in_a_batch(waiting: u32, batch_size: u64) -> u64 {
    u64::from(waiting)
        .min(MOST_IMAGE_KEYS_FOR_WAITING_IMAGES)
        .max(batch_size)
}

/// A mechanism to send messages from ScriptThread to the parent process' WebRender instance.
#[derive(Clone, Deserialize, MallocSizeOf, Serialize)]
pub struct CrossProcessPaintApi(GenericCallback<PaintMessage>);

impl CrossProcessPaintApi {
    /// Create a new [`CrossProcessPaintApi`] struct.
    pub fn new(callback: GenericCallback<PaintMessage>) -> Self {
        CrossProcessPaintApi(callback)
    }

    /// As [`new`](CrossProcessPaintApi::new) with the callback that [`PaintProxy`] makes, for one
    /// content process: `rule` sees each message first, on the router thread of the first
    /// process, and returns it if it may go on to `Paint`. A rule that returns `None` has dealt
    /// with the message itself (`docs/design/process-broker.md`). The rule is also given what
    /// cannot be read, to refuse it; an error that it returns is not passed on.
    ///
    /// `group` is the process's own on the router (issue #645). What `watch` returns is held
    /// while the router runs the callback, so that its drop sees a panic in it (issue #917).
    pub fn new_checked<R, W, G>(
        sender: Sender<Result<PaintMessage, SendError>>,
        waker: Box<dyn EventLoopWaker>,
        group: RouterGroup,
        watch: W,
        mut rule: R,
    ) -> Result<Self, SendError>
    where
        R: FnMut(Result<PaintMessage, SendError>) -> Option<PaintMessage> + Send + 'static,
        W: Fn() -> G + Send + 'static,
    {
        let callback = GenericCallback::new_in_group(
            group,
            move |message: Result<PaintMessage, SendError>| {
                let _watch = watch();
                let Some(message) = rule(message) else {
                    return;
                };
                if let Err(error) = sender.send(Ok(message)) {
                    warn!("Failed to send response ({error:?}).");
                }
                waker.wake();
            },
        )?;
        Ok(CrossProcessPaintApi(callback))
    }

    /// An api that leads nowhere: see [`GenericCallback::dead`].
    pub fn dead() -> Self {
        CrossProcessPaintApi(GenericCallback::dead())
    }

    /// Create a new [`CrossProcessPaintApi`] struct that does not have a listener on the other
    /// end to use for unit testing.
    pub fn dummy() -> Self {
        Self::dummy_with_callback(None)
    }

    /// Create a new [`CrossProcessPaintApi`] struct for unit testing with an optional callback
    /// that can respond to `PaintMessage`s.
    pub fn dummy_with_callback(
        callback: Option<Box<dyn Fn(PaintMessage) + Send + 'static>>,
    ) -> Self {
        let callback = GenericCallback::new(move |msg| {
            if let Some(ref handler) = callback &&
                let Ok(paint_message) = msg
            {
                handler(paint_message);
            }
        })
        .unwrap();
        Self(callback)
    }

    /// Inform WebRender of the existence of this pipeline.
    pub fn send_initial_transaction(&self, webview_id: WebViewId, pipeline: WebRenderPipelineId) {
        if let Err(e) = self
            .0
            .send(PaintMessage::SendInitialTransaction(webview_id, pipeline))
        {
            warn!("Error sending initial transaction: {}", e);
        }
    }

    /// Scroll the given node ([`ExternalScrollId`]) to the provided offset. This
    /// will only adjust the node's scroll position and will *not* do panning in
    /// the pinch zoom viewport.
    pub fn scroll_node_to_offset(
        &self,
        webview_id: WebViewId,
        pipeline_id: WebRenderPipelineId,
        offset: LayoutVector2D,
        external_scroll_id: ExternalScrollId,
    ) {
        if let Err(error) = self.0.send(PaintMessage::ScrollNodeToOffset(
            webview_id,
            pipeline_id,
            offset,
            external_scroll_id,
        )) {
            warn!("Error scrolling node: {error}");
        }
    }

    /// Move a node for a scrolling key: it glides there. `repeat` for a held key.
    pub fn scroll_node_by_key(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        scroll_id: ExternalScrollId,
        delta: LayoutVector2D,
        repeat: bool,
        glide: u32,
    ) {
        if let Err(error) = self.0.send(PaintMessage::ScrollNodeByKey(
            webview_id,
            pipeline_id,
            scroll_id,
            delta,
            repeat,
            glide,
        )) {
            warn!("Error scrolling node: {error}");
        }
    }

    /// Scroll a node smoothly to this offset, as far as it can go.
    pub fn smooth_scroll_node(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        scroll_id: ExternalScrollId,
        offset: LayoutVector2D,
        glide: u32,
    ) {
        if let Err(error) = self.0.send(PaintMessage::SmoothScrollNode(
            webview_id,
            pipeline_id,
            scroll_id,
            offset,
            glide,
        )) {
            warn!("Error scrolling node: {error}");
        }
    }

    /// Put a node that may be gliding at this offset, where it stays.
    pub fn stop_scroll_glide(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        scroll_id: ExternalScrollId,
        offset: LayoutVector2D,
    ) {
        if let Err(error) = self.0.send(PaintMessage::StopScrollGlide(
            webview_id,
            pipeline_id,
            scroll_id,
            offset,
        )) {
            warn!("Error scrolling node: {error}");
        }
    }

    /// Move the WebView's viewport for a scrolling key. This will also do panning in the pinch
    /// zoom viewport if possible and the remaining delta will be used to scroll the root layer.
    ///
    /// Note the value provided here is in `DeviceIndependentPixels` and will first be
    /// converted to `DevicePixels` by the renderer.
    pub fn scroll_viewport_by_key(
        &self,
        webview_id: WebViewId,
        delta: LayoutVector2D,
        repeat: bool,
        glide: u32,
    ) {
        if let Err(error) = self.0.send(PaintMessage::ScrollViewportByKey(
            webview_id, delta, repeat, glide,
        )) {
            warn!("Error scroll viewport: {error}");
        }
    }

    pub fn delay_new_frame_for_canvas(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        canvas_epoch: Epoch,
        image_keys: Vec<ImageKey>,
    ) {
        if let Err(error) = self.0.send(PaintMessage::DelayNewFrameForCanvas(
            webview_id,
            pipeline_id,
            canvas_epoch,
            image_keys,
        )) {
            warn!("Error delaying frames for canvas image updates {error:?}");
        }
    }

    /// Inform the renderer that the rendering epoch has advanced. This typically happens after
    /// a new display list is sent and/or canvas and animated images are updated.
    pub fn update_epoch(&self, webview_id: WebViewId, pipeline_id: PipelineId, epoch: Epoch) {
        if let Err(error) = self.0.send(PaintMessage::UpdateEpoch {
            webview_id,
            pipeline_id,
            epoch,
        }) {
            warn!("Error updating epoch for pipeline: {error:?}");
        }
    }

    /// Inform WebRender of a new display list for the given pipeline.
    /// We send the `PaintDisplayListInfo` and `DisplayListPayload` separately to not overwhelm
    /// the ipc_channel (see <https://github.com/servo/servo/pull/36484>)
    #[servo_tracing::instrument(skip_all)]
    pub fn send_display_list(
        &self,
        webview_id: WebViewId,
        display_list_info: &PaintDisplayListInfo,
        list: BuiltDisplayList,
    ) {
        let (display_list_data, display_list_descriptor) = list.into_data();
        let (Some(data_channel), Some(info_channel)) =
            (generic_channel::channel(), generic_channel::channel())
        else {
            warn!("A display list is dropped: no channel could be made");
            return;
        };
        let (display_list_data_sender, display_list_data_receiver) = data_channel;
        let (display_list_info_sender, display_list_info_receiver) = info_channel;
        if let Err(e) = self.0.send(PaintMessage::SendDisplayList {
            webview_id,
            display_list_descriptor,
            display_list_info_receiver,
            display_list_data_receiver: display_list_data_receiver.into(),
        }) {
            warn!("Error sending display list: {}", e);
        }

        if let Err(error) = display_list_info_sender.send(display_list_info.clone()) {
            warn!("Error sending display list info: {error}. Not sending the rest");
            return;
        }
        let display_list_data = SerializableDisplayListPayload {
            items_data: display_list_data.items_data,
            spatial_tree: display_list_data.spatial_tree,
        };

        if let Err(error) = display_list_data_sender.send(display_list_data) {
            warn!("Error sending display list: {error}");
        }
    }

    /// Change values of the display list number `list_number` of a pipeline.
    pub fn update_properties(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        list_number: u64,
        update: PropertyUpdate,
    ) {
        if let Err(error) = self.0.send(PaintMessage::UpdateProperties {
            webview_id,
            pipeline_id,
            list_number,
            update,
        }) {
            warn!("Error sending property update: {error}");
        }
    }

    /// Ask the Servo renderer to generate a new frame after having new display lists.
    pub fn generate_frame(&self, painter_ids: Vec<PainterId>) {
        if let Err(error) = self.0.send(PaintMessage::GenerateFrame(painter_ids)) {
            warn!("Error generating frame: {error}");
        }
    }

    /// Create a new image key. Blocks until the key is available.
    pub fn generate_image_key_blocking(&self, webview_id: WebViewId) -> Option<ImageKey> {
        let Some((sender, receiver)) = generic_channel::channel() else {
            warn!("No image key: no channel could be made");
            return None;
        };
        self.0
            .send(PaintMessage::GenerateImageKey(webview_id, sender))
            .ok()?;
        receiver.recv().ok()
    }

    /// Sends a message to `Paint` for creating new image keys.
    /// `Paint` will then send a batch of keys over the constellation to the script_thread
    /// and the appropriate pipeline.
    /// `waiting` is how many images wait for a key, see [`image_keys_in_a_batch`].
    pub fn generate_image_key_async(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        waiting: usize,
    ) {
        if let Err(e) = self.0.send(PaintMessage::GenerateImageKeysForPipeline(
            webview_id,
            pipeline_id,
            u32::try_from(waiting).unwrap_or(u32::MAX),
        )) {
            warn!("Could not send image keys to Paint {}", e);
        }
    }

    pub fn add_image(
        &self,
        key: ImageKey,
        descriptor: ImageDescriptor,
        data: SerializableImageData,
        is_animated_image: bool,
    ) {
        self.update_images(
            key.into(),
            [ImageUpdate::AddImage(
                key,
                descriptor,
                data,
                is_animated_image,
            )]
            .into(),
        );
    }

    pub fn update_image(
        &self,
        key: ImageKey,
        descriptor: ImageDescriptor,
        data: SerializableImageData,
        epoch: Option<Epoch>,
    ) {
        self.update_images(
            key.into(),
            [ImageUpdate::UpdateImage(key, descriptor, data, epoch)].into(),
        );
    }

    pub fn delete_image(&self, key: ImageKey) {
        self.update_images(key.into(), [ImageUpdate::DeleteImage(key)].into());
    }

    /// Perform an image resource update operation.
    pub fn update_images(&self, painter_id: PainterId, updates: SmallVec<[ImageUpdate; 1]>) {
        if let Err(e) = self.0.send(PaintMessage::UpdateImages(painter_id, updates)) {
            warn!("error sending image updates: {}", e);
        }
    }

    pub fn remove_unused_font_resources(
        &self,
        painter_id: PainterId,
        keys: Vec<FontKey>,
        instance_keys: Vec<FontInstanceKey>,
    ) {
        if keys.is_empty() && instance_keys.is_empty() {
            return;
        }
        let _ = self
            .0
            .send(PaintMessage::RemoveFonts(painter_id, keys, instance_keys));
    }

    pub fn add_font_instance(
        &self,
        font_instance_key: FontInstanceKey,
        font_key: FontKey,
        size: f32,
        font_instance_options: FontInstanceOptions,
        options: FontInstancePlatformOptions,
        variations: Vec<FontVariation>,
    ) {
        let _x = self.0.send(PaintMessage::AddFontInstance(
            font_key.into(),
            font_instance_key,
            font_key,
            size,
            font_instance_options,
            options,
            variations,
        ));
    }

    pub fn add_font(&self, font_key: FontKey, data: Arc<GenericSharedMemory>, index: u32) {
        let _ = self.0.send(PaintMessage::AddFont(
            font_key.into(),
            font_key,
            data,
            index,
        ));
    }

    pub fn add_system_font(&self, font_key: FontKey, handle: NativeFontHandle) {
        let _ = self.0.send(PaintMessage::AddSystemFont(
            font_key.into(),
            font_key,
            handle,
        ));
    }

    pub fn fetch_font_keys(
        &self,
        number_of_font_keys: usize,
        number_of_font_instance_keys: usize,
        painter_id: PainterId,
    ) -> (Vec<FontKey>, Vec<FontInstanceKey>) {
        let Some((sender, receiver)) = generic_channel::channel() else {
            warn!("No font keys: no channel could be made");
            return (Vec::new(), Vec::new());
        };
        let _ = self.0.send(PaintMessage::GenerateFontKeys(
            number_of_font_keys,
            number_of_font_instance_keys,
            sender,
            painter_id,
        ));
        receiver.recv().unwrap_or_default()
    }

    pub fn viewport(&self, webview_id: WebViewId, description: ViewportDescription) {
        let _ = self.0.send(PaintMessage::Viewport(webview_id, description));
    }

    pub fn pipeline_exited(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        source: PipelineExitSource,
    ) {
        let _ = self.0.send(PaintMessage::PipelineExited(
            webview_id,
            pipeline_id,
            source,
        ));
    }
}

#[derive(Clone)]
pub struct PainterSurfmanDetails {
    pub connection: Connection,
    pub adapter: Adapter,
}

#[derive(Clone, Default)]
pub struct PainterSurfmanDetailsMap(Arc<Mutex<HashMap<PainterId, PainterSurfmanDetails>>>);

impl PainterSurfmanDetailsMap {
    pub fn get(&self, painter_id: PainterId) -> Option<PainterSurfmanDetails> {
        let map = self.0.lock().expect("poisoned");
        map.get(&painter_id).cloned()
    }

    pub fn insert(&self, painter_id: PainterId, details: PainterSurfmanDetails) {
        let mut map = self.0.lock().expect("poisoned");
        let existing = map.insert(painter_id, details);
        assert!(existing.is_none())
    }

    pub fn remove(&self, painter_id: PainterId) {
        let mut map = self.0.lock().expect("poisoned");
        map.remove(&painter_id);
    }
}

/// This trait is used as a bridge between the different GL clients
/// in Servo that handles WebRender ExternalImages and the WebRender
/// ExternalImageHandler API.
//
/// This trait is used to notify lock/unlock messages and get the
/// required info that WR needs.
pub trait WebRenderExternalImageApi {
    fn lock(&mut self, id: u64) -> (ExternalImageSource<'_>, UntypedSize2D<i32>);
    fn unlock(&mut self, id: u64);
}

/// Type of WebRender External Image Handler.
#[derive(Clone, Copy)]
pub enum WebRenderImageHandlerType {
    WebGl,
    Media,
    WebGpu,
}

/// List of WebRender external images to be shared among all external image
/// consumers (WebGL, Media, WebGPU).
/// It ensures that external image identifiers are unique.
#[derive(Default)]
struct WebRenderExternalImageIdManagerInner {
    /// Map of all generated external images.
    external_images: FxHashMap<ExternalImageId, WebRenderImageHandlerType>,
    /// Id generator for the next external image identifier.
    next_image_id: u64,
}

#[derive(Default, Clone)]
pub struct WebRenderExternalImageIdManager(Arc<RwLock<WebRenderExternalImageIdManagerInner>>);

impl WebRenderExternalImageIdManager {
    pub fn next_id(&mut self, handler_type: WebRenderImageHandlerType) -> ExternalImageId {
        let mut inner = self.0.write();
        inner.next_image_id += 1;
        let key = ExternalImageId(inner.next_image_id);
        inner.external_images.insert(key, handler_type);
        key
    }

    pub fn remove(&mut self, key: &ExternalImageId) {
        self.0.write().external_images.remove(key);
    }

    pub fn get(&self, key: &ExternalImageId) -> Option<WebRenderImageHandlerType> {
        self.0.read().external_images.get(key).cloned()
    }
}

/// WebRender External Image Handler implementation.
pub struct WebRenderExternalImageHandlers {
    /// WebGL handler.
    webgl_handler: Option<Box<dyn WebRenderExternalImageApi>>,
    /// Media player handler.
    media_handler: Option<Box<dyn WebRenderExternalImageApi>>,
    /// WebGPU handler.
    webgpu_handler: Option<Box<dyn WebRenderExternalImageApi>>,
    /// A [`WebRenderExternalImageIdManager`] responsible for creating new [`ExternalImageId`]s.
    /// This is shared with the WebGL, WebGPU, and hardware-accelerated media threads and
    /// all other instances of [`WebRenderExternalImageHandlers`] -- one per WebRender instance.
    id_manager: WebRenderExternalImageIdManager,
    /// The images that WebRender has locked and not unlocked yet, one entry for each lock.
    locked_images: Vec<(ExternalImageId, WebRenderImageHandlerType)>,
}

impl WebRenderExternalImageHandlers {
    pub fn new(id_manager: WebRenderExternalImageIdManager) -> Self {
        Self {
            webgl_handler: Default::default(),
            media_handler: Default::default(),
            webgpu_handler: Default::default(),
            id_manager,
            locked_images: Default::default(),
        }
    }

    pub fn id_manager(&self) -> WebRenderExternalImageIdManager {
        self.id_manager.clone()
    }

    pub fn set_handler(
        &mut self,
        handler: Box<dyn WebRenderExternalImageApi>,
        handler_type: WebRenderImageHandlerType,
    ) {
        match handler_type {
            WebRenderImageHandlerType::WebGl => self.webgl_handler = Some(handler),
            WebRenderImageHandlerType::Media => self.media_handler = Some(handler),
            WebRenderImageHandlerType::WebGpu => self.webgpu_handler = Some(handler),
        }
    }
}

impl ExternalImageHandler for WebRenderExternalImageHandlers {
    /// Lock the external image. Then, WR could start to read the
    /// image content.
    /// The WR client should not change the image content until the
    /// unlock() call.
    ///
    /// An image that nobody has made, or that is gone, is [`ExternalImageSource::Invalid`]:
    /// WebRender draws the frame without it.
    fn lock(
        &mut self,
        key: ExternalImageId,
        _channel_index: u8,
        _is_composited: bool,
    ) -> ExternalImage<'_> {
        let handler_type = self.id_manager.get(&key);
        let handler = match handler_type {
            Some(WebRenderImageHandlerType::WebGl) => self.webgl_handler.as_mut(),
            Some(WebRenderImageHandlerType::Media) => self.media_handler.as_mut(),
            Some(WebRenderImageHandlerType::WebGpu) => self.webgpu_handler.as_mut(),
            None => None,
        };
        let (Some(handler_type), Some(handler)) = (handler_type, handler) else {
            warn!("Leaving out an external image that is not known: {key:?}");
            return ExternalImage {
                uv: TexelRect::new(0.0, 0.0, 0.0, 0.0),
                source: ExternalImageSource::Invalid,
            };
        };
        self.locked_images.push((key, handler_type));
        let (source, size) = handler.lock(key.0);
        ExternalImage {
            uv: TexelRect::new(0.0, size.height as f32, size.width as f32, 0.0),
            source,
        }
    }

    /// Unlock the external image. The WR should not read the image
    /// content after this call.
    ///
    /// This goes by what was locked and not by the images that there are now: one may have been
    /// removed since, and its handler still has to let go of it.
    fn unlock(&mut self, key: ExternalImageId, _channel_index: u8) {
        let Some(index) = self
            .locked_images
            .iter()
            .position(|(locked, _)| *locked == key)
        else {
            return;
        };
        let (_, handler_type) = self.locked_images.swap_remove(index);
        let handler = match handler_type {
            WebRenderImageHandlerType::WebGl => self.webgl_handler.as_mut(),
            WebRenderImageHandlerType::Media => self.media_handler.as_mut(),
            WebRenderImageHandlerType::WebGpu => self.webgpu_handler.as_mut(),
        };
        if let Some(handler) = handler {
            handler.unlock(key.0);
        }
    }
}

/// Whether an image that `descriptor` describes lies within `length` bytes of pixels, in a format
/// that the engine makes images in. If not, the error says why.
///
/// WebRender takes the descriptor's word for all of this, so it is compared before WebRender is
/// given an image of a process that is not trusted.
pub fn check_image_descriptor(
    descriptor: &ImageDescriptor,
    length: usize,
) -> Result<(), &'static str> {
    let bytes_per_pixel = match descriptor.format {
        ImageFormat::R8 | ImageFormat::BGRA8 | ImageFormat::RGBA8 => {
            i64::from(descriptor.format.bytes_per_pixel())
        },
        ImageFormat::R16 |
        ImageFormat::RG8 |
        ImageFormat::RG16 |
        ImageFormat::RGBAF32 |
        ImageFormat::RGBAI32 => return Err("its format is not one of the engine's"),
    };
    let width = i64::from(descriptor.size.width);
    let height = i64::from(descriptor.size.height);
    if width <= 0 || height <= 0 {
        return Err("it has no pixels");
    }
    if descriptor.offset < 0 {
        return Err("it begins before its data");
    }
    let row = width * bytes_per_pixel;
    let stride = descriptor.stride.map_or(row, i64::from);
    if stride < row {
        return Err("its rows overlap");
    }
    // The last row needs no more than its pixels. WebRender counts these bytes in an `i32`.
    let end = (height - 1)
        .checked_mul(stride)
        .and_then(|rows| rows.checked_add(row + i64::from(descriptor.offset)));
    match end {
        Some(end) if end <= i64::from(i32::MAX) && end as usize <= length => Ok(()),
        _ => Err("it is larger than its data"),
    }
}

#[derive(Clone, Deserialize, Serialize)]
/// Serializable image updates that must be performed by WebRender.
pub enum ImageUpdate {
    /// Register a new image.
    AddImage(
        ImageKey,
        ImageDescriptor,
        SerializableImageData,
        bool, /* is_animated_image */
    ),
    /// Register many new images at once.
    AddImages(ImageBundle),
    /// Delete a previously registered image registration.
    DeleteImage(ImageKey),
    /// Update an existing image registration.
    UpdateImage(
        ImageKey,
        ImageDescriptor,
        SerializableImageData,
        Option<Epoch>,
    ),
    /// Update an [`ImageDescriptor`] for an existing image. This is used primarily
    /// to modify the data offset for image animations.
    UpdateImageForAnimation(ImageKey, ImageDescriptor),
}

impl ImageUpdate {
    /// The shared memory that the update carries, if it carries any.
    pub fn memory_mut(&mut self) -> Option<&mut GenericSharedMemory> {
        match self {
            Self::AddImage(_, _, SerializableImageData::Raw(memory), _) |
            Self::UpdateImage(_, _, SerializableImageData::Raw(memory), _) => Some(memory),
            Self::AddImages(bundle) => Some(&mut bundle.bytes),
            _ => None,
        }
    }
}

impl Debug for ImageUpdate {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AddImage(image_key, image_desc, _, is_animated_image) => f
                .debug_tuple("AddImage")
                .field(image_key)
                .field(image_desc)
                .field(is_animated_image)
                .finish(),
            Self::AddImages(bundle) => f
                .debug_tuple("AddImages")
                .field(&bundle.images.len())
                .finish(),
            Self::DeleteImage(image_key) => f.debug_tuple("DeleteImage").field(image_key).finish(),
            Self::UpdateImage(image_key, image_desc, _, epoch) => f
                .debug_tuple("UpdateImage")
                .field(image_key)
                .field(image_desc)
                .field(epoch)
                .finish(),
            Self::UpdateImageForAnimation(image_key, image_desc) => f
                .debug_tuple("UpdateAnimation")
                .field(image_key)
                .field(image_desc)
                .finish(),
        }
    }
}

/// New images whose pixels share one piece of memory.
///
/// Between processes every [`GenericSharedMemory`] takes a file descriptor, and the receiving
/// process holds it until the message is handled. A message cannot have more than 64 of them,
/// and a process often not more than 1024, so many small images must not take one each.
#[derive(Clone, Deserialize, Serialize)]
pub struct ImageBundle {
    /// The images with the number of their bytes, in the order in which these are in `bytes`.
    images: Vec<(ImageKey, ImageDescriptor, usize)>,
    bytes: GenericSharedMemory,
}

impl ImageBundle {
    pub fn new(images: Vec<(ImageKey, ImageDescriptor, Vec<u8>)>) -> Self {
        let mut bytes = Vec::with_capacity(images.iter().map(|(.., data)| data.len()).sum());
        let images = images
            .into_iter()
            .map(|(key, descriptor, data)| {
                bytes.extend_from_slice(&data);
                (key, descriptor, data.len())
            })
            .collect();
        Self {
            images,
            bytes: GenericSharedMemory::from_vec(bytes),
        }
    }

    /// The images with their pixels. This ends early if there are fewer bytes than the sender
    /// says, which may be a process that is not trusted.
    pub fn iter(&self) -> impl Iterator<Item = (ImageKey, ImageDescriptor, &[u8])> {
        let mut remaining_bytes = &self.bytes[..];
        self.images
            .iter()
            .map_while(move |(key, descriptor, length)| {
                let (data, rest) = remaining_bytes.split_at_checked(*length)?;
                remaining_bytes = rest;
                Some((*key, *descriptor, data))
            })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
/// Serialized `ImageData`.
pub enum SerializableImageData {
    /// A simple series of bytes, provided by the embedding and owned by WebRender.
    /// The format is stored out-of-band, currently in ImageDescriptor.
    Raw(GenericSharedMemory),
    /// An image owned by the embedding, and referenced by WebRender. This may
    /// take the form of a texture or a heap-allocated buffer.
    External(ExternalImageData),
}

impl From<SerializableImageData> for ImageData {
    fn from(value: SerializableImageData) -> Self {
        match value {
            SerializableImageData::Raw(shared_memory) => {
                ImageData::Raw(shared_memory.into_arc_vec())
            },
            SerializableImageData::External(image) => ImageData::External(image),
        }
    }
}

/// A trait that exposes the embedding layer's `WebView` to the Servo renderer.
/// This is to prevent a dependency cycle between the renderer and the embedding
/// layer.
pub trait WebViewTrait {
    fn id(&self) -> WebViewId;
    fn screen_geometry(&self) -> Option<ScreenGeometry>;
    fn set_animating(&self, new_value: bool);
    /// Notify the embedding layer that this `WebView`'s viewport geometry changed — its size, page
    /// or pinch zoom, or HiDPI scale — so it can refresh geometry, such as the accessibility root
    /// node, that the embedder derives from the viewport rather than from a pipeline update.
    fn notify_viewport_updated(&self);
    /// Make the pointer an arrow: it is on something that is `Paint`'s own, a scroll bar.
    fn set_default_cursor(&self);
}

/// What entity is reporting that a `Pipeline` has exited. Only when all have
/// done this will the renderer discard its details.
#[derive(Clone, Copy, Default, Deserialize, PartialEq, Serialize)]
pub struct PipelineExitSource(u8);

bitflags! {
    impl PipelineExitSource: u8 {
        const Script = 1 << 0;
        const Constellation = 1 << 1;
    }
}

/// A [`PinchZoomInfos`] for a root [`Pipeline`] of an [`WebView`]. For any [`Pipeline`]
/// that is not a root, it should follow the viewport description of its pipeline since
/// pinch-zoom and resizing due to overlay UIs are not applicable there.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct PinchZoomInfos {
    /// The zoom factor (or pinch-zoom).
    pub zoom_factor: Scale<f32, DevicePixel, DevicePixel>,

    /// The size relative to layout viewport.
    pub rect: Rect<f32, CSSPixel>,
}

impl PinchZoomInfos {
    /// New initial [`PinchZoomInfos`] without any pinch-zoom or resizing from a viewport size
    /// for a nested pipeline or newly initialized root pipeline.
    pub fn new_from_viewport_size(size: Size2D<f32, CSSPixel>) -> Self {
        Self {
            zoom_factor: Scale::identity(),
            rect: Rect::from_size(size),
        }
    }
}

#[cfg(test)]
mod tests {
    use webrender_api::units::DeviceIntSize;
    use webrender_api::{IdNamespace, ImageDescriptorFlags};

    use super::*;

    fn image(id: u32, data: &[u8]) -> (ImageKey, ImageDescriptor, Vec<u8>) {
        let descriptor = ImageDescriptor::new(
            data.len() as i32,
            1,
            ImageFormat::R8,
            ImageDescriptorFlags::empty(),
        );
        (ImageKey::new(IdNamespace(1), id), descriptor, data.to_vec())
    }

    fn contents(bundle: &ImageBundle) -> Vec<(u32, i32, Vec<u8>)> {
        bundle
            .iter()
            .map(|(key, descriptor, data)| (key.1, descriptor.size.width, data.to_vec()))
            .collect()
    }

    #[test]
    fn bundled_images_keep_their_pixels() {
        let bundle = ImageBundle::new(vec![
            image(1, &[1, 2, 3]),
            image(2, &[4]),
            image(3, &[5, 6]),
        ]);
        assert_eq!(
            contents(&bundle),
            [(1, 3, vec![1, 2, 3]), (2, 1, vec![4]), (3, 2, vec![5, 6])]
        );
        assert!(contents(&ImageBundle::new(vec![])).is_empty());
    }

    #[test]
    fn bundle_with_too_few_bytes_ends_early() {
        let mut bundle = ImageBundle::new(vec![image(1, &[1, 2]), image(2, &[3]), image(3, &[4])]);
        bundle.images[1].2 = usize::MAX;
        assert_eq!(contents(&bundle), [(1, 2, vec![1, 2])]);
    }

    /// 4 by 3 pixels of 4 bytes, one after the other.
    fn small() -> ImageDescriptor {
        ImageDescriptor::new(4, 3, ImageFormat::BGRA8, ImageDescriptorFlags::empty())
    }

    #[test]
    fn a_descriptor_whose_data_holds_the_image_is_accepted() {
        assert_eq!(check_image_descriptor(&small(), 48), Ok(()));
        assert_eq!(check_image_descriptor(&small(), 1000), Ok(()));
        for (format, length) in [(ImageFormat::R8, 12), (ImageFormat::RGBA8, 48)] {
            let descriptor = ImageDescriptor { format, ..small() };
            assert_eq!(check_image_descriptor(&descriptor, length), Ok(()));
        }
        // The last row needs no more than its pixels.
        let descriptor = ImageDescriptor {
            stride: Some(20),
            offset: 8,
            ..small()
        };
        assert_eq!(check_image_descriptor(&descriptor, 8 + 2 * 20 + 16), Ok(()));
    }

    #[test]
    fn a_descriptor_whose_data_does_not_hold_the_image_is_refused() {
        const LARGER: &str = "it is larger than its data";
        let refused = |descriptor: ImageDescriptor, length: usize| {
            check_image_descriptor(&descriptor, length).expect_err("refused")
        };
        assert_eq!(refused(small(), 47), LARGER);

        let offset = |offset| ImageDescriptor { offset, ..small() };
        assert_eq!(refused(offset(1), 48), LARGER);
        assert_eq!(refused(offset(i32::MAX), 48), LARGER);
        assert_eq!(refused(offset(-1), 48), "it begins before its data");

        let stride = |stride| ImageDescriptor {
            stride: Some(stride),
            ..small()
        };
        assert_eq!(refused(stride(17), 49), LARGER);
        assert_eq!(refused(stride(i32::MAX), 48), LARGER);
        for short in [15, 0, -16, i32::MIN] {
            assert_eq!(refused(stride(short), 48), "its rows overlap");
        }

        let size = |width, height| ImageDescriptor {
            size: DeviceIntSize::new(width, height),
            ..small()
        };
        for (width, height) in [(0, 3), (4, 0), (-4, 3), (4, -3), (-4, -3)] {
            assert_eq!(refused(size(width, height), 48), "it has no pixels");
        }
        // 2^32 bytes, which are 0 in 32 bits.
        assert_eq!(refused(size(1 << 15, 1 << 15), 48), LARGER);
        // More than an `i64` holds.
        assert_eq!(refused(size(i32::MAX, i32::MAX), 48), LARGER);
        // 2^31 bytes: one more than WebRender can count, however long the data is.
        assert_eq!(refused(size(1 << 15, 1 << 14), usize::MAX), LARGER);

        for format in [
            ImageFormat::R16,
            ImageFormat::RG8,
            ImageFormat::RG16,
            ImageFormat::RGBAF32,
            ImageFormat::RGBAI32,
        ] {
            assert_eq!(
                refused(ImageDescriptor { format, ..small() }, 1 << 20),
                "its format is not one of the engine's"
            );
        }
    }

    /// Has a texture for each image, and writes down what it is asked.
    struct Textures(Arc<Mutex<Vec<(&'static str, u64)>>>);

    impl WebRenderExternalImageApi for Textures {
        fn lock(&mut self, id: u64) -> (ExternalImageSource<'_>, UntypedSize2D<i32>) {
            self.0.lock().unwrap().push(("lock", id));
            (
                ExternalImageSource::NativeTexture(7),
                UntypedSize2D::new(4, 3),
            )
        }

        fn unlock(&mut self, id: u64) {
            self.0.lock().unwrap().push(("unlock", id));
        }
    }

    #[test]
    fn an_external_image_that_is_not_known_is_left_out() {
        let mut id_manager = WebRenderExternalImageIdManager::default();
        let mut handlers = WebRenderExternalImageHandlers::new(id_manager.clone());
        let asked = Arc::new(Mutex::new(Vec::new()));
        handlers.set_handler(
            Box::new(Textures(asked.clone())),
            WebRenderImageHandlerType::Media,
        );
        let is_left_out = |handlers: &mut WebRenderExternalImageHandlers, id| {
            let left_out = matches!(
                handlers.lock(id, 0, false).source,
                ExternalImageSource::Invalid
            );
            handlers.unlock(id, 0);
            left_out
        };

        assert!(is_left_out(&mut handlers, ExternalImageId(1000)));
        // A kind of image that nothing in this window answers for.
        let without_handler = id_manager.next_id(WebRenderImageHandlerType::WebGl);
        assert!(is_left_out(&mut handlers, without_handler));

        let known = id_manager.next_id(WebRenderImageHandlerType::Media);
        let image = handlers.lock(known, 0, false);
        assert!(matches!(
            image.source,
            ExternalImageSource::NativeTexture(7)
        ));
        assert_eq!(image.uv, TexelRect::new(0.0, 3.0, 4.0, 0.0));

        // It is removed while it is locked: its handler is still told of the end of the lock.
        id_manager.remove(&known);
        handlers.unlock(known, 0);
        assert!(is_left_out(&mut handlers, known), "it is gone");
        assert_eq!(
            *asked.lock().unwrap(),
            [("lock", known.0), ("unlock", known.0)]
        );
    }
}
