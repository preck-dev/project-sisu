/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Types used by the embedding layer and/or exposed to the API. This crate is responsible for
//! defining types that cross the process boundary from the embedding/rendering layer all the way
//! to script, thus it should have very minimal dependencies on other parts of Servo. If a type
//! is not exposed in the API or doesn't involve messages sent to the embedding/libservo layer, it
//! is probably a better fit for the `servo_constellation_traits` crate.

pub mod embedder_controls;
pub mod geolocation;
pub mod input_events;
pub mod resources;
pub mod user_contents;
pub mod webdriver;

use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt::{Debug, Display, Error, Formatter};
use std::hash::Hash;
use std::ops::Range;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use accesskit::TreeUpdate;
use content_security_policy::Destination;
use crossbeam_channel::Sender;
use euclid::{Box2D, Point2D, Rect, Scale, Size2D, Vector2D};
use http::{HeaderMap, Method, StatusCode};
use log::warn;
use malloc_size_of::malloc_size_of_is_0;
use malloc_size_of_derive::MallocSizeOf;
use pixels::{Multiply, PixelFormat, SharedRasterImage, transform_inplace};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use servo_base::Epoch;
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSender, GenericSharedMemory, RoutedReceiver,
    SendError, SendResult,
};
use servo_base::id::{CursorId, PipelineId, WebViewId};
use servo_geometry::{DeviceIndependentIntRect, DeviceIndependentIntSize};
use servo_url::{OriginSnapshot, ServoUrl};
use strum::{EnumMessage, IntoStaticStr};
use style::queries::values::PrefersColorScheme;
use style_traits::CSSPixel;
use url::Url;
use uuid::Uuid;
use webrender_api::ExternalScrollId;
use webrender_api::units::{
    Au, DeviceIntPoint, DeviceIntRect, DeviceIntSize, DevicePixel, DevicePoint, DeviceRect,
    DeviceVector2D, LayoutPoint, LayoutRect, LayoutSize, LayoutVector2D,
};

pub use crate::embedder_controls::*;
pub use crate::geolocation::*;
pub use crate::input_events::*;
use crate::user_contents::UserContentManagerId;
pub use crate::webdriver::*;

/// A point in a `WebView`, either expressed in device pixels or page pixels.
/// Page pixels are CSS pixels, which take into account device pixel scale,
/// page zoom, and pinch zoom.
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum WebViewPoint {
    Device(DevicePoint),
    Page(Point2D<f32, CSSPixel>),
}

impl WebViewPoint {
    #[doc(hidden)]
    pub fn as_device_point(&self, scale: Scale<f32, CSSPixel, DevicePixel>) -> DevicePoint {
        match self {
            Self::Device(point) => *point,
            Self::Page(point) => *point * scale,
        }
    }
}

impl From<DevicePoint> for WebViewPoint {
    fn from(point: DevicePoint) -> Self {
        Self::Device(point)
    }
}

impl From<LayoutPoint> for WebViewPoint {
    fn from(point: LayoutPoint) -> Self {
        Self::Page(Point2D::new(point.x, point.y))
    }
}

impl From<Point2D<f32, CSSPixel>> for WebViewPoint {
    fn from(point: Point2D<f32, CSSPixel>) -> Self {
        Self::Page(point)
    }
}

/// A rectangle in a `WebView`, either expressed in device pixels or page pixels.
/// Page pixels are CSS pixels, which take into account device pixel scale,
/// page zoom, and pinch zoom.
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum WebViewRect {
    Device(DeviceRect),
    Page(Box2D<f32, CSSPixel>),
}

impl WebViewRect {
    #[doc(hidden)]
    pub fn as_device_rect(&self, scale: Scale<f32, CSSPixel, DevicePixel>) -> DeviceRect {
        match self {
            Self::Device(rect) => *rect,
            Self::Page(rect) => *rect * scale,
        }
    }
}

impl From<DeviceRect> for WebViewRect {
    fn from(rect: DeviceRect) -> Self {
        Self::Device(rect)
    }
}

impl From<LayoutRect> for WebViewRect {
    fn from(rect: LayoutRect) -> Self {
        Self::Page(Box2D::new(
            Point2D::new(rect.min.x, rect.min.y),
            Point2D::new(rect.max.x, rect.max.y),
        ))
    }
}

impl From<Box2D<f32, CSSPixel>> for WebViewRect {
    fn from(rect: Box2D<f32, CSSPixel>) -> Self {
        Self::Page(rect)
    }
}

/// A 2D vector in a `WebView`, either expressed in device pixels or page pixels.
/// Page pixels are CSS pixels, which take into account device pixel scale,
/// page zoom, and pinch zoom.
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum WebViewVector {
    Device(DeviceVector2D),
    Page(Vector2D<f32, CSSPixel>),
}

impl WebViewVector {
    #[doc(hidden)]
    pub fn as_device_vector(&self, scale: Scale<f32, CSSPixel, DevicePixel>) -> DeviceVector2D {
        match self {
            Self::Device(vector) => *vector,
            Self::Page(vector) => *vector * scale,
        }
    }
}

impl From<DeviceVector2D> for WebViewVector {
    fn from(vector: DeviceVector2D) -> Self {
        Self::Device(vector)
    }
}

impl From<LayoutVector2D> for WebViewVector {
    fn from(vector: LayoutVector2D) -> Self {
        Self::Page(Vector2D::new(vector.x, vector.y))
    }
}

impl From<Vector2D<f32, CSSPixel>> for WebViewVector {
    fn from(vector: Vector2D<f32, CSSPixel>) -> Self {
        Self::Page(vector)
    }
}

/// Which ways the area under an autoscroll can go, as `WebView::start_autoscroll` found it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AutoscrollAxes {
    pub sideways: bool,
    pub up_and_down: bool,
}

/// Represents the destination of a scroll operation.
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub enum Scroll {
    /// An offset to scroll by, with positive offsets revealing more content on the bottom
    /// and right of the scrollable area.
    Delta(WebViewVector),
    /// Scroll to the start of the scrollable area.
    Start,
    /// Scroll to the end of the scrollable area.
    End,
}

/// Tracks whether Servo isn't shutting down, is in the process of shutting down,
/// or has finished shutting down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShutdownState {
    NotShuttingDown,
    ShuttingDown,
    FinishedShuttingDown,
}

/// Metadata for custom cursor images
/// <https://developer.mozilla.org/en-US/docs/Web/CSS/Reference/Properties/cursor>
#[derive(Clone, Debug, Deserialize, PartialEq, MallocSizeOf, Serialize)]
pub struct CursorMetadata {
    /// URL used to retrieve the image.
    pub url: Url,
    /// x and y coordinates indicating the cursor hotspot; the precise position within the cursor
    /// that is being pointed to. The numbers are in units of image pixels. They are relative to the
    /// top left corner of the image, which corresponds to (0, 0).
    pub hotspot: (u32, u32),
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, MallocSizeOf, PartialEq, Serialize)]
pub enum NamedCursor {
    None,
    #[default]
    Default,
    Pointer,
    ContextMenu,
    Help,
    Progress,
    Wait,
    Cell,
    Crosshair,
    Text,
    VerticalText,
    Alias,
    Copy,
    Move,
    NoDrop,
    NotAllowed,
    Grab,
    Grabbing,
    EResize,
    NResize,
    NeResize,
    NwResize,
    SResize,
    SeResize,
    SwResize,
    WResize,
    EwResize,
    NsResize,
    NeswResize,
    NwseResize,
    ColResize,
    RowResize,
    AllScroll,
    ZoomIn,
    ZoomOut,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, MallocSizeOf, PartialEq, Serialize)]
pub enum Cursor {
    Named(NamedCursor),
    Image(CursorId),
}

impl Default for Cursor {
    fn default() -> Self {
        Cursor::Named(NamedCursor::default())
    }
}

