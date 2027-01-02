/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The interface to the `Constellation`, which prevents other crates from depending directly on
//! the `constellation` crate itself. In addition to all messages to the `Constellation`, this
//! crate is responsible for defining types that cross the process boundary from the
//! embedding/rendering layer all the way to script, thus it should have very minimal dependencies
//! on other parts of Servo.

mod from_script_message;
mod port_completions;
mod sharedworker;
mod structured_data;

use std::collections::VecDeque;
use std::fmt;

use accesskit::ActionRequest;
use embedder_traits::user_contents::{
    UserContentManagerId, UserScript, UserScriptId, UserStyleSheet, UserStyleSheetId,
};
use embedder_traits::{
    EmbedderControlId, EmbedderControlResponse, InputEventAndId, InputEventId,
    JavaScriptEvaluationId, MediaSessionActionType, NewWebViewDetails, PaintHitTestResult,
    PaperSize, PdfRequestId, PermissionFeature, Theme, TraversalId, UrlRequest, ViewportDetails,
    WebDriverCommandMsg,
};
pub use from_script_message::*;
use malloc_size_of_derive::MallocSizeOf;
use paint_api::PinchZoomInfos;
use paint_api::display_list::PaintTimingInfo;
pub use port_completions::*;
use profile_traits::mem::{MemoryReportResult, ReportsChan};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_base::generic_channel::{self, GenericCallback, RoutedReceiver};
use servo_base::id::{
    ContainerTimingID, LCPCandidateID, MessagePortId, PipelineId, ScriptEventLoopId, WebViewId,
};
use servo_canvas_traits::webgl::GenericSender;
use servo_config::prefs::PrefValue;
use servo_url::{ImmutableOrigin, ServoUrl};
pub use sharedworker::*;
pub use structured_data::*;
use strum::IntoStaticStr;
use webrender_api::units::LayoutVector2D;
use webrender_api::{ExternalScrollId, ImageKey};

/// Which of its requests to navigate the embedder answers. A page can ask again while the answer
/// to its earlier request is still to come.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NavigationRequestNumber(pub u64);

