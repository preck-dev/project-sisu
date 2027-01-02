/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! This module contains traits in script used generically in the rest of Servo.
//! The traits are here instead of in script so that these modules won't have
//! to depend on script.

#![deny(missing_docs)]
#![deny(unsafe_code)]

use std::cell::Cell;
use std::fmt;

use accesskit::ActionRequest;
use bitflags::bitflags;
use crossbeam_channel::RecvTimeoutError;
#[cfg(feature = "devtools")]
use devtools_traits::ScriptToDevtoolsControlMsg;
use embedder_traits::user_contents::{UserContentManagerId, UserContents};
use embedder_traits::{
    EmbedderControlId, EmbedderControlResponse, FocusSequenceNumber, InputEvent, InputEventAndId,
    JavaScriptEvaluationId, MediaSessionActionType, MouseButton, PaintHitTestResult, PaperSize,
    PdfRequestId, PermissionFeature, ScriptToEmbedderChan, Theme, ViewportDetails,
    WebDriverScriptCommand,
};
use euclid::{Box2D, Point2D, Rect, Scale, Size2D};
use fonts_traits::{SystemFontServiceProxySender, WebFontLoadEvent};
use keyboard_types::Modifiers;
use malloc_size_of::malloc_size_of_is_0;
use malloc_size_of_derive::MallocSizeOf;
use media::WindowGLContext;
use net_traits::ResourceThreads;
use net_traits::response::PendingRedirect;
use net_traits::third_party::Above;
use paint_api::{CrossProcessPaintApi, PinchZoomInfos};
use pixels::PixelFormat;
use profile_traits::mem;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize, Serializer};
use servo_base::Epoch;
#[cfg(feature = "devtools")]
use servo_base::generic_channel::GenericCallback;
use servo_base::generic_channel::{GenericReceiver, GenericSender, note_lone_message};
use servo_base::id::{
    BrowsingContextId, HistoryStateId, LCPCandidateID, PipelineId, PipelineNamespaceId,
    PipelineNamespaceRequest, ScriptEventLoopId, ServiceWorkerId, ServiceWorkerRegistrationId,
    WebViewId,
};
#[cfg(feature = "bluetooth")]
use servo_bluetooth_traits::BluetoothRequest;
#[cfg(feature = "webgl")]
use servo_canvas_traits::webgl::WebGLPipeline;
use servo_config::prefs::PrefValue;
use servo_constellation_traits::{
    HistoryEntryKey, KeptEntryScroll, KeyboardScroll, LoadData, NavigationHistoryBehavior,
    PaintMetricEvent, RemoteFocusOperation, ScriptToConstellationSender, ScrollStateUpdate,
    ServiceWorkerState, StructuredSerializedData, TargetSnapshotParams, WindowSizeType,
};
use servo_url::{ImmutableOrigin, ServoUrl};
use storage_traits::StorageThreads;
use storage_traits::webstorage_thread::WebStorageType;
use strum::IntoStaticStr;
use style_traits::{CSSPixel, SpeculativePainter};
use stylo_atoms::Atom;
#[cfg(feature = "webgpu")]
use webgpu_traits::WebGPUMsg;
use webrender_api::ImageKey;
use webrender_api::units::DevicePixel;

/// A representation of the `WebView` state that is kept in each `EventLoop`
/// and in the `Constellation`.
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct WebViewState {
    /// The [`WebViewId`] of this `WebView`.
    pub id: WebViewId,
    /// The platform [`Theme`] to use for this `WebView`.
    pub theme: Cell<Theme>,
    /// Whether or not the `WebView` has system focus. More than one `WebView` may have
    /// system focus at one time.
    pub has_system_focus: Cell<bool>,
    /// A page opened this `WebView` with `noopener`: its pages have no opener, and script may
    /// close it all the same (<https://html.spec.whatwg.org/multipage/#script-closable>).
    pub closable_by_script: bool,
}

