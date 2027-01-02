// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! **The inventory (issue #1402): every message that a content process can send**, channel by
//! channel, each with its check or with the open row of section 6 of
//! `docs/design/process-broker.md`. The numbers are those of that page.
//!
//! **A new variant does not compile here until someone has said where it stands:** each list is
//! also a `match` without a wildcard arm. A new *channel* is not caught by that; whoever gives a
//! content process one adds its list here (`InitialScriptState` is where to look).
//!
//! Not lists here:
//!
//! - `ConstellationCanvasMsg` (the constellation's own) and `GLPlayerMsg` (check 35): no content
//!   process holds the channel. Answers that a content process writes into a sender that the first
//!   process sent it are values and not messages of a channel (F40).
//! - `preck_process`'s `FromChild`, from a content process to the launcher while it starts: the
//!   type is the crate's own, and the launcher (`wait_for_step`) refuses what is out of turn.
//! - On Windows, the control pipe over which a child asks the first process for channels and hands
//!   it handles: requests of the `ipc-channel` fork itself, not a type of this repository
//!   (`docs/decisions/0004-windows-transport.md`).
//! - `opaque_body`, the handle to the body of an opaque answer: it comes with a kept answer, and the
//!   mark that asks for one is always cleared (F43, section 6.0a).

/// Where one message stands. The texts are for the reader of the lists; the tests read the rows.
#[allow(dead_code)]
#[derive(Debug)]
enum Stands {
    /// The first process looks at it: the numbers of the checks, or the list that does.
    Checked(&'static str),
    /// A content process may not send it, whatever it names: the check that says so.
    Refused(&'static str),
    /// Checked, and something is left: the checks, and the open rows.
    Partly(&'static str, &'static str),
    /// No check looks at it: the open rows.
    Open(&'static str),
    /// It goes over a channel that belongs to one request of the sender, and names nothing.
    Own(&'static str),
    /// Another process reads it, not the first.
    NotToTheFirstProcess(&'static str),
}

use Stands::{Checked, NotToTheFirstProcess, Open, Own, Partly, Refused};
use servo_base::id::PipelineNamespaceRequest;

/// One list: `ROWS`, and a function that does not compile if a variant is missing from it.
macro_rules! inventory {
    (
        $module:ident: $($part:ident)::+;
        $($stands:expr => [$($(#[$attribute:meta])* $variant:ident),+],)+
    ) => {
        mod $module {
            use $($part)::+ as Message;

            use super::*;

            #[allow(dead_code)]
            fn every_variant_is_listed(message: &Message) {
                match message {
                    $($($(#[$attribute])* Message::$variant { .. } => {},)+)+
                }
            }

            pub(super) const ROWS: &[(&str, Stands)] = &[
                $($($(#[$attribute])* (stringify!($variant), $stands),)+)+
            ];
        }
    };
}

// The embedder: `EmbedderMsg`.
inventory! {
    embedder: embedder_traits::EmbedderMsg;
    Checked("26") => [Status, ChangePageTitle, SetCursor, GetWindowRect, GetScreenMetrics, RegisterCursor, ClearCursors, UnusedMiddlePress, StopGeolocationWatch, ShowConsoleApiMessage, HideEmbedderControl, InputEventsHandled, AllowUnload, #[cfg(feature = "gamepad")] PlayGamepadHapticEffect, #[cfg(feature = "gamepad")] StopGamepadHapticEffect],
    Partly("26", "F29") => [MoveTo, ResizeTo, ShowSimpleDialog, AllowProtocolHandlerRequest, NotifyFullscreenStateChanged, ShowEmbedderControl],
    Checked("26, and an act of the person") => [MiddleClickedLink],
    Checked("26, 28") => [ClearClipboard, SetClipboardText, SetClipboardImage],
    Checked("26, 5, 11") => [GetClipboardText],
    Checked("26, 15") => [SetFavicon],
    Partly("11, 26", "F28") => [RequestPermission],
    Partly("26, 29", "F28") => [RequestGeolocationPosition, StartGeolocationWatch, ShowNotification],
    Partly("26", "F30") => [AccessibilityTreeUpdate],
    Refused("27") => [ClipboardReadRefused, NotifyLoadStatusChanged, NotifyNewDocument, GetSelectedBluetoothDevice, OnDevtoolsStarted, RequestDevtoolsConnection, TakenByTheWindow],
}

// The constellation: `ScriptToConstellationMessage`.
inventory! {
    constellation: servo_constellation_traits::ScriptToConstellationMessage;
    Checked("10, 65") => [ConnectSharedWorker],
    Checked("13, 14") => [ServiceWorkerStateUpdateDone, TitleChanged],
    Checked("13, 14, 44") => [MediaSessionEvent],
    Partly("13, 62", "F21") => [ServiceWorkerAlgorithm],
    Checked("13, 64, 65") => [CompleteMessagePortTransfer, NewMessagePort],
    Checked("13, 64") => [NewMessagePortRouter, RemoveMessagePortRouter],
    Checked("13, 64, 65, the router that was sent the port") => [MessagePortTransferResult],
    Checked("13, 65") => [RerouteMessagePort, MessagePortShipped, EntanglePorts, DisentanglePorts],
    Checked("13, the process that registered the worker") => [RegisterWorkerAnimationFrameProvider, UnregisterWorkerAnimationFrameProvider, ChangeWorkerAnimationFrameProviderState],
    Checked("13, 15, 64") => [NewBroadcastChannelRouter, RemoveBroadcastChannelRouter, NewBroadcastChannelNameInRouter, RemoveBroadcastChannelNameInRouter, ScheduleBroadcast],
    Checked("13, 15") => [BroadcastStorageEvent, NavigatedToFragment, PushHistoryState, ReplaceHistoryState, SetDocumentOriginDetails],
    Checked("13, 16") => [SetFinalUrl],
    Checked("13, 61") => [FinishJavaScriptEvaluation],
    Checked("13, 71") => [FinishSaveAsPdf],
    Checked("2, 13, 69") => [NewClientStorageConnection],
    Checked("13") => [RegisterInterest, UnregisterInterest, ChangeRunningAnimationsState, LoadFinished, AbortLoadUrl, StopNavigationForDocumentOpen, Stopped, JointSessionHistoryLength, ActivateDocument, TopLevelHeadParsed, PostRedirectedToGet, ResendForm, DiscardDocument, DiscardLeftPage, LeftScrolledAt, KeepEntryScroll, FireBeforeUnloadInFrames, PipelineExited, ReportMemory, RespondToScreenshotReadinessRequest, TriggerGarbageCollection, AcquireWakeLock, ReleaseWakeLock, AddTupleToUpgradeInsecureNavigationsSet, SetDocumentTreeChildren],
    Checked("13, 33") => [CreateCanvasPaintThread],
    Partly("13", "F35") => [#[cfg(feature = "webgpu")] RequestAdapter, #[cfg(feature = "webgpu")] GetWebGPUChan],
    Checked("13, 17") => [FocusAncestorBrowsingContextsForFocusingSteps, GetTopForBrowsingContext, GetBrowsingContextInfo, GetChildBrowsingContextCount, GetChildBrowsingContextId, GetDocumentOrigin, IsCurrentlyFullyActive, GetDocumentOriginDetails, RemoveIFrame, SetFrameTargetSnapshotParams, IFrameSizes, DiscardTopLevelBrowsingContext],
    Checked("13, 17, 41") => [IFrameVisibleParts],
    Checked("13, 17, 44") => [FocusRemoteBrowsingContext, ForwardKeyboardScroll],
    Checked("13, 14, 44") => [LoadUrl],
    Checked("13, 14, 17") => [ScriptLoadedURLInIFrame],
    Checked("13, 14") => [ScriptNewIFrame],
    Checked("13, 14, 44") => [CreateAuxiliaryWebView, TraverseHistory],
    Checked("13, 14, 15, 17, 65") => [PostMessage],
    Checked("13, 14, 15, 65") => [ForwardDOMMessage],
    Checked("14") => [LogEntry],
}

// A service worker's manager to the constellation.
inventory! {
    service_worker_manager: servo_constellation_traits::ServiceWorkerManagerMsg;
    Checked("the manager's own gate, #1307") => [UpdateWorkerState, UpdateFound],
}

// What a worker's manager sends to a page's process, over a channel that the page made.
inventory! {
    shared_worker_client: servo_constellation_traits::SharedWorkerClientMessage;
    NotToTheFirstProcess("a page's process reads it") => [Connected, Error, CspViolations],
}

inventory! {
    service_worker_result: servo_constellation_traits::ServiceWorkerAlgorithmResult;
    NotToTheFirstProcess("a page's process reads it") => [Job, MatchServiceWorkerRegistration, MessageFromWorker],
}

// The network: `CoreResourceMsg`, and what goes over the channels that a request brings.

inventory! {
    network: net_traits::CoreResourceMsg;
    Checked("4, 7, 8, 12, 19, 23, 40, 42, 43, 45 to 47, 52, 67") => [Fetch, FetchRedirect],
    Checked("1") => [SetCookieForUrl, SetCookiesForUrl, GetCookieStringForUrl, GetCookiesForUrl],
    Checked("1, 20") => [SetCookieForUrlAsync, GetCookieDataForUrlAsync, GetAllCookieDataForUrlAsync],
    Partly("1, 20", "F27") => [NewCookieListener],
    Checked("20") => [RemoveCookieListener],
    Checked("19") => [Cancel, SetResponseBackpressure, TotalSizeOfInFlightKeepAliveRecords],
    Checked("76; where it may send is the network's to say") => [OpenDatagrams],
    Checked("21") => [GetHistoryState, RemoveHistoryStates],
    Partly("21", "F27") => [SetHistoryState],
    Checked("9") => [NetworkMediator],
    Checked("the file manager, below") => [ToFileManager],
    Checked("24") => [RevokeTokenForFile, RefreshTokenForFile],
    Refused("6") => [ForgetPreloadsOfPage, EndPrivateSession, RetirePrivateSession, EmbedderGetCookiesForUrl, EmbedderSetCookieForUrl, EmbedderClearCookies, EmbedderClearSessionCookies, DeleteCookiesForSites, DeleteCookies, DeleteSessionCookies, DeleteCookie, ListCookies, GetCacheEntries, ClearCache, Exit, CollectMemoryReport, StoreCacheToDisk, FileManagerForProcess, ProcessFilesEnded],
}

inventory! {
    file_manager: net_traits::filemanager_thread::FileManagerThreadMsg;
    Checked("25") => [SelectFiles],
    Checked("23; which page made a blob is not asked (F25, accepted), only below which site (#2390)") => [ReadFile, PromoteMemory, AddSlicedURLEntry, DecRef, SetBlobURLPolicy, ActivateBlobURL, RevokeBlobURL],
    Checked("24; F25, accepted") => [GetTokenForFile],
    Refused("24") => [RevokeTokenForFile],
    Refused("23") => [PartitionsOfBlob],
}

inventory! {
    web_socket: net_traits::WebSocketDomAction;
    Own("to the process's own WebSocket, whose Fetch was checked") => [Abort, SendMessage, Close],
}

inventory! {
    datagrams: net_traits::DatagramAction;
    Own("to the process's own datagram socket, whose page was checked") => [Send, Close],
}

inventory! {
    request_body: net_traits::request::BodyChunkResponse;
    Own("the body of the process's own request, whose Fetch was checked") => [Chunk, Done, Error],
}

// Storage.

inventory! {
    web_storage: storage_traits::webstorage_thread::WebStorageThreadMsg;
    Checked("2") => [Length, Key, Keys, GetItem, SetItem, RemoveItem, Clear],
    Checked("22") => [Clone],
    Refused("6") => [ListOrigins, ClearDataForSites, Exit, EndPrivateSession, CollectMemoryReport],
}

inventory! {
    indexed_db: storage_traits::indexeddb::IndexedDBThreadMsg;
    Checked("the sync operations, below") => [Sync],
    Checked("2") => [Async, AsyncSchemaOperation, EngineTxnBatchComplete],
    Refused("6") => [EndPrivateSession, CollectMemoryReport, ClearDataForSites, MakeRoom],
}

inventory! {
    indexed_db_sync: storage_traits::indexeddb::SyncOperation;
    Checked("2, 3") => [OpenDatabase, DeleteDatabase],
    Refused("6") => [Exit],
    Checked("2") => [GetDatabases, UpgradeVersion, GetObjectStore, Commit, Abort, UpgradeTransactionFinished, RequestHandled, CreateTransaction, TxnMaybeCommit, TransactionFinished, CloseDatabase, Version, AbortPendingUpgrades, NotifyEndOfVersionChange],
}

inventory! {
    client_storage: storage_traits::client_storage::ClientStorageThreadMessage;
    Checked("2, 30") => [ObtainBottleMap],
    Checked("3") => [CreateDatabase, DeleteDatabase],
    Refused("6") => [EndPrivateSession, NewConnection, Exit, DatabaseOrigins, DeleteDatabasesOfSites, SitesInTabs],
}

// On a connection to client storage.
inventory! {
    storage_connection: storage_traits::client_storage::connection::ToBackend;
    Checked("69") => [Request, Close],
}

inventory! {
    storage_manager: storage_traits::client_storage::connection::StorageManagerRequest;
    Checked("2, 69") => [Persisted, Persist, Estimate],
}

inventory! {
    cache_storage: storage_traits::cache_storage::CacheStorageThreadMessage;
    Checked("2, 3") => [HasCache, DeleteCache],
    Checked("2") => [CacheNames],
    Refused("2") => [OpenCache, CachesForMatch],
    Refused("6") => [Exit, EndPrivateSession],
}

// On the handle to a cache, which no content process is given.
inventory! {
    cache_handle: storage_traits::cache_storage::CacheOperation;
    Open("F43") => [Match, AddAll, Keys, Put, Delete],
}

// Painting.

inventory! {
    painting: paint_api::PaintMessage;
    Refused("18") => [ChangeRunningAnimationsState, SetFrameTreeForWebView, SetThrottled, NewWebRenderFrameReady, CollectMemoryReport, ScreenshotReadinessReponse, GenerateFontKeys, AddSystemFont, DisplayListReceived, FontsOfEndedProcess, TakenByPainting],
    Checked("18, 44, 59") => [SendDisplayList],
    Checked("18, 44") => [SendInitialTransaction, ScrollNodeToOffset, ScrollNodeByKey, SmoothScrollNode, StopScrollGlide, ScrollViewportByKey, GenerateFrame],
    Checked("18") => [PipelineExited, UpdateEpoch, UpdateProperties, GenerateImageKey, GenerateImageKeysForPipeline, UpdateImages, DelayNewFrameForCanvas, AddFont, AddFontInstance, RemoveFonts, Viewport],
}

// Fonts.

inventory! {
    fonts: fonts_traits::SystemFontServiceMessage;
    Partly("32", "F33") => [GetFontTemplates, GetFontInstance, GetFontData],
    Checked("32") => [PrefetchFontKeys, GetFontKey, GetFontInstanceKey, Ping],
    Refused("32") => [CollectMemoryReport, Exit, ForProcess, ProcessEnded],
}

// WebGL and canvas.

inventory! {
    webgl: servo_canvas_traits::webgl::WebGLMsg;
    Checked("34") => [CreateContext, SetImageKey, ResizeContext, RemoveContext, RestoreContext, SwapBuffers],
    Checked("the commands, below") => [WebGLCommand],
    Refused("34") => [WebXRCommand, FinishedRenderingToContext, ClearPainterResources, Exit],
}

inventory! {
    webgl_command: servo_canvas_traits::webgl::WebGLCommand;
    Partly("34", "F34 F39") => [GetContextAttributes, ActiveTexture, BlendColor, BlendEquation, BlendEquationSeparate, BlendFunc, BlendFuncSeparate, AttachShader, DetachShader, BindAttribLocation, BufferData, BufferSubData, GetBufferSubData, CopyBufferSubData, Clear, ClearColor, ClearDepth, ClearStencil, ColorMask, CullFace, FrontFace, DepthFunc, DepthMask, DepthRange, Enable, Disable, CompileShader, CopyTexImage2D, CopyTexSubImage2D, CreateBuffer, CreateFramebuffer, CreateRenderbuffer, CreateTexture, CreateProgram, CreateShader, DeleteBuffer, DeleteFramebuffer, DeleteRenderbuffer, DeleteTexture, DeleteProgram, DeleteShader, BindBuffer, BindFramebuffer, BindRenderbuffer, BindTexture, BlitFrameBuffer, DisableVertexAttribArray, EnableVertexAttribArray, FramebufferRenderbuffer, FramebufferTexture2D, GetExtensions, GetShaderPrecisionFormat, GetFragDataLocation, GetUniformLocation, GetFramebufferAttachmentParameter, GetRenderbufferParameter, CreateTransformFeedback, DeleteTransformFeedback, IsTransformFeedback, BindTransformFeedback, BeginTransformFeedback, EndTransformFeedback, PauseTransformFeedback, ResumeTransformFeedback, GetTransformFeedbackVarying, TransformFeedbackVaryings, PolygonOffset, RenderbufferStorage, RenderbufferStorageMultisample, ReadPixels, ReadPixelsPP, SampleCoverage, Scissor, StencilFunc, StencilFuncSeparate, StencilMask, StencilMaskSeparate, StencilOp, StencilOpSeparate, FenceSync, IsSync, ClientWaitSync, WaitSync, GetSyncParameter, DeleteSync, Hint, LineWidth, PixelStorei, LinkProgram, Uniform1f, Uniform1fv, Uniform1i, Uniform1ui, Uniform1iv, Uniform1uiv, Uniform2f, Uniform2fv, Uniform2i, Uniform2ui, Uniform2iv, Uniform2uiv, Uniform3f, Uniform3fv, Uniform3i, Uniform3ui, Uniform3iv, Uniform3uiv, Uniform4f, Uniform4fv, Uniform4i, Uniform4ui, Uniform4iv, Uniform4uiv, UniformMatrix2fv, UniformMatrix3fv, UniformMatrix4fv, UniformMatrix3x2fv, UniformMatrix4x2fv, UniformMatrix2x3fv, UniformMatrix4x3fv, UniformMatrix2x4fv, UniformMatrix3x4fv, UseProgram, ValidateProgram, VertexAttrib, VertexAttribI, VertexAttribU, VertexAttribPointer, VertexAttribIPointer, VertexAttribPointer2f, SetViewport, TexImage3D, TexImage2D, TexImage2DPBO, TexSubImage2D, CompressedTexImage2D, CompressedTexSubImage2D, Finish, Flush, GenerateMipmap, CreateVertexArray, DeleteVertexArray, BindVertexArray, GetParameterBool, GetParameterBool4, GetParameterInt, GetParameterUInt, GetParameterInt2, GetParameterInt4, GetParameterFloat, GetParameterFloat2, GetParameterFloat4, GetParameterString, GetProgramValidateStatus, GetProgramActiveUniforms, GetCurrentVertexAttrib, GetTexParameterFloat, GetTexParameterInt, GetTexParameterBool, GetInternalFormatIntVec, TexParameteri, TexParameterf, TexStorage2D, TexStorage3D, DrawArrays, DrawArraysInstanced, DrawElements, DrawElementsInstanced, VertexAttribDivisor, GetUniformBool, GetUniformBool2, GetUniformBool3, GetUniformBool4, GetUniformInt, GetUniformInt2, GetUniformInt3, GetUniformInt4, GetUniformUint, GetUniformUint2, GetUniformUint3, GetUniformUint4, GetUniformFloat, GetUniformFloat2, GetUniformFloat3, GetUniformFloat4, GetUniformFloat9, GetUniformFloat16, GetUniformFloat2x3, GetUniformFloat2x4, GetUniformFloat3x2, GetUniformFloat3x4, GetUniformFloat4x2, GetUniformFloat4x3, GetUniformBlockIndex, GetUniformIndices, GetActiveUniforms, GetActiveUniformBlockName, GetActiveUniformBlockParameter, UniformBlockBinding, InitializeFramebuffer, BeginQuery, DeleteQuery, EndQuery, GenerateQuery, GetQueryState, GenerateSampler, DeleteSampler, BindSampler, SetSamplerParameterFloat, SetSamplerParameterInt, GetSamplerParameterFloat, GetSamplerParameterInt, BindBufferBase, BindBufferRange, ClearBufferfv, ClearBufferiv, ClearBufferuiv, ClearBufferfi, InvalidateFramebuffer, InvalidateSubFramebuffer, FramebufferTextureLayer, ReadBuffer, DrawBuffers, TakeDrawError],
}

inventory! {
    webxr_command: servo_canvas_traits::webgl::WebXRCommand;
    Refused("34") => [CreateLayerManager, DestroyLayerManager, CreateLayer, DestroyLayer, BeginFrame, EndFrame],
}

inventory! {
    canvas: servo_canvas_traits::canvas::CanvasCommand;
    Partly("33", "F34") => [Recreate, Destroy, SetImageKey, DrawImage, DrawEmptyImage, DrawImageInOther, ClearRect, ClipPath, PopClips, FillPath, FillText, StrokeText, FillRect, GetImageData, PutImageData, StrokeRect, StrokePath, UpdateImage],
}

// The profilers and the hang monitor.

inventory! {
    memory_profiler: profile_traits::mem::ProfilerMsg;
    Checked("31") => [RegisterReporter, UnregisterReporter],
    Refused("31") => [Exit, Report],
}

inventory! {
    time_profiler: profile_traits::time::ProfilerMsg;
    Checked("31") => [Time, BlockedLayoutQuery],
    Refused("31") => [Get, Print, Exit],
}

inventory! {
    hang_monitor: background_hang_monitor_api::HangAlert;
    Checked("31") => [Transient, Permanent],
}

// WebXR.

inventory! {
    webxr_registry: webxr_api::RegistryMsg;
    Partly("38", "F42") => [RequestSession],
    Checked("38") => [SupportsSession, SimulateDeviceConnection, SetDeviceChangeCallback, RemoveDeviceChangeCallbacks],
}

inventory! {
    webxr_session: webxr_api::SessionMsg;
    Open("F42") => [CreateLayer, DestroyLayer, SetLayers, SetEventDest, SetFrameDest, UpdateClipPlanes, StartRenderLoop, RenderAnimationFrame, RequestHitTest, CancelHitTest, UpdateFrameRate, Quit, GetBoundsGeometry, Ping],
}

inventory! {
    webxr_mock_device: webxr_api::MockDeviceMsg;
    Open("F42") => [SetViewerOrigin, SetFloorOrigin, SetViews, AddInputSource, MessageInputSource, VisibilityChange, SetWorld, ClearWorld, Disconnect, SetBoundsGeometry, SimulateResetPose],
}

// Media.

inventory! {
    media_request: preck_media::MediaProcessRequest;
    Checked("19") => [Start, Lost],
}

// WebAssembly compilers.

inventory! {
    compiler_request: preck_wasm_requests::CompilerRequest;
    Checked("68") => [Start, Stop, Gone],
}

// To the media process of the sender, which is not the first process.
inventory! {
    media_process: preck_media::ToMedia;
    NotToTheFirstProcess("the media process's own rules, section 8") => [Create, Play, Pause, Stop, Seek, SetMute, SetVolume, SetPlaybackRate, SetInputSize, SetSeekable, SetDownloadBuffering, SetAudioTrack, SetVideoTrack, PushData, EndOfStream, SeekAck, FrameDone, Destroy, Ping],
}

// Channels with no check (F7, F35). Bluetooth is not built into the window; elsewhere its sender is
// given only while its preference is on. The window builds the other two in: a content process is
// given the developer tools' sender when their server is started, WebGPU's when its preference is
// on.

inventory! {
    webgpu: webgpu_traits::WebGPURequest;
    Open("F35") => [SetImageKey, BufferMapAsync, CommandEncoderCommand, CopyExternalImageToTexture, CreateBindGroup, CreateBindGroupLayout, CreateBuffer, CreateCommandEncoder, CreateComputePipeline, CreatePipelineLayout, CreateRenderPipeline, CreateSampler, CreateShaderModule, CreateContext, Present, GetImage, ValidateTextureDescriptor, DestroyContext, CreateTexture, CreateTextureView, DestroyBuffer, DestroyDevice, DestroyTexture, DropTexture, DropAdapter, DropDevice, DropBuffer, DropPipelineLayout, DropComputePipeline, DropRenderPipeline, DropBindGroup, DropBindGroupLayout, DropCommandEncoder, DropCommandBuffer, DropTextureView, DropSampler, DropShaderModule, DropRenderBundle, DropQuerySet, DropComputePass, DropRenderPass, Exit, RequestAdapter, RequestDevice, ComputePassCommand, RenderPassCommand, Submit, UnmapBuffer, WriteBuffer, WriteTexture, QueueOnSubmittedWorkDone, PushErrorScope, DispatchError, PopErrorScope, ComputeGetBindGroupLayout, RenderGetBindGroupLayout, CreateQuerySet, CreatePlanarTexture, UpdatePlanarTexture, DropPlanarTexture, ImportExternalTexture, DestroyExternalTexture, DropExternalTexture, DestroyQuerySet, CreateRenderBundleEncoder, RenderBundleEncoderCommand, DropRenderBundleEncoder],
}

inventory! {
    bluetooth: servo_bluetooth_traits::BluetoothRequest;
    Open("F7") => [RequestDevice, GATTServerConnect, GATTServerDisconnect, GetGATTChildren, ReadValue, WriteValue, EnableNotification, WatchAdvertisements, SetRepresentedToNull, IsRepresentedDeviceNull, GetAvailability, MatchesFilter, Test, Exit],
}

inventory! {
    devtools: devtools_traits::ScriptToDevtoolsControlMsg;
    Open("F7") => [NewGlobal, Navigate, ConsoleAPI, ClearConsole, FramerateTick, ReportCSSError, ReportPageError, TitleChanged, CreateSourceActor, UpdateSourceContent, DomMutation, DebuggerPause, CreateFrameActor, CreateObjectActor, CreateEnvironmentActor],
}

// A request for a pipeline namespace is one message (check 31; a worker's manager: F27).
const NAMESPACE_REQUEST: &[(&str, Stands)] = &[("PipelineNamespaceRequest", Partly("31", "F27"))];

#[allow(dead_code)]
fn the_namespace_request_is_one_message(request: PipelineNamespaceRequest) {
    let PipelineNamespaceRequest(_) = request;
}

// The lifeline of a child process carries nothing (`src/lifeline.rs`).
const LIFELINE: &[(&str, Stands)] = &[("()", Refused("the lifeline: a message ends the process"))];

/// The list whose sender a service worker's manager holds as the first process's own, past every
/// check that their messages name (F21).
const HELD_UNCHECKED: &[(&str, &str)] = &[("painting", "F21")];

/// Every list, under the name of its channel.
const INVENTORY: &[(&str, &[(&str, Stands)])] = &[
    ("constellation", constellation::ROWS),
    ("service_worker_manager", service_worker_manager::ROWS),
    ("shared_worker_client", shared_worker_client::ROWS),
    ("service_worker_result", service_worker_result::ROWS),
    ("network", network::ROWS),
    ("file_manager", file_manager::ROWS),
    ("web_socket", web_socket::ROWS),
    ("datagrams", datagrams::ROWS),
    ("request_body", request_body::ROWS),
    ("web_storage", web_storage::ROWS),
    ("indexed_db", indexed_db::ROWS),
    ("indexed_db_sync", indexed_db_sync::ROWS),
    ("client_storage", client_storage::ROWS),
    ("storage_connection", storage_connection::ROWS),
    ("storage_manager", storage_manager::ROWS),
    ("cache_storage", cache_storage::ROWS),
    ("cache_handle", cache_handle::ROWS),
    ("painting", painting::ROWS),
    ("fonts", fonts::ROWS),
    ("webgl", webgl::ROWS),
    ("webgl_command", webgl_command::ROWS),
    ("webxr_command", webxr_command::ROWS),
    ("canvas", canvas::ROWS),
    ("memory_profiler", memory_profiler::ROWS),
    ("time_profiler", time_profiler::ROWS),
    ("hang_monitor", hang_monitor::ROWS),
    ("webxr_registry", webxr_registry::ROWS),
    ("webxr_session", webxr_session::ROWS),
    ("webxr_mock_device", webxr_mock_device::ROWS),
    ("media_request", media_request::ROWS),
    ("media_process", media_process::ROWS),
    ("compiler_request", compiler_request::ROWS),
    ("webgpu", webgpu::ROWS),
    ("bluetooth", bluetooth::ROWS),
    ("devtools", devtools::ROWS),
    ("embedder", embedder::ROWS),
    ("namespace_request", NAMESPACE_REQUEST),
    ("lifeline", LIFELINE),
];

const DESIGN: &str = include_str!("../../../docs/design/process-broker.md");
const WINDOW: &str = include_str!("../../shell/Cargo.toml");
const SPLIT: &str = include_str!("../../../docs/design/process-split/README.md");

/// The rows that the list names, each with the message that names it.
fn rows_named() -> Vec<(String, &'static str)> {
    let mut named = Vec::new();
    for (channel, messages) in INVENTORY {
        for (message, stands) in *messages {
            for (_, row) in HELD_UNCHECKED.iter().filter(|(held, _)| held == channel) {
                named.push((format!("{channel}::{message}"), *row));
            }
            if let Partly(_, rows) | Open(rows) = stands {
                for row in rows.split(' ') {
                    named.push((format!("{channel}::{message}"), row));
                }
            }
        }
    }
    named
}

/// A row that is closed is marked **Done** in the design: the message that named it then stands
/// with its check.
#[test]
fn every_row_that_the_inventory_names_is_open_in_the_design() {
    for (message, row) in rows_named() {
        let start = format!("\n- **{row}.** ");
        let (_, text) = DESIGN
            .split_once(&start)
            .unwrap_or_else(|| panic!("{message}: the design has no row {row}"));
        assert!(
            !text.starts_with("**Done"),
            "{message}: row {row} is done; say what checks the message now"
        );
    }
}

/// The rows about what a page can get of another site, or do in its place, that are open
/// (issue #1402). When one is closed it leaves this list and the inventory together.
#[test]
fn the_open_rows_about_other_sites_stand_at_a_message() {
    let named = rows_named();
    for row in ["F27", "F28", "F30"] {
        assert!(
            named.iter().any(|(_, other)| *other == row),
            "no message of the inventory names {row}"
        );
    }
}

/// The design's table says of these what holds them, and not that nothing does (check 65).
#[test]
fn the_design_says_that_the_port_messages_are_held_to_their_ports() {
    for message in [
        "RerouteMessagePort",
        "MessagePortShipped",
        "EntanglePorts",
        "DisentanglePorts",
    ] {
        let rows: Vec<&str> = DESIGN
            .lines()
            .filter(|line| {
                line.starts_with("| `") &&
                    line.split('|')
                        .nth(1)
                        .is_some_and(|names| names.contains(&format!("`{message}`")))
            })
            .collect();
        assert!(!rows.is_empty(), "{message}: no row in the design");
        for row in rows {
            assert!(row.contains("check 65"), "{message}: {row}");
            assert!(
                !row.contains("no other identifier is looked at"),
                "{message}: {row}"
            );
        }
    }
}

/// A service worker's manager holds painting's sender as the first process's own: while F21 is
/// open, what the list says of a page's process is not true of it.
#[test]
fn the_row_of_the_service_worker_manager_stands_at_what_it_holds() {
    assert!(
        rows_named()
            .iter()
            .any(|(message, row)| *row == "F21" && message.starts_with("painting::")),
        "no message of painting names F21"
    );
}

/// What a job of a service worker carries is open under F21, which comes before the feature is
/// switched on (#1600).
#[test]
fn the_numbers_of_a_service_worker_job_stay_on_an_open_row() {
    let (_, text) = DESIGN
        .split_once("\n- **F21.** ")
        .expect("the design has no row F21");
    let text = text.lines().next().unwrap_or_default();
    assert!(text.contains("`ScopeThings`"), "F21: {text}");
    let row = SPLIT
        .lines()
        .find(|line| line.starts_with("| Before the feature is switched on |"))
        .expect("no row of what comes before a feature is switched on");
    assert!(
        row.split([' ', ',', '|']).any(|item| item == "F21"),
        "{row}"
    );
}

/// The design may not call the developer tools absent while the window builds them in.
#[test]
fn the_design_says_that_the_window_builds_the_developer_tools() {
    if WINDOW.contains("\"default_tooling\"") {
        assert!(!DESIGN.contains("Not in the builds of this project"));
    }
}

/// The rows of the design's table that name the message; there is at least one.
fn design_rows(message: &str) -> Vec<&'static str> {
    let rows: Vec<&str> = DESIGN
        .lines()
        .filter(|line| {
            line.starts_with("| `") &&
                line.split('|')
                    .nth(1)
                    .is_some_and(|names| names.contains(&format!("`{message}`")))
        })
        .collect();
    assert!(!rows.is_empty(), "{message}: no row in the design");
    rows
}

/// What F20 no longer holds, the design's table does not call unheld (#1600).
#[test]
fn the_design_says_that_routers_and_ports_are_held() {
    for message in [
        "CompleteMessagePortTransfer",
        "MessagePortTransferResult",
        "NewMessagePort",
        "NewMessagePortRouter",
        "RemoveMessagePortRouter",
    ] {
        for row in design_rows(message) {
            assert!(
                !row.contains("no other identifier is looked at") && !row.contains("F20"),
                "{message}: {row}"
            );
        }
    }
}

/// An animation frame provider is held to the process that registered it, and a refusal is
/// counted: the design says so and no longer keeps it on the open row (#1600).
#[test]
fn the_design_says_that_a_refused_animation_provider_message_is_counted() {
    for message in [
        "RegisterWorkerAnimationFrameProvider",
        "UnregisterWorkerAnimationFrameProvider",
        "ChangeWorkerAnimationFrameProviderState",
    ] {
        for row in design_rows(message) {
            assert!(
                row.contains("**counted**") && !row.contains("F20"),
                "{message}: {row}"
            );
        }
    }
}