/// A way for Servo to request that the embedder wake up the main event loop.
///
/// A trait which embedders should implement to allow Servo to request that the
/// embedder spin the Servo event loop on the main thread.
pub trait EventLoopWaker: 'static + Send + Sync {
    fn clone_box(&self) -> Box<dyn EventLoopWaker>;

    /// This method is called when Servo wants the embedder to wake up the event loop.
    ///
    /// Note that this may be called on a different thread than the thread that was used to
    /// start Servo. When called, the embedder is expected to call [`Servo::spin_event_loop`]
    /// on the thread where Servo is running.
    fn wake(&self);
}

impl Clone for Box<dyn EventLoopWaker> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

/// Sends messages to the embedder.
pub struct GenericEmbedderProxy<T> {
    pub sender: Sender<T>,
    pub event_loop_waker: Box<dyn EventLoopWaker>,
}

impl<T> GenericEmbedderProxy<T> {
    pub fn send(&self, message: T) {
        // Send a message and kick the OS event loop awake.
        if let Err(err) = self.sender.send(message) {
            warn!("Failed to send response ({:?}).", err);
        }
        self.event_loop_waker.wake();
    }
}

impl<T> Clone for GenericEmbedderProxy<T> {
    fn clone(&self) -> Self {
        Self {
            sender: self.sender.clone(),
            event_loop_waker: self.event_loop_waker.clone(),
        }
    }
}

pub type EmbedderProxy = GenericEmbedderProxy<EmbedderMsg>;

/// A [`RefreshDriver`] is a trait that can be implemented by Servo embedders in
/// order to drive let Servo know when to start preparing the next frame. For example,
/// on systems that support Vsync notifications, an embedder may want to implement
/// this trait to drive Servo animations via those notifications.
pub trait RefreshDriver {
    /// Servo will call this method when it wants to be informed of the next frame start
    /// time. Implementors should call the callback when it is time to start preparing
    /// the new frame.
    ///
    /// Multiple callbacks may be registered for the same frame. It is up to the implementation
    /// to call *all* callbacks that have been registered since the last frame.
    fn observe_next_frame(&self, start_frame_callback: Box<dyn Fn() + Send + 'static>);
}

/// Credentials to use in an HTTP authentication challenge.
#[derive(Default, Deserialize, PartialEq, Serialize)]
pub struct AuthenticationResponse {
    /// Username for HTTP request authentication
    pub username: String,
    /// Password for HTTP request authentication
    pub password: String,
}

/// The password is not printed.
impl std::fmt::Debug for AuthenticationResponse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("AuthenticationResponse(..)")
    }
}

/// A response to a request to allow or deny an action.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub enum AllowOrDeny {
    Allow,
    Deny,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
/// Whether a protocol handler is requested to be registered or unregistered.
pub enum RegisterOrUnregister {
    Register,
    Unregister,
}

/// A request from Servo to embedder to register or unregister a custom
/// protocol handler for a scheme, typically triggered by web content.
/// See <https://html.spec.whatwg.org/multipage/#custom-handlers>
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ProtocolHandlerUpdateRegistration {
    /// The scheme for the protocol handler.
    pub scheme: String,
    /// The URL to navigate to when handling requests for scheme.
    pub url: ServoUrl,
    /// Whether this update is to register or unregister the protocol handler.
    pub register_or_unregister: RegisterOrUnregister,
}

/// Data about a `WebView` or `<iframe>` viewport: its size and also the
/// HiDPI scale factor to use when rendering the contents.
#[derive(Clone, Copy, Debug, Default, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub struct ViewportDetails {
    /// The size of the layout viewport.
    pub size: Size2D<f32, CSSPixel>,

    /// The scale factor to use to account for HiDPI scaling. This does not take into account
    /// any page or pinch zoom applied by `Paint` to the contents.
    pub hidpi_scale_factor: Scale<f32, CSSPixel, DevicePixel>,

    /// The device dimensions that this viewport is displayed within.
    pub device_size: Size2D<f32, DevicePixel>,
}

impl ViewportDetails {
    /// Convert this [`ViewportDetails`] size to a [`LayoutSize`]. This is the same numerical
    /// value as [`Self::size`], because a `LayoutPixel` is the same as a `CSSPixel`.
    pub fn layout_size(&self) -> LayoutSize {
        Size2D::from_untyped(self.size.to_untyped())
    }
}

/// Unlike [`ScreenGeometry`], the data is in device-independent pixels
/// to be used by DOM APIs
#[derive(Default, Deserialize, Serialize)]
pub struct ScreenMetrics {
    pub screen_size: DeviceIndependentIntSize,
    pub available_size: DeviceIndependentIntSize,
}

/// An opaque identifier for a single history traversal operation.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct TraversalId(Uuid);

impl TraversalId {
    #[expect(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

/// A raster image buffer.
#[derive(Clone, Deserialize, Serialize, MallocSizeOf)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    /// A shared memory block containing the data of one or more image frames.
    #[conditional_malloc_size_of]
    data: Arc<GenericSharedMemory>,
    range: Range<usize>,
}

impl Image {
    /// Creates a new [`Image`] with the given `width` and `height`.
    ///
    /// `data` is a shared memory block containing the pixel data of one or more image frames, in
    /// the given `format`.
    ///
    /// `range` is the byte offset within `data` that is the start of the first frame.
    pub fn new(
        width: u32,
        height: u32,
        data: Arc<GenericSharedMemory>,
        range: Range<usize>,
        format: PixelFormat,
    ) -> Self {
        Self {
            width,
            height,
            format,
            data,
            range,
        }
    }

    /// Return the bytes belonging to the first image frame.
    pub fn data(&self) -> &[u8] {
        &self.data[self.range.clone()]
    }

    /// Unmultiply a copy of the bytes belonging to the first image frame.
    pub fn unmultiply_data(&self) -> Vec<u8> {
        let mut image_data = self.data().to_vec();
        transform_inplace(
            image_data.as_mut_slice(),
            Multiply::UnMultiply,
            false,
            false,
        );
        image_data
    }
}

/// The severity level of a message logged by page content.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, MallocSizeOf)]
#[serde(rename_all = "lowercase")]
pub enum ConsoleLogLevel {
    Log,
    Debug,
    Info,
    Warn,
    Error,
    Trace,
    Dir,
    Table,
}

impl From<ConsoleLogLevel> for log::Level {
    fn from(value: ConsoleLogLevel) -> Self {
        match value {
            ConsoleLogLevel::Log => log::Level::Info,
            ConsoleLogLevel::Debug => log::Level::Debug,
            ConsoleLogLevel::Info => log::Level::Info,
            ConsoleLogLevel::Warn => log::Level::Warn,
            ConsoleLogLevel::Error => log::Level::Error,
            ConsoleLogLevel::Trace => log::Level::Trace,
            ConsoleLogLevel::Dir => log::Level::Info,
            ConsoleLogLevel::Table => log::Level::Info,
        }
    }
}

/// Information about a single Bluetooth device.
#[derive(Clone, Deserialize, Serialize)]
pub struct BluetoothDeviceDescription {
    /// The unique address of this device.
    pub address: String,
    /// A human-readable name for this device.
    pub name: String,
}

/// A rectangle in a pipeline in CSS pixels. This is in the viewport coordinates of the pipeline,
/// which means that it does not take into account nested frames or the transforms applied to them.
#[derive(Deserialize, Serialize)]
pub struct PipelineRect {
    pub rect: Rect<Au, CSSPixel>,
    pub pipeline_id: PipelineId,
}

/// The most bytes that a picture for the clipboard may have: 8192 by 8192 pixels.
pub const MOST_CLIPBOARD_IMAGE_BYTES: usize = 256 << 20;

/// A picture for the clipboard, decoded: 8 bits of red, green, blue and alpha for each pixel, the
/// colours not multiplied with alpha, the rows from the top and with nothing between them. It is
/// made by the page's process, so nothing here holds until [`ClipboardImage::fits`] has said so.
#[derive(Deserialize, Serialize)]
pub struct ClipboardImage {
    pub width: u32,
    pub height: u32,
    pixels: GenericSharedMemory,
}