/// The initial data required to create a new `Pipeline` attached to an existing `ScriptThread`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NewPipelineInfo {
    /// The [`WebViewState`] of the `WebView` that this pipeline belongs to.
    pub webview_state: WebViewState,
    /// The ID of the parent pipeline and frame type, if any.
    /// If `None`, this is a root pipeline.
    pub parent_info: Option<PipelineId>,
    /// Id of the newly-created pipeline.
    pub new_pipeline_id: PipelineId,
    /// Id of the browsing context associated with this pipeline.
    pub browsing_context_id: BrowsingContextId,
    /// Id of the opener, if any
    pub opener: Option<BrowsingContextId>,
    /// Network request data which will be initiated by the script thread.
    pub load_data: LoadData,
    /// Initial [`ViewportDetails`] for this layout.
    pub viewport_details: ViewportDetails,
    /// The ID of the `UserContentManager` associated with this new pipeline's `WebView`.
    pub user_content_manager_id: Option<UserContentManagerId>,
    /// Whether the `WebView` is hidden now: the document starts with its visibility state
    /// "hidden".
    pub webview_hidden: bool,
    /// A snapshot of the navigation parameters of the target of this navigation.
    pub target_snapshot_params: TargetSnapshotParams,
    /// Name of this iframe, if any
    pub frame_name: Option<String>,
    /// The state of the history entry, for a page that history loads again.
    pub history_state: Option<RestoredHistoryState>,
    /// Whether the entry that history loads the document for has `history.scrollRestoration`
    /// set to `manual`.
    pub manual_scroll_restoration: bool,
    /// A redirect to another site, which the document follows in place of fetching
    /// `load_data.url`: the network answered the navigation of another process with it (issue
    /// #941).
    pub redirect: Option<Box<PendingRedirect>>,
    /// What the pages above this one are (`net_traits::third_party`).
    pub above: Box<Above>,
    /// Whether the person's exception holds for the site at the top above this page, for a
    /// content process, which does not have the list (`net_traits::third_party::excepts`).
    /// `false` with one process, which reads the list itself.
    pub excepted: bool,
}

/// The history state of the entry that a document is shown for, sent to a document that may
/// not read it itself.
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct RestoredHistoryState {
    /// The number that the entry names the state by.
    pub id: HistoryStateId,
    /// The structured data, as `pushState` or `replaceState` stored it.
    pub data: Vec<u8>,
    /// The origin of the document that stored it. No document of another origin is given it.
    pub origin: ImmutableOrigin,
}

/// When a pipeline is closed, should its browsing context be discarded too?
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum DiscardBrowsingContext {
    /// Discard the browsing context
    Yes,
    /// Don't discard the browsing context
    No,
}

/// Is a document fully active, active or inactive?
/// A document is active if it is the current active document in its session history,
/// it is fuly active if it is active and all of its ancestors are active,
/// and it is inactive otherwise.
///
/// * <https://html.spec.whatwg.org/multipage/#active-document>
/// * <https://html.spec.whatwg.org/multipage/#fully-active>
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, MallocSizeOf, PartialEq, Serialize)]
pub enum DocumentActivity {
    /// An inactive document
    Inactive,
    /// An active but not fully active document
    Active,
    /// A fully active document
    FullyActive,
}

/// Type of recorded progressive web metric
#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum ProgressiveWebMetricType {
    /// Time to first Paint
    FirstPaint,
    /// Time to first contentful paint
    FirstContentfulPaint,
    /// Time for the largest contentful paint
    LargestContentfulPaint {
        /// The identity of the element, if any.
        id: LCPCandidateID,
    },
    /// Time to interactive
    TimeToInteractive,
}

/// The reason why the pipeline id of an iframe is being updated.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, MallocSizeOf, PartialEq, Serialize)]
pub enum UpdatePipelineIdReason {
    /// The pipeline id is being updated due to a navigation.
    Navigation,
    /// The pipeline id is being updated due to a history traversal.
    Traversal,
    /// The pipeline id is being updated due to a history traversal that had to load the
    /// document again. The `<iframe>` gets a `load` event when that load finishes.
    Reload,
    /// The load that the `<iframe>` was asked to make a number for is not made. The pipeline
    /// id is that of the page the frame has.
    NotLoaded,
    /// `document.open()` in the frame has stopped the load of this page. The pipeline id is that
    /// of the page the frame has, whose `load` the `<iframe>` waits for again.
    StoppedByDocumentOpen(PipelineId),
}

/// The document that is left or closed, of which a frame is told.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct LeftPage {
    /// The browsing context of the page. After a navigation it shows the next page.
    pub browsing_context_id: BrowsingContextId,
    /// The pipeline of the document that is left or closed.
    pub pipeline_id: PipelineId,
}

/// The data of a `postMessage`, written as it is. The message is an event of its own, so it says
/// that it may be dropped alone (`note_lone_message`).
fn posted<T: Serialize, S: Serializer>(data: &T, serializer: S) -> Result<S::Ok, S::Error> {
    note_lone_message();
    data.serialize(serializer)
}