/// Messages to the Constellation from the embedding layer, whether from `ServoRenderer` or
/// from `libservo` itself.
#[derive(IntoStaticStr)]
pub enum EmbedderToConstellationMessage {
    /// Exit the constellation.
    Exit,
    /// Whether to allow script to navigate.
    AllowNavigationResponse(PipelineId, NavigationRequestNumber, bool),
    /// Request to load a page, with optionally additional data in [`URLRequest`].
    LoadUrl(WebViewId, UrlRequest),
    /// Request to traverse the joint session history of the provided browsing context.
    TraverseHistory(SessionHistoryTraversalRequest),
    /// Inform the Constellation that a `WebView`'s [`ViewportDetails`] have changed.
    ChangeViewportDetails(WebViewId, ViewportDetails, WindowSizeType),
    /// Inform the constellation of a theme change.
    ThemeChange(WebViewId, Theme),
    /// Requests that the constellation instruct script/layout to try to layout again and tick
    /// animations.
    TickAnimation(Vec<WebViewId>),
    /// Notify the `ScriptThread` that the Servo renderer is no longer waiting on
    /// asynchronous image uploads for the given `Pipeline`. These are mainly used
    /// by canvas to perform uploads while the display list is being built.
    NoLongerWaitingOnAsynchronousImageUpdates(Vec<PipelineId>),
    /// Dispatch a webdriver command
    WebDriverCommand(WebDriverCommandMsg),
    /// Reload a WebView.
    Reload(WebViewId),
    /// Stop the load in a WebView.
    Stop(WebViewId),
    /// A log entry, with the top-level browsing context id and thread name
    LogEntry(Option<ScriptEventLoopId>, Option<String>, LogEntry),
    /// Create a new top level browsing context.
    NewWebView(ServoUrl, NewWebViewDetails),
    /// Close a top level browsing context.
    CloseWebView(WebViewId),
    /// Set whether the sound of a WebView is muted.
    SetWebViewMuted(WebViewId, bool),
    /// Set whether a WebView has system focus. This corresponds to the [HTML
    /// specification's] concept of "system focus" and is distinct from the browsing
    /// context or element that has focus within the WebView.
    SetWebViewHasSystemFocus(WebViewId, bool),
    /// Forward an input event to an appropriate ScriptTask.
    ForwardInputEvent(WebViewId, InputEventAndId, Option<PaintHitTestResult>),
    /// Request that the given pipeline refresh the cursor by doing a hit test at the most
    /// recently hovered cursor position and resetting the cursor. This happens after a
    /// display list update is rendered.
    RefreshCursor(PipelineId),
    /// The memory reporter of the constellation is asked for what it holds.
    CollectMemoryReport(ReportsChan),
    /// Request to exit from fullscreen mode
    ExitFullScreen(WebViewId),
    /// Media session action.
    MediaSessionAction(MediaSessionActionType),
    /// Notify the Constellation that a WebView has been hidden. Hidden `WebView`s are throttled,
    /// which means they use less resources, by stopping animations and running timers at a
    /// heavily limited rate.
    SetWebViewHidden(WebViewId, bool),
    /// The Servo renderer scrolled and is updating the scroll states of the nodes in the
    /// given pipeline via the constellation.
    SetScrollStates(PipelineId, ScrollStateUpdate),
    /// The person took (`true`) or let go the thumb of the scroll bar of the page that is in
    /// this pipeline.
    SetScrollBarHeld(PipelineId, bool),
    /// Notify the constellation that a particular paint metric event has happened for the given pipeline.
    PaintMetric(PipelineId, PaintMetricEvent),
    /// These WebGL contexts, each with the `WebView` of its page, have lost their graphics
    /// device.
    WebGLContextsLost(Vec<(WebViewId, u64)>),
    /// Evaluate a JavaScript string in the context of a `WebView`. When execution is complete or an
    /// error is encountered, a correpsonding message will be sent to the embedding layer.
    EvaluateJavaScript(WebViewId, JavaScriptEvaluationId, String),
    /// Ask the page of a `WebView` for itself as a PDF, on sheets of this size.
    SaveAsPdf(WebViewId, PdfRequestId, PaperSize),
    /// Create a memory report and return it via the [`GenericCallback`]
    CreateMemoryReport(GenericCallback<MemoryReportResult>),
    /// Sends the generated image key to the image cache associated with this pipeline.
    SendImageKeysForPipeline(PipelineId, Vec<ImageKey>),
    /// A set of preferences were updated with the given new values.
    PreferencesUpdated(Vec<(&'static str, PrefValue)>),
    /// Whether no proxy is set, said again when the preferences for it change (XP12).
    SetConnectionIsDirect(bool),
    /// Request preparation for a screenshot of the given WebView. The Constellation will
    /// send a message to the Embedder when the screenshot is ready to be taken.
    RequestScreenshotReadiness(WebViewId),
    /// Asks whether the user's last click or key press counts for the page that wants to show
    /// this control. Answered with `ConstellationToEmbedderMsg::ActivationReaching`.
    ActivationReaching(EmbedderControlId),
    /// A response to a request to show an embedder user interface control.
    /// The number is there when the answer is a choice that the user made just now.
    EmbedderControlResponse(
        EmbedderControlId,
        EmbedderControlResponse,
        Option<InputEventId>,
    ),
    /// An action to perform on the given `UserContentManagerId`.
    UserContentManagerAction(UserContentManagerId, UserContentManagerAction),
    /// Update pinch zoom details stored in the top level window
    UpdatePinchZoomInfos(PipelineId, PinchZoomInfos),
    /// Activate or deactivate accessibility features for the given `WebView`.
    SetAccessibilityActive(WebViewId, bool),
    /// Forward an incoming [`accesskit::ActionRequest`] to the correct pipeline.
    ForwardAccessibilityAction(ActionRequest, Option<InputEventId>),
    /// Clears the session history for the `WebView` with the given `WebViewId`, leaving
    /// the `WebView` with only the current URL in its session history.
    ClearSessionHistory(WebViewId),
    /// Drop what the script engine keeps of the scripts that it has read, in every process.
    ForgetReadScripts,
    /// Inform the `Constellation` that the embedder has changed the network
    /// online state.
    SetNetworkOnlineState(bool),
    /// Stores the http cache to disk and sends a message back when it is done.
    StoreCacheToDisk(GenericSender<()>),
    /// Make every document of the `WebView` that is fully active forget what it was told about a
    /// permission, so that the next request for it asks the embedder again.
    ResetPermission(WebViewId, PermissionFeature),
}

pub enum UserContentManagerAction {
    AddUserScript(UserScript),
    DestroyUserContentManager,
    RemoveUserScript(UserScriptId),
    AddUserStyleSheet(UserStyleSheet),
    RemoveUserStyleSheet(UserStyleSheetId),
}

/// A description of a paint metric that is sent from the Servo renderer to the
/// constellation and then forwarded to the script thread.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum PaintMetricEvent {
    FirstPaint(PaintTimingInfo, bool /* first_reflow */),
    FirstContentfulPaint(PaintTimingInfo, bool /* first_reflow */),
    LargestContentfulPaint(PaintTimingInfo, LCPCandidateID),
    /// The Container Timing updates presented in a single composited frame. Script holds
    /// the records these IDs refer to; all paint contributes is the frame's paint time.
    /// <https://wicg.github.io/container-timing/>
    ContainerTiming(CrossProcessInstant, Vec<ContainerTimingID>),
}

impl fmt::Debug for EmbedderToConstellationMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let variant_string: &'static str = self.into();
        write!(formatter, "ConstellationMsg::{variant_string}")
    }
}

/// A log entry reported to the constellation
/// We don't report all log entries, just serious ones.
/// We need a separate type for this because `LogLevel` isn't serializable.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum LogEntry {
    /// Panic, with a reason and backtrace
    Panic(String, String),
    /// Error, with a reason
    Error(String),
    /// warning, with a reason
    Warn(String),
}