impl ClipboardImage {
    /// A copy of `pixels`, said to be `width` by `height`.
    pub fn new(width: u32, height: u32, pixels: &[u8]) -> Self {
        Self {
            width,
            height,
            pixels: GenericSharedMemory::from_bytes(pixels),
        }
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// The bytes that a picture of this size has, if it is a size that the clipboard takes.
    pub fn byte_length(width: u32, height: u32) -> Option<usize> {
        (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)
            .filter(|bytes| (1..=MOST_CLIPBOARD_IMAGE_BYTES).contains(bytes))
    }

    /// Whether the sizes fit the pixels that came with them, and the limit.
    pub fn fits(&self) -> bool {
        Self::byte_length(self.width, self.height) == Some(self.pixels.len())
    }
}

/// Messages towards the embedder.
#[derive(Deserialize, IntoStaticStr, Serialize)]
pub enum EmbedderMsg {
    /// A status message to be displayed by the browser chrome.
    Status(WebViewId, Option<String>),
    /// Alerts the embedder that the current page has changed its title.
    ChangePageTitle(WebViewId, Option<String>),
    /// Move the window to a point
    MoveTo(WebViewId, DeviceIntPoint),
    /// Resize the window to size
    ResizeTo(WebViewId, DeviceIntSize),
    /// Show the user a [simple dialog](https://html.spec.whatwg.org/multipage/#simple-dialogs) (`alert()`, `confirm()`,
    /// or `prompt()`). Since their messages are controlled by web content, they should be presented to the user in a
    /// way that makes them impossible to mistake for browser UI.
    ShowSimpleDialog(WebViewId, SimpleDialogRequest),
    /// Request to (un)register protocol handler by page content.
    AllowProtocolHandlerRequest(
        WebViewId,
        ProtocolHandlerUpdateRegistration,
        GenericSender<AllowOrDeny>,
    ),
    /// Wether or not to unload a document
    AllowUnload(WebViewId, GenericSender<AllowOrDeny>),
    /// Inform embedder to clear the clipboard
    ClearClipboard(WebViewId),
    /// Gets system clipboard contents, for the reader named.
    GetClipboardText(
        WebViewId,
        ClipboardReader,
        GenericCallback<Result<String, String>>,
    ),
    /// The first process refused a page's read of the clipboard, so that the window does not get
    /// the request: it is told of the document that read, to show that it asked. Only the first
    /// process makes this message, and nothing answers it.
    ClipboardReadRefused(WebViewId, PermissionSource),
    /// Sets system clipboard contents
    SetClipboardText(WebViewId, String),
    /// Sets the system clipboard to a picture that the person chose to copy in a menu.
    SetClipboardImage(WebViewId, ClipboardImage),
    /// Register a new cursor image in the embedder
    RegisterCursor(WebViewId, CursorId, Image, CursorMetadata),
    /// Changes the cursor.
    SetCursor(WebViewId, Cursor),
    /// The middle button was pressed on a part of the page that has no use of its own for it:
    /// not a link, and the page did not prevent the press (issue #1227). It names that press.
    UnusedMiddlePress(WebViewId, InputEventId),
    /// A link was clicked with the middle button, and the page did not prevent it: the document
    /// that holds the link (its pipeline, then after the link's address its own), the address
    /// of the link, and what the link's load says of that document.
    MiddleClickedLink(WebViewId, PipelineId, Url, Url, LinkLoad),
    /// Inform the embedder that a new favicon was set for the current top-level frame. In the case
    /// that there is no favicon, `None` is sent. A favicon comes with the address of the
    /// document that it was read for, which the embedder may not have been told of yet.
    SetFavicon(WebViewId, Option<(Url, Image)>),
    /// Clears the cursors from the embedder registry
    ClearCursors(WebViewId, Vec<CursorId>),
    /// Get the device independent window rectangle.
    GetWindowRect(WebViewId, GenericSender<DeviceIndependentIntRect>),
    /// Get the device independent screen size and available size.
    GetScreenMetrics(WebViewId, GenericSender<ScreenMetrics>),
    /// Entered or exited fullscreen.
    NotifyFullscreenStateChanged(WebViewId, bool),
    /// The page of the `WebView` is another document than before. Said once for each, also where
    /// the load status stays as it was. The [`PipelineId`] is that of the new top-level document.
    NotifyNewDocument(WebViewId, PipelineId),
    /// The [`LoadStatus`] of the Given `WebView` has changed. The flag is set where the status
    /// must not end a reload that has been asked for meanwhile: a page that has become the page
    /// of the `WebView` again only repeats its status, and the page shown for a crash is not
    /// what the reload asks for.
    NotifyLoadStatusChanged(WebViewId, LoadStatus, bool),
    /// Open dialog to select bluetooth device.
    GetSelectedBluetoothDevice(
        WebViewId,
        Vec<BluetoothDeviceDescription>,
        GenericSender<Option<String>>,
    ),
    /// Request permission without blocking the script thread. The callback is invoked with the user's
    /// decision once it is known. The [`PermissionSource`] says which document asked.
    RequestPermission(
        WebViewId,
        PermissionFeature,
        PermissionSource,
        GenericCallback<PermissionAnswer>,
    ),
    /// Request a single geographic position fix. The callback is invoked exactly once.
    RequestGeolocationPosition(
        WebViewId,
        GeolocationRequestOptions,
        GenericCallback<GeolocationResult>,
    ),
    /// Begin delivering continuous position updates for the given watch.
    StartGeolocationWatch(
        GeolocationWatchId,
        GeolocationRequestOptions,
        GenericCallback<GeolocationResult>,
    ),
    /// Stop delivering updates for a watch started by [`EmbedderMsg::StartGeolocationWatch`].
    StopGeolocationWatch(GeolocationWatchId),
    /// Report the status of Devtools Server with a token that can be used to bypass the permission prompt.
    OnDevtoolsStarted(Result<u16, ()>, String),
    /// Ask the user to allow a devtools client to connect.
    RequestDevtoolsConnection(GenericSender<AllowOrDeny>),
    /// Request to play a haptic effect on a connected gamepad.
    #[cfg(feature = "gamepad")]
    PlayGamepadHapticEffect(
        WebViewId,
        usize,
        GamepadHapticEffectType,
        GenericCallback<bool>,
    ),
    /// Request to stop a haptic effect on a connected gamepad.
    #[cfg(feature = "gamepad")]
    StopGamepadHapticEffect(WebViewId, usize, GenericCallback<bool>),
    /// Request to display a notification.
    ShowNotification(Option<WebViewId>, Notification),
    /// Let the embedder process a DOM Console API message.
    /// <https://developer.mozilla.org/en-US/docs/Web/API/Console_API>
    ShowConsoleApiMessage(Option<WebViewId>, ConsoleLogLevel, String),
    /// Request to the embedder to display a user interface control.
    ShowEmbedderControl(EmbedderControlId, PipelineRect, EmbedderControlRequest),
    /// Request to the embedder to hide a user interface control.
    HideEmbedderControl(EmbedderControlId),
    /// Inform the embedding layer that a particular `InputEvent` was handled by Servo
    /// and the embedder can continue processing it, if necessary.
    InputEventsHandled(WebViewId, Vec<InputEventOutcome>),
    /// Send the embedder an accessibility tree update.
    AccessibilityTreeUpdate(WebViewId, TreeUpdate, Epoch),
    /// Not a message. The gate of a content process puts it behind every few messages that it
    /// passes on, and does not put the next one before the window has taken this one, or the
    /// queue is gone: either drops the sender (#719). It is never serialized, so no process can
    /// send one.
    /// Keep this variant last.
    #[serde(skip)]
    TakenByTheWindow(Sender<()>, Option<WindowShare>),
}

impl Debug for EmbedderMsg {
    fn fmt(&self, formatter: &mut Formatter) -> Result<(), Error> {
        let string: &'static str = self.into();
        write!(formatter, "{string}")
    }
}

/// <https://w3c.github.io/mediasession/#mediametadata>
#[derive(Clone, Debug, Deserialize, Serialize, MallocSizeOf)]
pub struct MediaMetadata {
    /// Title
    pub title: String,
    /// Artist
    pub artist: String,
    /// Album
    pub album: String,
}

impl MediaMetadata {
    pub fn new(title: String) -> Self {
        Self {
            title,
            artist: String::new(),
            album: String::new(),
        }
    }
}

/// <https://w3c.github.io/mediasession/#enumdef-mediasessionplaybackstate>
#[repr(i32)]
#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum MediaSessionPlaybackState {
    /// The browsing context does not specify whether it’s playing or paused.
    None_ = 1,
    /// The browsing context is currently playing media and it can be paused.
    Playing,
    /// The browsing context has paused media and it can be resumed.
    Paused,
}