/// Messages sent to the `ScriptThread` event loop from the `Constellation`, `Paint`, and (for
/// now) `Layout`.
#[derive(Deserialize, IntoStaticStr, Serialize)]
pub enum ScriptThreadMessage {
    /// Whether no proxy is set, said again when that changes (XP12).
    SetConnectionIsDirect(bool),
    /// Fire an updatefound event on a service worker registration.
    ServiceWorkerUpdateFound {
        /// The identity of the service worker registration.
        registration_id: ServiceWorkerRegistrationId,
        /// The pipeline.
        pipeline_id: PipelineId,
    },
    /// Update the state of a service worker.
    UpdateServiceWorkerState {
        /// The identity of the service worker.
        worker_id: ServiceWorkerId,
        /// The new state of the service worker.
        state: ServiceWorkerState,
        /// The pipeline.
        pipeline_id: PipelineId,
        /// The `WebView` of the pipeline, to answer for a page that the thread has nothing of.
        webview_id: WebViewId,
        /// The origin of the worker: only a document of it takes the new state.
        origin: ImmutableOrigin,
    },
    /// Span a new `Pipeline` in this `ScriptThread` and start fetching the contents
    /// according to the provided `LoadData`. This will ultimately create a `Window`
    /// and all associated data structures such as `Layout` in the `ScriptThread`.
    SpawnPipeline(NewPipelineInfo),
    /// Takes the associated window proxy out of "delaying-load-events-mode",
    /// used if a scheduled navigated was refused by the embedder.
    /// <https://html.spec.whatwg.org/multipage/#delaying-load-events-mode>
    StopDelayingLoadEventsMode(PipelineId),
    /// Window resized.  Sends a DOM event eventually, but first we combine events.
    Resize(PipelineId, ViewportDetails, WindowSizeType),
    /// Inform the ScriptThread that some aspect of the WebViewState has changed.
    UpdateWebViewState(WebViewState),
    /// Notifies script that window has been resized but to not take immediate action.
    ResizeInactive(PipelineId, ViewportDetails),
    /// The part of this frame's viewport that the person can see, as the page that embeds the
    /// frame says, in the frame's own coordinates. Sent only to a frame whose parent runs in
    /// another script thread.
    SetVisiblePart(PipelineId, Option<Rect<f32, CSSPixel>>, bool),
    /// Window switched from fullscreen mode.
    ExitFullScreen(PipelineId),
    /// Notifies the script that the document associated with this pipeline should 'unload'.
    UnloadDocument(PipelineId),
    /// Scroll the page, which history loaded again, to where the one before was left.
    RestoreScrollPosition(PipelineId, f32, f32),
    /// Notifies the script that the page around the frame with this pipeline is left or closed.
    HidePage(PipelineId, LeftPage),
    /// Notifies the script that the browser has closed this tab. It comes before anything else
    /// that the pages of the tab are told about that.
    CloseTab(WebViewId),
    /// Notifies the script to fire `beforeunload` at the document with this pipeline, and at
    /// no other. Nothing waits for it.
    FireBeforeUnload(PipelineId),
    /// Notifies the script that a pipeline should be closed.
    ExitPipeline(WebViewId, PipelineId, DiscardBrowsingContext),
    /// The person sent a tab to another site: what this thread holds of the tab's browsing
    /// contexts is of no use from now on. The handles say `closed`, and no name finds them.
    SeverBrowsingContext(WebViewId),
    /// A browsing context of a tab of this script thread's browsing context group is gone:
    /// handles to it are no use.
    BrowsingContextClosed(WebViewId, BrowsingContextId),
    /// Notifies the script that the whole thread should be closed.
    ExitScriptThread,
    /// Sends a DOM event.
    SendInputEvent(WebViewId, PipelineId, ConstellationInputEvent),
    /// Request that the given pipeline refresh the cursor by doing a hit test at the most
    /// recently hovered cursor position and resetting the cursor. This happens after a
    /// display list update is rendered.
    RefreshCursor(PipelineId),
    /// Requests that the script thread immediately send the embedder the title and the icon of a
    /// pipeline.
    GetTitle(PipelineId),
    /// Notifies script thread of a change to one of its document's activity
    SetDocumentActivity(PipelineId, DocumentActivity),
    /// Set whether to use less resources by running timers at a heavily limited rate.
    SetThrottled(PipelineId, bool),
    /// Says whether the `WebView` of this pipeline is hidden, which is what the page's
    /// visibility state follows.
    SetWebViewHidden(PipelineId, bool),
    /// Whether the `WebView` of this pipeline is muted: the media backend of the process is
    /// told for the players of this page, those that it makes later too.
    SetMediaMuted(PipelineId, bool),
    /// The press of a mouse button that stands on this page is taken away: its release will
    /// not come (issue #2688).
    CancelPress(PipelineId),
    /// Notifies script thread that a url should be loaded in this iframe.
    /// PipelineId is for the parent, BrowsingContextId is for the nested browsing context
    NavigateIframe(
        PipelineId,
        BrowsingContextId,
        LoadData,
        NavigationHistoryBehavior,
        // Set when the frame asked from another event loop: the number to send back
        // (`IFrameLoadInfo::frame_request`). The `LoadData` then says nothing of the load.
        Option<u64>,
    ),
    /// Post a message to a given window.
    PostMessage {
        /// The target of the message.
        target: PipelineId,
        /// The webview associated with the source pipeline.
        source_webview: WebViewId,
        /// The ancestry of browsing context associated with the source,
        /// starting with the source itself.
        source_with_ancestry: Vec<BrowsingContextId>,
        /// The expected origin of the target.
        target_origin: Option<ImmutableOrigin>,
        /// The source origin of the message.
        /// <https://html.spec.whatwg.org/multipage/#dom-messageevent-origin>
        source_origin: ImmutableOrigin,
        /// The data to be posted.
        #[serde(serialize_with = "posted")]
        data: Box<StructuredSerializedData>,
    },
    /// Updates the current pipeline ID of a given iframe.
    /// First PipelineId is for the parent, second is the new PipelineId for the frame.
    UpdatePipelineId(
        PipelineId,
        BrowsingContextId,
        WebViewId,
        PipelineId,
        UpdatePipelineIdReason,
    ),
    /// Updates the history state and url of a given pipeline.
    /// The key names the entry that the document is on now.
    /// The last field is the state, for a document that cannot read it itself: one that history
    /// loaded again did not store it.
    UpdateHistoryState(
        PipelineId,
        Option<HistoryStateId>,
        Option<HistoryEntryKey>,
        ServoUrl,
        Option<RestoredHistoryState>,
    ),
    /// What is kept of the entries of a document that is loaded again, for it to keep.
    RestoreEntryScrolls(PipelineId, Vec<KeptEntryScroll>),
    /// Focus a `Document` as part of the focusing steps which focuses all parent `Document`s of a
    /// newly focused `<iframe>`. Note that this is not used for the `Document` and `Element` that
    /// is gaining focus as that is handled locally in the originating `ScriptThread`.
    FocusDocumentAsPartOfFocusingSteps(PipelineId, FocusSequenceNumber, Option<BrowsingContextId>),
    /// Unfocus a `Document` as part of the focusing steps which unfocuses all parent `Document`s of an
    /// `<iframe>` losing focus. This does not do anything for a top-level `Document`, which can never
    /// lose focus (apart from losing system focus, which is a separate concept).
    UnfocusDocumentAsPartOfFocusingSteps(PipelineId, FocusSequenceNumber),
    /// Focus a `Document` and run the focusing steps. This is used in two situations:
    /// - When calling the DOM `focus()` API on a remote `Window` as well as from
    ///   WebDriver. The difference between this and `FocusDocumentAsPartOfFocusingSteps` is that this
    ///   version actually does run the focusing steps and may result in blur and focus events firing
    ///   up the frame tree.
    /// - When doing sequential focus navigation into and out of frames.
    FocusDocument(PipelineId, RemoteFocusOperation),
    /// Passes a webdriver command to the script thread for execution
    WebDriverScriptCommand(PipelineId, WebDriverScriptCommand),
    /// Notifies script thread that all animations are done
    TickAllAnimations(Vec<WebViewId>),
    /// Notifies the script thread that a web font has finished loading.
    ///
    /// This is sent if either the web font loaded successfully, or to notify the script thread
    /// that it should try to resolve `document.fonts.ready` because the font was the last one
    /// loading.
    WebFontLoadFinished(PipelineId, WebFontLoadEvent),
    /// Notify a parent pipeline that one of its `<iframe>` children has finished loading,
    /// either by completing or by being aborted. When completing this causes the `load` event
    /// to be dispatched at the appropriate iframe element.
    IFrameLoadFinished {
        /// The frame that has been marked as loaded.
        target: BrowsingContextId,
        /// The pipeline that contains a frame loading the target pipeline.
        parent: PipelineId,
        /// The pipeline that has completed loading.
        child: PipelineId,
        /// Whether or not the load was finished by aborting.
        aborted: bool,
        /// Whether the document that loaded was the initial about:blank.
        initial_about_blank: bool,
    },
    /// Cause a `storage` event to be dispatched at the appropriate window.
    /// The strings are key, old value and new value.
    DispatchStorageEvent(
        PipelineId,
        WebStorageType,
        ServoUrl,
        Option<String>,
        Option<String>,
        Option<String>,
    ),
    /// Report an error from a CSS parser for the given pipeline
    #[cfg(feature = "devtools")]
    ReportCSSError(PipelineId, String, u32, u32, String),
    /// Reload the given page.
    Reload(PipelineId),
    /// Stop the given page.
    Stop(PipelineId),
    /// Notifies the script thread about a new recorded paint metric.
    PaintMetric(PipelineId, PaintMetricEvent),
    /// Notifies the media session about a user requested media session action.
    MediaSessionAction(PipelineId, MediaSessionActionType),
    /// Notifies script thread that WebGPU server has started
    #[cfg(feature = "webgpu")]
    SetWebGPUPort(GenericReceiver<WebGPUMsg>),
    /// `Paint` scrolled and is updating the scroll states of the nodes in the given
    /// pipeline via the Constellation.
    SetScrollStates(PipelineId, ScrollStateUpdate),
    /// The WebGL contexts with these numbers have lost their graphics device.
    LoseWebGLContexts(Vec<u64>),
    /// Evaluate the given JavaScript and return a result via a corresponding message
    /// to the Constellation.
    EvaluateJavaScript(WebViewId, PipelineId, JavaScriptEvaluationId, String),
    /// Write the page as a PDF, on sheets of this size, and answer with
    /// `ScriptToConstellationMessage::FinishSaveAsPdf`.
    SaveAsPdf(WebViewId, PipelineId, PdfRequestId, PaperSize),
    /// A new batch of keys for the image cache for the specific pipeline.
    SendImageKeysBatch(PipelineId, Vec<ImageKey>),
    /// Preferences were updated in the parent process.
    PreferencesUpdated(Vec<(String, PrefValue)>),
    /// Notify the `ScriptThread` that the Servo renderer is no longer waiting on
    /// asynchronous image uploads for the given `Pipeline`. These are mainly used
    /// by canvas to perform uploads while the display list is being built.
    NoLongerWaitingOnAsychronousImageUpdates(PipelineId),
    /// Forward a keyboard scroll operation from an `<iframe>` to a parent pipeline.
    ForwardKeyboardScroll(PipelineId, KeyboardScroll, bool),
    /// Request readiness for a screenshot from the given pipeline. The pipeline will
    /// respond when it is ready to take the screenshot or will not be able to take it
    /// in the future.
    RequestScreenshotReadiness(WebViewId, PipelineId),
    /// A response to a request to show an embedder user interface control.
    EmbedderControlResponse(EmbedderControlId, EmbedderControlResponse),
    /// Set the `UserContents` for the given `UserContentManagerId`. A `ScriptThread` can host many
    /// `WebView`s which share the same `UserContentManager`. Only documents loaded after
    /// the processing of this message will observe the new `UserContents` of the specified
    /// `UserContentManagerId`.
    SetUserContents(UserContentManagerId, UserContents),
    /// Release all data for the given `UserContentManagerId` from the `ScriptThread`'s
    /// `user_contents_for_manager_id` map.
    DestroyUserContentManager(UserContentManagerId),
    /// Update the pinch zoom details of a pipeline. Each `Window` stores a `VisualViewport` DOM
    /// instance that gets updated according to the changes from the `Compositor``.
    UpdatePinchZoomInfos(PipelineId, PinchZoomInfos),
    /// Activate or deactivate accessibility features for the given pipeline, assuming it represents
    /// a document.
    ///
    /// Why only one pipeline? In the Servo API, accessibility is activated on a per-webview basis,
    /// and webviews have a simple one-to-many mapping to pipelines that represent documents. But
    /// those pipelines run in script threads, which complicates things: the pipelines in a webview
    /// may be split across multiple script threads, and the pipelines in a script thread may belong
    /// to multiple webviews. So the simplest approach is to activate it for one pipeline at a time.
    SetAccessibilityActive(PipelineId, bool, Epoch),
    /// Forward the given [`accesskit::ActionRequest`] to the given pipeline.
    ForwardAccessibilityAction(PipelineId, ActionRequest),
    /// Force a garbage collection in this script thread.
    TriggerGarbageCollection,
    /// Drop what the script engine keeps of the scripts that it has read, in all of the process:
    /// the user clears the cache.
    ForgetReadScripts,
    /// So many bytes this thread may keep of the scripts that it has read, beside what all threads of
    /// the process share: the page in front is one of its pages. It comes again from time to time. 0
    /// takes the room back.
    SetRoomForReadScripts(u64),
    /// Inform the `ScriptThread` that the embedder has indicated that the network has gone
    /// online or offline.
    SetNetworkOnlineState(bool),
    /// Make the document of this pipeline forget what it was told about a permission, so that the
    /// next request for it asks the embedder again.
    ResetPermission(PipelineId, PermissionFeature),
}