/// The type of window size change.
#[derive(Clone, Copy, Debug, Deserialize, Eq, MallocSizeOf, PartialEq, Serialize)]
pub enum WindowSizeType {
    /// Initial load.
    Initial,
    /// Window resize.
    Resize,
}

/// The direction of a history traversal
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum TraversalDirection {
    /// Travel forward the given number of documents.
    Forward(usize),
    /// Travel backward the given number of documents.
    Back(usize),
}

/// The source of a [`HistoryTraversalRequest`].
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum HistoryTraversalSource {
    /// The traversal was triggered from the embedder, which means it is expecting
    /// a notification when the request has completed.
    Embedder,
    /// The traversal was triggered from the script event loop.
    Script,
}

/// A history traversal request.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SessionHistoryTraversalRequest {
    /// An identifier that uniquely identifies this [`HistoryTraversalRequest`].
    pub id: TraversalId,
    /// The `WebView` that should be traversed.
    pub webview_id: WebViewId,
    /// The direction and number of steps that should be traversed.
    pub direction: TraversalDirection,
    /// The [`HistoryTraversalSource`] of this [`HistoryTraversalRequest`].
    pub source: HistoryTraversalSource,
}

impl SessionHistoryTraversalRequest {
    /// Create a new [`HistoryTraversalRequest`] either due to an embedder API call
    /// or a script-initiated history traversal.
    pub fn new(
        webview_id: WebViewId,
        direction: TraversalDirection,
        source: HistoryTraversalSource,
    ) -> Self {
        Self {
            id: TraversalId::new(),
            webview_id,
            direction,
            source,
        }
    }
}

/// A task on the <https://html.spec.whatwg.org/multipage/#port-message-queue>
#[derive(Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct PortMessageTask {
    /// The origin of this task.
    pub origin: ImmutableOrigin,
    /// A data-holder for serialized data and transferred objects.
    #[serde(serialize_with = "serialize_port_data")]
    pub data: StructuredSerializedData,
}

/// Says that this is a message of a port, to the queue that may hold it for a content process.
fn serialize_port_data<S: serde::Serializer>(
    data: &StructuredSerializedData,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    servo_base::generic_channel::note_port_message();
    data.serialize(serializer)
}

/// The information needed by a global to process the transfer of a port.
#[derive(Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct PortTransferInfo {
    /// <https://html.spec.whatwg.org/multipage/#port-message-queue>
    pub port_message_queue: VecDeque<PortMessageTask>,
    /// A boolean indicating whether the port has been disentangled while in transfer,
    /// if so, the disentanglement should be completed along with the transfer.
    /// <https://html.spec.whatwg.org/multipage/#disentangle>
    pub disentangled: bool,
}

/// Messages for communication between the constellation and a global managing ports.
#[derive(Debug, Deserialize, Serialize)]
#[expect(clippy::large_enum_variant)]
pub enum MessagePortMsg {
    /// Complete the transfer for a batch of ports.
    CompleteTransfer(FxHashMap<MessagePortId, PortTransferInfo>),
    /// Complete the transfer of a single port,
    /// whose transfer was pending because it had been requested
    /// while a previous failed transfer was being rolled-back.
    CompletePendingTransfer(MessagePortId, PortTransferInfo),
    /// The global's request to complete the transfer of this port gets no completion: the port
    /// was sent on before there was anything to send.
    CompletionDropped(MessagePortId),
    /// <https://html.spec.whatwg.org/multipage/#disentangle>
    CompleteDisentanglement(MessagePortId),
    /// Handle a new port-message-task.
    NewTask(MessagePortId, PortMessageTask),
}

/// A data structure which contains information for the pipeline after a scroll happens in the
/// embedder-side `WebView`.
#[derive(Debug, Deserialize, Serialize)]
pub struct ScrollStateUpdate {
    /// The [`ExternalScrollId`] of the node that that was scrolled.
    pub scrolled_node: ExternalScrollId,
    /// The offset of the scrolled node, and of no other: a report arrives later than it was
    /// made, and would put back a node that script has moved in between.
    pub offsets: FxHashMap<ExternalScrollId, LayoutVector2D>,
    /// Whether the node is still on its way, so that its scroll has not ended yet.
    pub unfinished: bool,
    /// Whether this answers a script that stopped a glide of the node. What was reported
    /// of the node before this answer is older than what the script did.
    pub stopped: bool,
    /// The number of the last glide of the node that painting had heard of when this was
    /// made, if the node was on its way since; else zero.
    pub glide: u32,
    /// Whether this only says that the node stands: nothing scrolled, so no event is due.
    pub answer_only: bool,
}

/// The channel on which service worker managers speak to the constellation. With several
/// processes, a manager waits while the constellation is behind (#719). `None` if the channel,
/// or the thread that reads it, cannot be made.
pub fn service_worker_manager_channel(
    several_processes: bool,
) -> Option<(
    GenericSender<ServiceWorkerManagerMsg>,
    RoutedReceiver<ServiceWorkerManagerMsg>,
)> {
    let (sender, receiver) = generic_channel::channel()?;
    let receiver = embedder_traits::route_for_processes(receiver, several_processes)?;
    Some((sender, receiver))
}