/// <https://w3c.github.io/mediasession/#dictdef-mediapositionstate>
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MediaPositionState {
    pub duration: f64,
    pub playback_rate: f64,
    pub position: f64,
}

impl MediaPositionState {
    pub fn new(duration: f64, playback_rate: f64, position: f64) -> Self {
        Self {
            duration,
            playback_rate,
            position,
        }
    }
}

/// Type of events sent from script to the embedder about the media session.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum MediaSessionEvent {
    /// Indicates that the media metadata is available.
    SetMetadata(MediaMetadata),
    /// Indicates that the playback state has changed.
    PlaybackStateChange(MediaSessionPlaybackState),
    /// Indicates that the position state is set.
    SetPositionState(MediaPositionState),
}

/// Enum with variants that match the DOM PermissionName enum
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum PermissionFeature {
    Geolocation,
    Notifications,
    Push,
    Midi,
    Camera,
    Microphone,
    Speaker,
    DeviceInfo,
    BackgroundSync,
    Bluetooth,
    PersistentStorage,
    ScreenWakeLock(WakeLockType),
    Gamepad,
}

/// The document that asks for a permission: the origin it runs in, as the web serialises it
/// (scheme, host and port, or `null` for an opaque origin), and whether it is a frame of the page
/// in the view (an `iframe`) or the page itself. It names the document too (its pipeline), so that
/// the first process, which sees the user's input events by pipeline, can tell whether this
/// document was the one that the user acted on (`docs/design/process-broker.md`, check 5).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PermissionSource {
    pub origin: String,
    pub is_frame: bool,
    pub pipeline_id: PipelineId,
}

/// Who reads the system clipboard: the person, by pasting (in a field, or by a paste event that
/// the browser made), or a page, by `navigator.clipboard.readText()`, which names the document
/// that reads. The embedder may decide for a page, as the standard asks for a permission and a
/// click first; it need not for the person, who did it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ClipboardReader {
    Person,
    Page(PermissionSource),
}

/// What the embedder answers to a request for a permission. `NotNow` refuses this one request
/// and is not remembered: the document's state for the feature stays what it was, so that the
/// page may ask again.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum PermissionAnswer {
    Allow,
    Deny,
    NotNow,
}

/// Used to specify the kind of input method editor appropriate to edit a field.
/// This is a subset of htmlinputelement::InputType because some variants of InputType
/// don't make sense in this context.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub enum InputMethodType {
    Color,
    Date,
    DatetimeLocal,
    Email,
    Month,
    Number,
    Password,
    Search,
    Tel,
    Text,
    Time,
    Url,
    Week,
}

#[cfg(feature = "gamepad")]
#[derive(Clone, Debug, Deserialize, Serialize)]
/// <https://w3.org/TR/gamepad/#dom-gamepadhapticeffecttype-dual-rumble>
pub struct DualRumbleEffectParams {
    pub duration: f64,
    pub start_delay: f64,
    pub strong_magnitude: f64,
    pub weak_magnitude: f64,
}

#[cfg(feature = "gamepad")]
#[derive(Clone, Debug, Deserialize, Serialize)]
/// <https://w3.org/TR/gamepad/#dom-gamepadhapticeffecttype>
pub enum GamepadHapticEffectType {
    DualRumble(DualRumbleEffectParams),
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct WebResourceRequest {
    /// The tab that the request is for, also when that tab has been closed meanwhile. `None`
    /// for a request that belongs to no tab.
    pub webview_id: Option<WebViewId>,
    /// The document that the request is of: the page's, or a frame's.
    pub pipeline_id: Option<PipelineId>,
    #[serde(
        deserialize_with = "::hyper_serde::deserialize",
        serialize_with = "::hyper_serde::serialize"
    )]
    pub method: Method,
    #[serde(
        deserialize_with = "::hyper_serde::deserialize",
        serialize_with = "::hyper_serde::serialize"
    )]
    pub headers: HeaderMap,
    pub url: ServoUrl,
    pub destination: Destination,
    pub referrer_url: Option<ServoUrl>,
    pub is_for_main_frame: bool,
    pub is_redirect: bool,
    /// The engine is reading ahead in the page's text and fetching what the page will need;
    /// the page has not asked for it yet. When the page comes to the place, it asks for the
    /// file itself and that is a separate request.
    pub is_reading_ahead: bool,
    /// The engine used a kept copy of a file and is fetching a fresh one in the background.
    /// The page asked once, and was answered.
    pub is_background_refresh: bool,
    /// Whether this is the embedder's own request for a file that the person downloads
    /// (`NetworkManager::fetch_download`). No page causes it.
    pub is_own_download: bool,
    /// The request opens a connection that is kept open (a WebSocket). For such a request
    /// `url` has the scheme `http` or `https`, as the WebSocket specification says, and
    /// `destination` does not tell it apart from another request.
    pub keeps_connection_open: bool,
    /// For a request that follows a redirect (`is_redirect`), the address that the redirect
    /// points to. `url` stays the first address of the request.
    pub redirect_url: Option<ServoUrl>,
    /// The engine has already refused this request, for example because it breaks the
    /// page's security policy, uses a bad port, or is an unencrypted part of an encrypted
    /// page. Nothing will be sent, whatever the embedder answers.
    pub is_already_refused: bool,
    /// The address of the tab's own page, as the document that made the request knows it: its
    /// own address for a document that is the tab's page, the tab page's address for a frame in
    /// it when that page is in the same process. It is read from the document when the request is made, so it is the page that the
    /// request belongs to even while the engine is moving the tab to a new one, when
    /// `WebView::url` still gives the old page's address. `None` for a request that no document
    /// makes (a worker's, for instance); the referrer or `WebView::url` is all that is left then.
    pub page_url: Option<ServoUrl>,
}

#[derive(Clone, Deserialize, Serialize)]
pub enum WebResourceResponseMsg {
    /// Start an interception of this web resource load. It's expected that the client subsequently
    /// send either a `CancelLoad` or `FinishLoad` message after optionally sending chunks of body
    /// data via `SendBodyData`.
    Start(WebResourceResponse),
    /// Send a chunk of body data.
    SendBodyData(Vec<u8>),
    /// Signal that this load has been finished by the interceptor.
    FinishLoad,
    /// Signal that this load has been cancelled by the interceptor.
    CancelLoad,
    /// Signal that this load will not be intercepted.
    DoNotIntercept,
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct WebResourceResponse {
    pub url: Url,
    #[serde(
        deserialize_with = "::hyper_serde::deserialize",
        serialize_with = "::hyper_serde::serialize"
    )]
    pub headers: HeaderMap,
    #[serde(
        deserialize_with = "::hyper_serde::deserialize",
        serialize_with = "::hyper_serde::serialize"
    )]
    pub status_code: StatusCode,
    pub status_message: Vec<u8>,
}

impl WebResourceResponse {
    pub fn new(url: Url) -> WebResourceResponse {
        WebResourceResponse {
            url,
            headers: HeaderMap::new(),
            status_code: StatusCode::OK,
            status_message: b"OK".to_vec(),
        }
    }

    pub fn headers(mut self, headers: HeaderMap) -> WebResourceResponse {
        self.headers = headers;
        self
    }

    pub fn status_code(mut self, status_code: StatusCode) -> WebResourceResponse {
        self.status_code = status_code;
        self
    }

    pub fn status_message(mut self, status_message: Vec<u8>) -> WebResourceResponse {
        self.status_message = status_message;
        self
    }
}

/// What the system wishes of the scroll bar of a page (rule SB10 of
/// `docs/design/ux/scroll-bars.md`). It goes to `Paint` alone: no page is told of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollBarStyle {
    /// The thumb is wide also without the pointer on it: Windows, "Always show scrollbars".
    pub wide: bool,
    /// The colours of a contrast theme, in which the thumb is wide too.
    pub contrast: Option<ScrollBarColours>,
}