impl fmt::Debug for ScriptThreadMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let variant_string: &'static str = self.into();
        write!(formatter, "ConstellationControlMsg::{variant_string}")
    }
}

/// Used to determine if a script has any pending asynchronous activity.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub enum DocumentState {
    /// The document has been loaded and is idle.
    Idle,
    /// The document is either loading or waiting on an event.
    Pending,
}

bitflags! {
    #[derive(Clone, Copy, Default, Debug, Deserialize, Eq, PartialEq, Serialize)]
    /// <https://w3c.github.io/pointerevents/#dom-mouseevent-buttons>
    pub struct MouseButtons: u16 {
        /// > 1 MUST indicate the primary button of the device (in general, the left
        /// > button or the only button on single-button devices, used to activate a user
        /// > interface control or select text).
        const Primary = 1;
        /// > 2 MUST indicate the secondary button (in general, the right button, often
        /// > used to display a context menu), if present.
        const Secondary = 2;
        /// > 4 MUST indicate the auxiliary button (in general, the middle button, often
        /// > combined with a mouse wheel).
        const Auxiliary = 4;
        /// The 'back' button:
        ///
        /// > Some pointing devices provide or simulate more buttons. To represent such
        /// > buttons, the value MUST be doubled for each successive button (in the binary
        /// > series 8, 16, 32, ... ).
        const Back = 8;
        /// The 'forward' button:
        ///
        /// > Some pointing devices provide or simulate more buttons. To represent such
        /// > buttons, the value MUST be doubled for each successive button (in the binary
        /// > series 8, 16, 32, ... ).
        const Forward = 16;
    }
}

