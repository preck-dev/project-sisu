/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use embedder_traits::{
    EmbedderControlId, InputEventId, InputEventOutcome, JSValue, JavaScriptEvaluationError,
    JavaScriptEvaluationId, MediaSessionEvent, NewWebViewDetails, PdfError, PdfRequestId,
    TraversalId,
};
use servo_base::generic_channel::{GenericSender, GenericSharedMemory};
use servo_base::id::{PipelineId, WebViewId};
use servo_constellation_traits::NavigationRequestNumber;
use servo_url::{ImmutableOrigin, ServoUrl};

/// Messages sent from the `Constellation` to the embedder.
pub enum ConstellationToEmbedderMsg {
    /// Informs the embedder that the constellation has completed shutdown.
    /// Required because the constellation can have pending calls to make
    /// (e.g. SetFrameTree) at the time that we send it an ExitMsg.
    ShutdownComplete,
    /// A history traversal operation completed.
    HistoryTraversalComplete(WebViewId, TraversalId),
    /// Notifies the embedder about media session events
    /// (i.e. when there is metadata for the active media session, playback state changes...).
    MediaSessionEvent(WebViewId, MediaSessionEvent),
    /// A pipeline panicked. First string is the reason, second one is the backtrace.
    Panic(WebViewId, String, Option<String>),
    /// Inform the embedding layer that a particular `InputEvent` was handled by Servo
    /// and the embedder can continue processing it, if necessary.
    InputEventsHandled(WebViewId, Vec<InputEventOutcome>),
    /// A `WebView` was destroyed.
    WebViewClosed(WebViewId),
    /// The page that was asked for itself as a PDF has answered, or has gone.
    FinishSaveAsPdf(PdfRequestId, Result<GenericSharedMemory, PdfError>),
    /// Inform the embedding layer that a JavaScript evaluation has
    /// finished with the given result.
    FinishJavaScriptEvaluation(
        JavaScriptEvaluationId,
        Result<JSValue, JavaScriptEvaluationError>,
    ),
    /// The user's last click or key press, if it counts for the page of this control.
    ActivationReaching(EmbedderControlId, Option<InputEventId>),
    /// Whether or not to allow script to open a new tab/browser
    /// With the user's last click or key press, if it counts for the page that asks, and the
    /// origin of that page.
    AllowOpeningWebView(
        WebViewId,
        Option<InputEventId>,
        Option<ImmutableOrigin>,
        GenericSender<Option<NewWebViewDetails>>,
    ),
    /// Whether or not to allow a pipeline to load a url. The flag says whether the pipeline is
    /// the top-level document of the webview (and not one of its inner frames).
    AllowNavigationRequest(
        WebViewId,
        PipelineId,
        NavigationRequestNumber,
        ServoUrl,
        bool,
    ),
    /// The history state has changed.
    HistoryChanged(WebViewId, Vec<ServoUrl>, usize),
    /// The address of the page that a `WebView` waits for at the top level, or `None` once it
    /// waits for none.
    PendingLoadChanged(WebViewId, Option<ServoUrl>),
    /// A pipeline exited, whether cleanly or because its content process died.
    PipelineExited(PipelineId),
}