/// The colours of the scroll bar in a contrast theme, as red, green and blue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollBarColours {
    /// The theme's colour of text.
    pub thumb: [u8; 3],
    /// The theme's colour of a window.
    pub track: [u8; 3],
}

/// The type of platform theme.
#[derive(Clone, Copy, Debug, Deserialize, Eq, MallocSizeOf, PartialEq, Serialize)]
pub enum Theme {
    /// Light theme.
    Light,
    /// Dark theme.
    Dark,
}

impl From<Theme> for PrefersColorScheme {
    fn from(value: Theme) -> Self {
        match value {
            Theme::Light => PrefersColorScheme::Light,
            Theme::Dark => PrefersColorScheme::Dark,
        }
    }
}

// The type of MediaSession action.
/// <https://w3c.github.io/mediasession/#enumdef-mediasessionaction>
#[derive(Clone, Debug, Deserialize, Eq, Hash, MallocSizeOf, PartialEq, Serialize)]
pub enum MediaSessionActionType {
    /// The action intent is to resume playback.
    Play,
    /// The action intent is to pause the currently active playback.
    Pause,
    /// The action intent is to move the playback time backward by a short period (i.e. a few
    /// seconds).
    SeekBackward,
    /// The action intent is to move the playback time forward by a short period (i.e. a few
    /// seconds).
    SeekForward,
    /// The action intent is to either start the current playback from the beginning if the
    /// playback has a notion, of beginning, or move to the previous item in the playlist if the
    /// playback has a notion of playlist.
    PreviousTrack,
    /// The action is to move to the playback to the next item in the playlist if the playback has
    /// a notion of playlist.
    NextTrack,
    /// The action intent is to skip the advertisement that is currently playing.
    SkipAd,
    /// The action intent is to stop the playback and clear the state if appropriate.
    Stop,
    /// The action intent is to move the playback time to a specific time.
    SeekTo,
}

/// The status of the load in this `WebView`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum LoadStatus {
    /// The load has started, but the headers have not yet been parsed.
    Started,
    /// The `<head>` tag has been parsed in the currently loading page. At this point the page's
    /// `HTMLBodyElement` is now available in the DOM.
    HeadParsed,
    /// The `Document` and all subresources have loaded. This is equivalent to
    /// `document.readyState` == `complete`.
    /// See <https://developer.mozilla.org/en-US/docs/Web/API/Document/readyState>
    Complete,
    /// The current load was stopped, either by the embedder or by script on the page
    /// (for instance, by calling `window.stop()`).
    Stopped,
}

/// Data that could be used to display a desktop notification to the end user
/// when the [Notification API](<https://notifications.spec.whatwg.org/#notifications>) is called.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Notification {
    /// The origin of the page that made the notification, as the notifications specification
    /// serialises it (the scheme, `://`, the host, and the port if there is one; the word `null`
    /// for an origin that has no name). It is
    /// the page's own origin, which the embedder cannot always tell from the address of the tab:
    /// a frame of another site may be the one that shows a notification.
    pub origin: String,
    /// Title of the notification.
    pub title: String,
    /// Body string of the notification.
    pub body: String,
    /// An identifier tag for the notification. Notification with the same tag
    /// can be replaced by another to avoid users' screen being filled up with similar notifications.
    pub tag: String,
    /// The tag for the language used in the notification's title, body, and the title of each its actions. [RFC 5646](https://datatracker.ietf.org/doc/html/rfc5646)
    pub language: String,
    /// A boolean value indicates the notification should remain readily available
    /// until the end user activates or dismisses the notification.
    pub require_interaction: bool,
    /// When `true`, indicates no sounds or vibrations should be made. When `None`,
    /// the device's default settings should be respected.
    pub silent: Option<bool>,
    /// The URL of an icon. The icon will be displayed as part of the notification.
    pub icon_url: Option<ServoUrl>,
    /// Icon's raw image data and metadata.
    pub icon_resource: Option<Arc<SharedRasterImage>>,
    /// The URL of a badge. The badge is used when there is no enough space to display the notification,
    /// such as on a mobile device's notification bar.
    pub badge_url: Option<ServoUrl>,
    /// Badge's raw image data and metadata.
    pub badge_resource: Option<Arc<SharedRasterImage>>,
    /// The URL of an image. The image will be displayed as part of the notification.
    pub image_url: Option<ServoUrl>,
    /// Image's raw image data and metadata.
    pub image_resource: Option<Arc<SharedRasterImage>>,
    /// Actions available for users to choose from for interacting with the notification.
    pub actions: Vec<NotificationAction>,
}

/// Actions available for users to choose from for interacting with the notification.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NotificationAction {
    /// A string that identifies the action.
    pub name: String,
    /// The title string of the action to be shown to the user.
    pub title: String,
    /// The URL of an icon. The icon will be displayed with the action.
    pub icon_url: Option<ServoUrl>,
    /// Icon's raw image data and metadata.
    pub icon_resource: Option<Arc<SharedRasterImage>>,
}

/// Information about a `WebView`'s screen geometry and offset. This is used
/// for the [Screen](https://drafts.csswg.org/cssom-view/#the-screen-interface) CSSOM APIs
/// and `window.screenLeft` / `window.screenX` / `window.screenTop` / `window.screenY` /
/// `window.moveBy`/ `window.resizeBy` / `window.outerWidth` / `window.outerHeight` /
/// `window.screen.availHeight` / `window.screen.availWidth`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScreenGeometry {
    /// The size of the screen in device pixels. This will be converted to
    /// CSS pixels based on the pixel scaling of the `WebView`.
    pub size: DeviceIntSize,
    /// The available size of the screen in device pixels for the purposes of
    /// the `window.screen.availHeight` / `window.screen.availWidth`. This is the size
    /// available for web content on the screen, and should be `size` minus any system
    /// toolbars, docks, and interface elements. This will be converted to
    /// CSS pixels based on the pixel scaling of the `WebView`.
    pub available_size: DeviceIntSize,
    /// The rectangle the `WebView`'s containing window (including OS decorations)
    /// in device pixels for the purposes of the
    /// `window.screenLeft`, `window.outerHeight` and similar APIs.
    /// This will be converted to CSS pixels based on the pixel scaling of the `WebView`.
    pub window_rect: DeviceIntRect,
}

impl From<SelectElementOption> for SelectElementOptionOrOptgroup {
    fn from(value: SelectElementOption) -> Self {
        Self::Option(value)
    }
}

/// The reason of the crash report for a private web view that was not opened, because no private
/// session could be made. It comes without a backtrace, and an embedder can tell it by that.
pub const NO_PRIVATE_SESSION: &str = "The private window could not be opened: the system has no \
                                      file left to open. Close other programs or windows and try \
                                      again.";

/// The address of a node. Layout sends these back. They must be validated via
/// `from_untrusted_node_address` before they can be used, because we do not trust layout.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct UntrustedNodeAddress(pub *const c_void);

malloc_size_of_is_0!(UntrustedNodeAddress);

#[expect(unsafe_code)]
unsafe impl Send for UntrustedNodeAddress {}

impl From<style_traits::dom::OpaqueNode> for UntrustedNodeAddress {
    fn from(o: style_traits::dom::OpaqueNode) -> Self {
        UntrustedNodeAddress(o.0 as *const c_void)
    }
}

impl Serialize for UntrustedNodeAddress {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        (self.0 as usize).serialize(s)
    }
}

impl<'de> Deserialize<'de> for UntrustedNodeAddress {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<UntrustedNodeAddress, D::Error> {
        let value: usize = Deserialize::deserialize(d)?;
        Ok(UntrustedNodeAddress::from_id(value))
    }
}

impl UntrustedNodeAddress {
    /// Creates an `UntrustedNodeAddress` from the given pointer address value.
    #[inline]
    pub fn from_id(id: usize) -> UntrustedNodeAddress {
        UntrustedNodeAddress(id as *const c_void)
    }
}