impl MouseButtons {
    /// Returns whether exactly one button is pressed.
    pub fn exactly_one_button_pressed(&self) -> bool {
        // Exactly one button is pressed iff mouse_button_state is a power of 2
        !self.is_empty() && (self.bits() & (self.bits() - 1)) == 0
    }
}

malloc_size_of_is_0!(MouseButtons);

impl TryFrom<MouseButton> for MouseButtons {
    type Error = ();

    fn try_from(button: MouseButton) -> Result<Self, Self::Error> {
        match button {
            MouseButton::Primary => Ok(Self::Primary),
            MouseButton::Secondary => Ok(Self::Secondary),
            MouseButton::Auxiliary => Ok(Self::Auxiliary),
            MouseButton::Back => Ok(Self::Back),
            MouseButton::Forward => Ok(Self::Forward),
            MouseButton::None | MouseButton::Other(_) => Err(()),
        }
    }
}

/// Input events from the embedder that are sent via the `Constellation`` to the `ScriptThread`.
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct ConstellationInputEvent {
    /// The hit test result of this input event, if any.
    pub hit_test_result: Option<PaintHitTestResult>,
    /// The pressed mouse button state of the constellation when this input
    /// event was triggered.
    pub pressed_mouse_buttons: MouseButtons,
    /// The currently active keyboard modifiers.
    pub active_keyboard_modifiers: Modifiers,
    /// The [`InputEventAndId`] itself.
    pub event: InputEventAndId,
}