/// A simplified representation of the CSS `touch-action` property, used by the
/// paint side to decide how a touch gesture may scroll a given node.
///
/// NOTE: Directional variants (`pan-left`/`pan-right`/...) are not supported in Stylo at all.
/// Firefox also fails the parsing.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, MallocSizeOf, PartialEq, Serialize)]
pub enum TouchAction {
    /// `touch-action: auto` (and `manipulation`, `pan-x pan-y`). The paint side
    /// applies the scroll-chaining axis lock: lock to the dominant axis only
    /// when the hit node cannot scroll that axis.
    #[default]
    Auto,
    /// `touch-action: pan-x`. The vertical axis is excluded from input-event
    /// scrolling (chains to ancestor); the gesture locks to its dominant axis.
    PanX,
    /// `touch-action: pan-y`. The horizontal axis is excluded from input-event
    /// scrolling (chains to ancestor); the gesture locks to its dominant axis.
    PanY,
    /// `touch-action: none` (and `pinch-zoom` alone). No single-finger direct
    /// manipulation: do not scroll.
    None,
}

impl TouchAction {
    /// Intersect two values to determine the effective touch behavior of a gesture.
    /// <https://w3c.github.io/pointerevents/#determining-supported-direct-manipulation-behavior>
    pub fn intersect(self, other: Self) -> Self {
        match (self, other) {
            (Self::Auto, other) | (other, Self::Auto) => other,
            (Self::None, _) | (_, Self::None) => Self::None,
            (Self::PanX, Self::PanX) => Self::PanX,
            (Self::PanY, Self::PanY) => Self::PanY,
            (Self::PanX, Self::PanY) | (Self::PanY, Self::PanX) => Self::None,
        }
    }

    /// Encode this value into the second component of a webrender hit test tag.
    pub fn encode(self) -> u16 {
        match self {
            Self::Auto => 0,
            Self::PanX => 1,
            Self::PanY => 2,
            Self::None => 3,
        }
    }

    /// Decode the second component of a webrender hit test tag into `TouchAction`. The
    /// higher bits are those of [`ScriptBlocks`].
    pub fn decode(value: u16) -> Self {
        match value & 3 {
            1 => Self::PanX,
            2 => Self::PanY,
            3 => Self::None,
            // Unknown values decode to `Auto`, with no `touch-action` restriction.
            _ => Self::Auto,
        }
    }
}

impl From<style::values::specified::TouchAction> for TouchAction {
    fn from(stylo: style::values::specified::TouchAction) -> Self {
        use style::values::specified::TouchAction as T;
        if stylo.contains(T::NONE) {
            return TouchAction::None;
        }
        if stylo.contains(T::AUTO) || stylo.contains(T::MANIPULATION) {
            return TouchAction::Auto;
        }
        match (stylo.contains(T::PAN_X), stylo.contains(T::PAN_Y)) {
            (true, true) => TouchAction::Auto,
            (true, false) => TouchAction::PanX,
            (false, true) => TouchAction::PanY,
            (false, false) => TouchAction::None,
        }
    }
}

/// Which scrolls a listener that is not passive could prevent, so that `Paint` waits for
/// script before it scrolls (`docs/design/wheel-without-script.md`).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, MallocSizeOf, PartialEq, Serialize)]
pub struct ScriptBlocks {
    /// The scroll of a wheel: there is a `wheel` listener.
    pub wheel: bool,
    /// The scroll of a finger: there is a `touchstart` or `touchmove` listener, or a control
    /// that is dragged with a finger.
    pub touch: bool,
}

impl ScriptBlocks {
    /// Both kinds of scroll.
    pub const ALL: Self = Self {
        wheel: true,
        touch: true,
    };

    /// What one of the two blocks.
    pub fn union(self, other: Self) -> Self {
        Self {
            wheel: self.wheel || other.wheel,
            touch: self.touch || other.touch,
        }
    }

    /// The bits of the second component of a webrender hit test tag, beside those of
    /// [`TouchAction`].
    pub fn encode(self) -> u16 {
        u16::from(self.wheel) << 2 | u16::from(self.touch) << 3
    }

    /// Read the bits back from the second component of a webrender hit test tag.
    pub fn decode(value: u16) -> Self {
        Self {
            wheel: value & 1 << 2 != 0,
            touch: value & 1 << 3 != 0,
        }
    }
}

/// The result of a hit test in `Paint`.
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct PaintHitTestResult {
    /// The pipeline id of the resulting item.
    pub pipeline_id: PipelineId,

    /// The hit test point in the item's viewport.
    pub point_in_viewport: Point2D<f32, CSSPixel>,

    /// The [`ExternalScrollId`] of the scroll tree node associated with this hit test item.
    pub external_scroll_id: ExternalScrollId,

    /// The intersection of the `touch-action` values of the touched element
    /// and its ancestors up to and including the nearest scroll container
    /// that can be panned by touch.
    pub touch_action: TouchAction,

    /// What a listener on the touched element or one of its ancestors could prevent.
    pub blocks: ScriptBlocks,
}

/// For a given pipeline, whether any animations are currently running
/// and any animation callbacks are queued
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum AnimationState {
    /// Animations are active but no callbacks are queued
    AnimationsPresent,
    /// Animations are active and callbacks are queued
    AnimationCallbacksPresent,
    /// No animations are active and no callbacks are queued
    NoAnimationsPresent,
    /// No animations are active but callbacks are queued
    AnimationCallbacksAbsent,
}

/// A sequence number generated by a script thread for its pipelines. The
/// constellation attaches the target pipeline's last seen `FocusSequenceNumber`
/// to every focus-related message it sends.
///
/// This is used to resolve the inconsistency that occurs due to bidirectional
/// focus state synchronization and provide eventual consistency. Example:
///
/// ```text
/// script                            constellation
/// -----------------------------------------------------------------------
/// send ActivateDocument ----------> receive ActivateDocument
///                             ,---- send FocusDocument
///                             |
/// focus an iframe             |
/// send Focus -----------------|---> receive Focus
///                             |     focus the iframe's content document
/// receive FocusDocument <-----'     send FocusDocument to the content pipeline --> ...
/// unfocus the iframe
/// focus the document
///
/// Final state:                      Final state:
///  the iframe is not focused         the iframe is focused
/// ```
///
/// When the above sequence completes, from the script thread's point of view,
/// the iframe is unfocused, but from the constellation's point of view, the
/// iframe is still focused.
///
/// This inconsistency can be resolved by associating a sequence number to each
/// message. Whenever a script thread initiates a focus operation, it generates
/// and sends a brand new sequence number. The constellation attaches the
/// last-received sequence number to each message it sends. This way, the script
/// thread can discard out-dated incoming focus messages, and eventually, all
/// actors converge to the consistent state which is determined based on the
/// last focus message received by the constellation.
///
/// ```text
/// script                            constellation
/// -----------------------------------------------------------------------
/// send ActivateDocument ----------> receive ActivateDocument
///                             ,---- send FocusDocument (0)
///                             |
/// seq_number += 1             |
/// focus an iframe             |
/// send Focus (1) -------------|---> receive Focus (1)
///                             |     focus the iframe's content document
/// receive FocusDocument (0) <-'     send FocusDocument to the content pipeline --> ...
/// ignore it because 0 < 1
///
/// Final state:                      Final state:
///  the iframe is focused             the iframe is focused
/// ```
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Deserialize,
    Eq,
    Hash,
    MallocSizeOf,
    PartialEq,
    Serialize,
    PartialOrd,
)]
pub struct FocusSequenceNumber(pub u64);

impl Display for FocusSequenceNumber {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result<(), Error> {
        Display::fmt(&self.0, f)
    }
}

/// The number of one question for a page as a PDF, which the answer carries.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct PdfRequestId(pub usize);

/// The largest PDF that the process of a page may answer with.
pub const MOST_PDF_BYTES: usize = 256 * 1024 * 1024;

/// The size of a sheet, in PDF points (1/72 inch).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperSize {
    pub width: f32,
    pub height: f32,
}