impl ConstellationInputEvent {
    /// Returns whether `pressed_mouse_buttons` includes the primary button
    pub fn primary_button_is_pressed(&self) -> bool {
        self.pressed_mouse_buttons.contains(MouseButtons::Primary)
    }

    /// Returns whether `pressed_mouse_buttons` includes the auxiliary (middle) button
    pub fn auxiliary_button_is_pressed(&self) -> bool {
        self.pressed_mouse_buttons.contains(MouseButtons::Auxiliary)
    }

    /// Returns whether this is a compatibility mouse event synthesized for a touch.
    pub fn is_compatibility_event_for_touch(&self) -> bool {
        match self.event.event {
            InputEvent::MouseMove(ref event) => event.is_compatibility_event_for_touch,
            InputEvent::MouseButton(ref event) => event.is_compatibility_event_for_touch,
            _ => false,
        }
    }
}

/// All of the information necessary to create a new [`ScriptThread`] for a new [`EventLoop`].
///
/// NB: *DO NOT* add any Senders or Receivers here! pcwalton will have to rewrite your code if you
/// do! Use IPC senders and receivers instead.
#[derive(Deserialize, Serialize)]
pub struct InitialScriptState {
    /// The id of the script event loop that this state will start. This is used to uniquely
    /// identify an event loop.
    pub id: ScriptEventLoopId,
    /// The sender to use to install the `Pipeline` namespace into this process (if necessary).
    pub namespace_request_sender: GenericSender<PipelineNamespaceRequest>,
    /// A channel with which messages can be sent to us (the script thread).
    pub constellation_to_script_sender: GenericSender<ScriptThreadMessage>,
    /// A port on which messages sent by the constellation to script can be received.
    pub constellation_to_script_receiver: GenericReceiver<ScriptThreadMessage>,
    /// A channel on which messages can be sent to the constellation from script.
    pub script_to_constellation_sender: ScriptToConstellationSender,
    /// A channel which allows script to send messages directly to the Embedder
    /// This will pump the embedder event loop.
    pub script_to_embedder_sender: ScriptToEmbedderChan,
    /// An IpcSender to the `SystemFontService` used to create a `SystemFontServiceProxy`.
    pub system_font_service: SystemFontServiceProxySender,
    /// A channel to the resource manager thread.
    pub resource_threads: ResourceThreads,
    /// A channel to the storage manager thread.
    pub storage_threads: StorageThreads,
    /// A channel to the bluetooth thread, only if `dom_bluetooth_enabled` was on when the script
    /// thread was started.
    #[cfg(feature = "bluetooth")]
    pub bluetooth_sender: Option<GenericSender<BluetoothRequest>>,
    /// A channel to the time profiler thread.
    pub time_profiler_sender: profile_traits::time::ProfilerChan,
    /// A channel to the memory profiler thread.
    pub memory_profiler_sender: mem::ProfilerChan,
    /// A channel to the developer tools, if applicable.
    #[cfg(feature = "devtools")]
    pub devtools_server_sender: Option<GenericCallback<ScriptToDevtoolsControlMsg>>,
    /// The ID of the pipeline namespace for this script thread.
    pub pipeline_namespace_id: PipelineNamespaceId,
    /// A channel to the WebGL thread used in this pipeline.
    #[cfg(feature = "webgl")]
    pub webgl_chan: Option<WebGLPipeline>,
    /// The XR device registry
    pub webxr_registry: Option<webxr_api::Registry>,
    /// Access to `Paint` across a process boundary.
    pub cross_process_paint_api: CrossProcessPaintApi,
    /// Application window's GL Context for Media player
    pub player_context: WindowGLContext,
    /// A list of URLs that can access privileged internal APIs.
    pub privileged_urls: Vec<ServoUrl>,
    /// Whether no proxy is set. It is all that a content process is told of the proxy
    /// configuration (rules XP11 and XP12 of `docs/design/proxy.md`).
    pub connection_is_direct: bool,
    /// A copy of constellation's `UserContentManagerId` to `UserContents` map.
    pub user_contents_for_manager_id: FxHashMap<UserContentManagerId, UserContents>,
    /// Whether or not the embedder has indicated that networking is online.
    pub online: bool,
    /// Whether the event loop's pages are those of private web views.
    pub is_private: bool,
}