impl PaperSize {
    /// 210 mm by 297 mm.
    pub const A4: Self = Self {
        width: 595.276,
        height: 841.89,
    };
    /// 8.5 inches by 11 inches.
    pub const LETTER: Self = Self {
        width: 612.,
        height: 792.,
    };
}

/// Why a page was not saved as a PDF.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum PdfError {
    /// There is no page to ask.
    NotReady,
    /// A side of the sheet is not between 3 and 14,400 points, which is what a PDF holds.
    PaperSize,
    /// The PDF would be larger than [`MOST_PDF_BYTES`].
    TooLarge,
    /// The answer of the page's process does not begin as a PDF does.
    NotAPdf,
    /// The page was closed, or its process ended, or the PDF could not be written.
    Failed,
}

/// An identifier for a particular JavaScript evaluation that is used to track the
/// evaluation from the embedding layer to the script layer and then back.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct JavaScriptEvaluationId(pub usize);

/// A JavaScript value produced by evaluation of a script.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum JSValue {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    Element(String),
    ShadowRoot(String),
    Frame(String),
    Window(String),
    Array(Vec<JSValue>),
    Object(HashMap<String, JSValue>),
}

/// Information about a JavaScript error that occured during the evaluation of a script.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct JavaScriptErrorInfo {
    pub message: String,
    pub filename: String,
    pub stack: Option<String>,
    pub line_number: u64,
    pub column: u64,
}

/// Indicates the reason that JavaScript evaluation failed due serializing issues the
/// result of the evaluation.
#[derive(Clone, Debug, Deserialize, EnumMessage, PartialEq, Serialize)]
pub enum JavaScriptEvaluationResultSerializationError {
    /// Serialization could not complete because a JavaScript value contained a detached
    /// shadow root according to <https://w3c.github.io/webdriver/#dfn-internal-json-clone>.
    DetachedShadowRoot,
    /// Serialization could not complete because a JavaScript value contained a "stale"
    /// element reference according to <https://w3c.github.io/webdriver/#dfn-get-a-known-element>.
    StaleElementReference,
    /// Serialization could not complete because a JavaScript value of an unknown type
    /// was encountered.
    UnknownType,
    /// This is a catch all for other kinds of errors that can happen during JavaScript value
    /// serialization. For instances where this can happen, see:
    /// <https://w3c.github.io/webdriver/#dfn-clone-an-object>.
    OtherJavaScriptError,
}

/// An error that happens when trying to evaluate JavaScript on a `WebView`.
#[derive(Clone, Debug, Deserialize, EnumMessage, PartialEq, Serialize)]
pub enum JavaScriptEvaluationError {
    /// The `Document` of frame that the script was going to execute in no longer exists.
    DocumentNotFound,
    /// The script could not be compiled.
    CompilationFailure,
    /// The script could not be evaluated.
    EvaluationFailure(Option<JavaScriptErrorInfo>),
    /// An internal Servo error prevented the JavaSript evaluation from completing properly.
    /// This indicates a bug in Servo.
    InternalError,
    /// The `WebView` on which this evaluation request was triggered is not ready. This might
    /// happen if the `WebView`'s `Document` is changing due to ongoing load events, for instance.
    WebViewNotReady,
    /// The script executed successfully, but Servo could not serialize the JavaScript return
    /// value into a [`JSValue`].
    SerializationError(JavaScriptEvaluationResultSerializationError),
}

#[repr(i32)]
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum ScreenshotCaptureError {
    /// The screenshot request failed to read the screenshot image from the `WebView`'s
    /// `RenderingContext`.
    CouldNotReadImage,
    /// The WebView that this screenshot request was made for no longer exists.
    WebViewDoesNotExist,
    /// WebRender's drawing thread has ended, and no picture is made any more. The browser has
    /// to be started again.
    DrawingStopped,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct RgbColor {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

/// A Script to Embedder Channel
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct ScriptToEmbedderChan(GenericCallback<EmbedderMsg>);

impl ScriptToEmbedderChan {
    /// Create a new Channel allowing script to send messages to the Embedder
    pub fn new(
        embedder_chan: Sender<EmbedderMsg>,
        waker: Box<dyn EventLoopWaker>,
    ) -> ScriptToEmbedderChan {
        let embedder_callback = GenericCallback::new(move |embedder_msg| {
            let msg = match embedder_msg {
                Ok(embedder_msg) => embedder_msg,
                Err(err) => {
                    log::warn!("Script to Embedder message error: {err}");
                    return;
                },
            };
            let _ = embedder_chan.send(msg);
            waker.wake();
        })
        .expect("Failed to create channel");
        ScriptToEmbedderChan(embedder_callback)
    }

    /// As [`new`](ScriptToEmbedderChan::new), for one content process: `rule` sees each message
    /// first, on a thread of its own (not the router thread of the first process, which is one
    /// for every process), and returns it if it may go on to the embedder. A rule that returns
    /// `None` has dealt with the message itself (docs/design/process-broker.md). The thread reads
    /// inside `scope`: the senders in a message are replaced by ones that the embedder answers
    /// into without waiting for the process (F31). The thread waits when the embedder is behind
    /// by [`UNTAKEN_PER_GATE`] messages or [`UNTAKEN_BYTES_PER_GATE`] bytes, so that what the
    /// process sends does not pile up in the first process (#719). `waited` is told how long
    /// each such wait was.
    pub fn new_checked(
        embedder_chan: Sender<EmbedderMsg>,
        waker: Box<dyn EventLoopWaker>,
        scope: std::sync::Arc<dyn servo_base::generic_channel::AnswerScope>,
        mut rule: impl FnMut(EmbedderMsg) -> Option<EmbedderMsg> + Send + 'static,
        mut waited: impl FnMut(Duration) + Send + 'static,
    ) -> Result<ScriptToEmbedderChan, SendError> {
        // The marker behind the last full batch, which the window may not have taken yet.
        let mut marker: Option<crossbeam_channel::Receiver<()>> = None;
        let mut since_marker = 0;
        let mut bytes_since_marker = 0usize;
        let embedder_callback = GenericCallback::new_read_on_thread(
            "Gate:embedder".to_owned(),
            scope,
            move |embedder_msg| {
                let msg = match embedder_msg {
                    Ok(embedder_msg) => embedder_msg,
                    Err(err) => {
                        log::warn!("Script to Embedder message error: {err}");
                        return;
                    },
                };
                let Some(msg) = rule(msg) else {
                    return;
                };
                // Without a thread of its own, this runs on the sender's thread and must not wait.
                if !servo_base::generic_channel::use_ipc() {
                    let _ = embedder_chan.send(msg);
                    waker.wake();
                    return;
                }
                // What the message holds here: its bytes, the shared memory in it, and for each
                // region of that the weight of the descriptor that it holds.
                let measured = servo_base::generic_channel::measure_answer(&msg);
                let bytes = measured
                    .bytes
                    .saturating_add(measured.regions.saturating_mul(REGION_WEIGHT_PER_GATE));
                // A large one first takes its room among those of all processes, which the
                // marker behind it gives back.
                let share = (bytes >= UNTAKEN_BYTES_PER_GATE / 2).then(|| {
                    let began = Instant::now();
                    let share = WINDOW_ROOM.take(bytes);
                    waited(began.elapsed());
                    share
                });
                let _ = embedder_chan.send(msg);
                since_marker += 1;
                bytes_since_marker = bytes_since_marker.saturating_add(bytes);
                if since_marker < UNTAKEN_PER_GATE / 2 &&
                    bytes_since_marker < UNTAKEN_BYTES_PER_GATE / 2
                {
                    waker.wake();
                    return;
                }
                since_marker = 0;
                bytes_since_marker = 0;
                let (taken, until_taken) = crossbeam_channel::bounded(0);
                let previous = marker.replace(until_taken);
                let _ = embedder_chan.send(EmbedderMsg::TakenByTheWindow(taken, share));
                waker.wake();
                // Nothing is sent into it: this returns when the sender is dropped.
                if let Some(previous) = previous {
                    let began = Instant::now();
                    let _ = previous.recv();
                    waited(began.elapsed());
                }
            },
        )?;
        Ok(ScriptToEmbedderChan(embedder_callback))
    }

    /// A channel that leads nowhere: see [`GenericCallback::dead`].
    pub fn dead() -> ScriptToEmbedderChan {
        ScriptToEmbedderChan(GenericCallback::dead())
    }

    /// Send a message to and wake the Embedder
    pub fn send(&self, msg: EmbedderMsg) -> SendResult {
        self.0.send(msg)
    }
}

/// The most messages of one content process that wait for the window before its gate waits
/// (#719). Many: the window takes them only when it runs its loop, a page that logs or moves the
/// pointer says many small things, and what a page says must not fall behind what the
/// constellation says of it, as a title behind the end of its load.
pub const UNTAKEN_PER_GATE: usize = 512;

/// The most bytes of those messages, with their shared memory (#719). One message larger than
/// half of this is followed by a marker of its own.
pub const UNTAKEN_BYTES_PER_GATE: usize = 4 << 20;

/// The most bytes that the large messages of **all** content processes together have waiting for
/// the window (#719): those of at least half of [`UNTAKEN_BYTES_PER_GATE`]. One that is larger
/// than this waits alone. Smaller ones are bounded for each process only.
pub const UNTAKEN_BYTES_OF_ALL: usize = 64 << 20;

/// The room that the large messages share, given out in the order in which it was asked for, so
/// that a process that sends many does not keep a larger one of another waiting for ever.
struct WindowRoom {
    /// The bytes taken, the next turn to hand out, and the turn that is served.
    state: Mutex<(usize, u64, u64)>,
    changed: Condvar,
}

static WINDOW_ROOM: WindowRoom = WindowRoom {
    state: Mutex::new((0, 0, 0)),
    changed: Condvar::new(),
};

impl WindowRoom {
    /// Wait until `bytes` fit, or nothing else is there.
    fn take(&'static self, bytes: usize) -> WindowShare {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let turn = state.1;
        state.1 += 1;
        let mut state = self
            .changed
            .wait_while(state, |(used, _, served)| {
                *served != turn || (*used != 0 && used.saturating_add(bytes) > UNTAKEN_BYTES_OF_ALL)
            })
            .unwrap_or_else(PoisonError::into_inner);
        state.0 = state.0.saturating_add(bytes);
        state.2 += 1;
        self.changed.notify_all();
        WindowShare(bytes)
    }
}

/// The room of one large message, given back when this is dropped.
pub struct WindowShare(usize);

impl Drop for WindowShare {
    fn drop(&mut self) {
        let mut state = WINDOW_ROOM
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.0 = state.0.saturating_sub(self.0);
        WINDOW_ROOM.changed.notify_all();
    }
}

/// What each region of shared memory in such a message adds to its bytes. A region holds a
/// descriptor of the first process until the window has taken it, which the budget of descriptors
/// does not count (#532): this keeps them to about 32 for a process, however small they are.
pub const REGION_WEIGHT_PER_GATE: usize = 128 << 10;

/// The most messages of content processes that one of the constellation's readers holds before it
/// takes no more (#719). Not one, for the same reason as [`UNTAKEN_PER_GATE`]: a reader that
/// holds one lags behind what a script says to the window, and a load then ends out of order.
pub const WAITING_FOR_THE_CONSTELLATION: usize = 16;

/// The most bytes of the messages that one of those readers holds, shared memory counted; one
/// larger message waits alone (#719). The readers are one for all processes, so this is what all
/// of them together can have waiting there.
pub const WAITING_BYTES_FOR_THE_CONSTELLATION: usize = 16 << 20;

/// The constellation's end of a channel that content processes send into (through their gates).
/// With several processes, a sender waits while the constellation is behind, so that what a
/// content process sends does not pile up in the first process (#719). The constellation never
/// sends into such a channel itself. In a single process the queue stays without an end: a script
/// thread and the constellation could otherwise each wait for the other to read. The threads of
/// client and cache storage read what their content processes send in the same way.
/// `None` if the thread that reads the channel cannot be started.
pub fn route_for_processes<T>(
    receiver: GenericReceiver<T>,
    several_processes: bool,
) -> Option<RoutedReceiver<T>>
where
    T: for<'de> Deserialize<'de> + Serialize + Send + 'static,
{
    if several_processes {
        receiver.route_bounded_bytes(
            WAITING_FOR_THE_CONSTELLATION,
            WAITING_BYTES_FOR_THE_CONSTELLATION,
        )
    } else {
        Some(receiver.route_preserving_errors())
    }
}

/// As [`route_for_processes`], for a queue that gates in the first process send into.
pub fn queue_for_processes<T>() -> (crossbeam_channel::Sender<T>, crossbeam_channel::Receiver<T>) {
    crossbeam_channel::bounded(WAITING_FOR_THE_CONSTELLATION)
}

/// What the load of a link says of the page that has it, for an embedder that opens the link in a
/// `WebView` of its own: give it to `WebViewBuilder::opened_by_link` as it came. The default says
/// nothing of the page. A private window's page only says which requests are upgraded. The engine
/// takes it only for a `WebView` of the same kind, private or not, as that page's.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct LinkLoad {
    /// Whether the page is in a private `WebView`.
    pub private: bool,
    /// The origin of the page: `Sec-Fetch-Site` and `Origin` are by it.
    pub origin: Option<OriginSnapshot>,
    /// The address that `Referer` is made from, if the link may send one.
    pub referrer: Option<ServoUrl>,
    /// The `Referrer-Policy` of that request, as the header writes it.
    pub referrer_policy: String,
    /// Whether the page has `upgrade-insecure-requests`, by its own policy or an inherited one.
    pub upgrade_insecure_requests: bool,
    /// The hosts and ports that a navigation is upgraded for, by the same directive.
    pub upgrade_insecure_hosts: Vec<(String, u16)>,
}

/// Used for communicating the details of a new `WebView` created by the embedder
/// back to the constellation.
#[derive(Deserialize, Serialize)]
pub struct NewWebViewDetails {
    pub webview_id: WebViewId,
    pub viewport_details: ViewportDetails,
    pub user_content_manager_id: Option<UserContentManagerId>,
    /// Whether this is a private page. Read for a `WebView` that the embedder opens itself; one
    /// that a page opened has its opener's kind.
    pub is_private: bool,
    /// Set if the embedder opens the `WebView` for a link of a page.
    pub link: Option<LinkLoad>,
}

#[derive(Serialize, Deserialize, Debug)]
/// A request to load a URL. This can be used to trigger a configurable load in a `WebView`.
///
/// ```
///  let mut headers = http::HeaderMap::new();
///  headers.append(HeaderName::from_static("CustomHeader"), "Value".parse().unwrap());
///  let url_request = URLRequest::new(url).headers(headers);
///  webview.load_request(url_request);
/// ```
pub struct UrlRequest {
    pub url: ServoUrl,
    #[serde(
        deserialize_with = "hyper_serde::deserialize",
        serialize_with = "hyper_serde::serialize"
    )]
    pub headers: HeaderMap,
}

impl UrlRequest {
    pub fn new(url: Url) -> Self {
        UrlRequest {
            url: url.into(),
            headers: HeaderMap::new(),
        }
    }

    /// Set headers that will be added to the Headers
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.headers = headers;
        self
    }
}

/// The type of wake lock to acquire or release.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum WakeLockType {
    Screen,
}

/// Trait for platform-specific wake lock support.
///
/// Implementations are responsible for interacting with the OS to prevent
/// the screen (or other resources) from sleeping while a wake lock is held.
pub trait WakeLockDelegate: Send + Sync {
    /// Acquire a wake lock of the given type, preventing the associated
    /// resource from sleeping. Called when the aggregate lock count transitions
    /// from 0 to 1. Returns an error if the OS fails to grant the lock.
    fn acquire(&self, type_: WakeLockType) -> Result<(), Box<dyn std::error::Error>>;

    /// Release a previously acquired wake lock of the given type, allowing
    /// the resource to sleep. Called when the aggregate lock count transitions
    /// from N to 0.
    fn release(&self, type_: WakeLockType) -> Result<(), Box<dyn std::error::Error>>;
}