/// Errors from executing a paint worklet
#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum PaintWorkletError {
    /// Execution timed out.
    Timeout,
    /// No such worklet.
    WorkletNotFound,
}

impl From<RecvTimeoutError> for PaintWorkletError {
    fn from(_: RecvTimeoutError) -> PaintWorkletError {
        PaintWorkletError::Timeout
    }
}

/// Execute paint code in the worklet thread pool.
pub trait Painter: SpeculativePainter {
    /// <https://drafts.css-houdini.org/css-paint-api/#draw-a-paint-image>
    fn draw_a_paint_image(
        &self,
        size: Size2D<f32, CSSPixel>,
        zoom: Scale<f32, CSSPixel, DevicePixel>,
        properties: Vec<(Atom, String)>,
        arguments: Vec<String>,
    ) -> Result<DrawAPaintImageResult, PaintWorkletError>;
}

impl fmt::Debug for dyn Painter {
    fn fmt(&self, fmt: &mut fmt::Formatter) -> fmt::Result {
        fmt.debug_tuple("Painter")
            .field(&format_args!(".."))
            .finish()
    }
}

/// The result of executing paint code: the image together with any image URLs that need to be loaded.
///
/// TODO: this should return a WR display list. <https://github.com/servo/servo/issues/17497>
#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct DrawAPaintImageResult {
    /// The image height
    pub width: u32,
    /// The image width
    pub height: u32,
    /// The image format
    pub format: PixelFormat,
    /// The image drawn, or None if an invalid paint image was drawn
    pub image_key: Option<ImageKey>,
    /// Drawing the image might have requested loading some image URLs.
    pub missing_image_urls: Vec<ServoUrl>,
}

/// What a page that runs in another script thread has said can be seen of a frame of this one.
/// It can only be read cut to the frame's viewport, see [`visible_part_within_viewport`].
#[derive(Default)]
pub struct ToldVisiblePart(Cell<Option<Rect<f32, CSSPixel>>>);

impl ToldVisiblePart {
    /// Note what the embedding page says. Returns whether it changed.
    pub fn set(&self, told: Option<Rect<f32, CSSPixel>>) -> bool {
        self.0.replace(told) != told
    }

    /// The part of a viewport of size `viewport` that can be seen. It is cut here, at the
    /// time of use, so that a resize that is still on its way does not cut off what the
    /// embedding page said for good.
    pub fn within(&self, viewport: Size2D<f32, CSSPixel>) -> Option<Rect<f32, CSSPixel>> {
        visible_part_within_viewport(self.0.get()?, viewport)
    }
}

/// The part of a frame's viewport, of size `viewport`, that the person can see, when the page
/// that embeds the frame runs in another script thread and says it is `told`. That page's
/// process is not trusted to stay within the frame: what is outside of the viewport is cut
/// off, and `None` is left of a part that is wholly outside. A part of no area, such as one
/// on the edge of the viewport, stays: edge to edge counts as in view.
pub fn visible_part_within_viewport(
    told: Rect<f32, CSSPixel>,
    viewport: Size2D<f32, CSSPixel>,
) -> Option<Rect<f32, CSSPixel>> {
    let viewport = Box2D::new(
        Point2D::zero(),
        Point2D::new(viewport.width, viewport.height),
    );
    let part = told.to_box2d().intersection_unchecked(&viewport);
    (!part.is_negative()).then(|| part.to_rect())
}

#[cfg(test)]
mod tests {
    use euclid::{Point2D, Rect, Size2D};
    use style_traits::CSSPixel;

    use super::{ToldVisiblePart, visible_part_within_viewport};

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect<f32, CSSPixel> {
        Rect::new(Point2D::new(x, y), Size2D::new(width, height))
    }

    #[test]
    fn what_is_told_is_kept_whole_and_read_cut_to_the_viewport() {
        let part = ToldVisiblePart::default();
        assert_eq!(part.within(Size2D::new(300., 150.)), None);
        assert!(part.set(Some(rect(-10., 0., 1000., 1000.))));
        assert!(!part.set(Some(rect(-10., 0., 1000., 1000.))));
        assert_eq!(
            part.within(Size2D::new(300., 150.)),
            Some(rect(0., 0., 300., 150.))
        );
        // The frame has grown since: nothing of what was told is lost.
        assert_eq!(
            part.within(Size2D::new(600., 400.)),
            Some(rect(0., 0., 600., 400.))
        );
        assert!(part.set(None));
        assert_eq!(part.within(Size2D::new(300., 150.)), None);
    }

    #[test]
    fn a_told_visible_part_stays_within_the_viewport() {
        let bound = |told| visible_part_within_viewport(told, Size2D::new(300., 150.));
        // Within the viewport.
        assert_eq!(
            bound(rect(10., 20., 30., 40.)),
            Some(rect(10., 20., 30., 40.))
        );
        // Larger than the viewport.
        assert_eq!(
            bound(rect(-50., -50., 1000., 1000.)),
            Some(rect(0., 0., 300., 150.))
        );
        // Partly outside, and with a negative origin.
        assert_eq!(
            bound(rect(200., 100., 300., 300.)),
            Some(rect(200., 100., 100., 50.))
        );
        assert_eq!(
            bound(rect(-10., -20., 30., 40.)),
            Some(rect(0., 0., 20., 20.))
        );
        // Wholly outside: below, to the right, above and to the left.
        assert_eq!(bound(rect(0., 151., 300., 10.)), None);
        assert_eq!(bound(rect(301., 0., 10., 150.)), None);
        assert_eq!(bound(rect(0., -20., 300., 10.)), None);
        assert_eq!(bound(rect(-20., 0., 10., 150.)), None);
        // No area, on the edge.
        assert_eq!(
            bound(rect(0., 150., 300., 0.)),
            Some(rect(0., 150., 300., 0.))
        );
        assert_eq!(
            bound(rect(300., 150., 0., 0.)),
            Some(rect(300., 150., 0., 0.))
        );
    }
}
