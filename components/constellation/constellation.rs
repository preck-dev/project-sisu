/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The `Constellation`, Servo's Grand Central Station
//!
//! The constellation tracks all information kept globally by the
//! browser engine, which includes:
//!
//! * The set of all `EventLoop` objects. Each event loop is
//!   the constellation's view of a script thread. The constellation
//!   interacts with a script thread by message-passing.
//!
//! * The set of all `Pipeline` objects.  Each pipeline gives the
//!   constellation's view of a `Window`, with its script thread and
//!   layout.  Pipelines may share script threads.
//!
//! * The set of all `BrowsingContext` objects. Each browsing context
//!   gives the constellation's view of a `WindowProxy`.
//!   Each browsing context stores an independent
//!   session history, created by navigation. The session
//!   history can be traversed, for example by the back and forwards UI,
//!   so each session history maintains a list of past and future pipelines,
//!   as well as the current active pipeline.
//!
//! There are two kinds of browsing context: top-level ones (for
//! example tabs in a browser UI), and nested ones (typically caused
//! by `iframe` elements). Browsing contexts have a hierarchy
//! (typically caused by `iframe`s containing `iframe`s), giving rise
//! to a forest whose roots are top-level browsing context.  The logical
//! relationship between these types is:
//!
//! ```text
//! +------------+                      +------------+                 +---------+
//! |  Browsing  | ------parent?------> |  Pipeline  | --event_loop--> |  Event  |
//! |  Context   | ------current------> |            |                 |  Loop   |
//! |            | ------prev*--------> |            | <---pipeline*-- |         |
//! |            | ------next*--------> |            |                 +---------+
//! |            |                      |            |
//! |            | <-top_level--------- |            |
//! |            | <-browsing_context-- |            |
//! +------------+                      +------------+
//! ```
//
//! The constellation also maintains channels to other parts of Servo, including:
//!
//! * The script thread.
//! * The `Paint` subsystem, which runs in the same thread as the `Servo` instance.
//! * The font cache, image cache, and resource manager, which load
//!   and cache shared fonts, images, or other resources.
//! * The service worker manager.
//! * The devtools and webdriver servers.
//!
//! The constellation passes messages between the threads, and updates its state
//! to track the evolving state of the browsing context tree.
//!
//! The constellation acts as a logger, tracking any `warn!` messages from threads,
//! and converting any `error!` or `panic!` into a crash report.
//!
//! Since there is only one constellation, and its responsibilities include crash reporting,
//! it is very important that it does not panic.
//!
//! It's also important that the constellation not deadlock. In particular, we need
//! to be careful that we don't introduce any cycles in the can-block-on relation.
//! Blocking is typically introduced by `receiver.recv()`, which blocks waiting for the
//! sender to send some data. Servo tries to achieve deadlock-freedom by using the following
//! can-block-on relation:
//!
//! * Constellation can block on `Paint`
//! * Constellation can block on embedder
//! * Script can block on anything (other than script)
//! * Blocking is transitive (if T1 can block on T2 and T2 can block on T3 then T1 can block on T3)
//! * Nothing can block on itself!
//!
//! There is a complexity intoduced by IPC channels, since they do not support
//! non-blocking send. This means that as well as `receiver.recv()` blocking,
//! `sender.send(data)` can also block when the IPC buffer is full. For this reason it is
//! very important that all IPC receivers where we depend on non-blocking send
//! use a router to route IPC messages to an mpsc channel. The reason why that solves
//! the problem is that under the hood, the router uses a dedicated thread to forward
//! messages, and:
//!
//! * Anything (other than a routing thread) can block on a routing thread
//!
//! See <https://github.com/servo/servo/issues/14704>

#[cfg(feature = "multiprocess")]
#[path = "process_pages.rs"]
mod process_pages;

use std::borrow::ToOwned;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::marker::PhantomData;
use std::mem::replace;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use std::{process, thread};

use accesskit::{ActionRequest, TreeId};
use background_hang_monitor_api::{
    BackgroundHangMonitorControlMsg, BackgroundHangMonitorRegister, HangAlert,
    MonitoredComponentId, MonitoredComponentType,
};
use content_security_policy::sandboxing_directive::SandboxingFlagSet;
use crossbeam_channel::{Receiver, Select, Sender, unbounded};
#[cfg(feature = "devtools")]
use devtools_traits::{
    ChromeToDevtoolsControlMsg, DevtoolsControlMsg, DevtoolsPageInfo, NavigationState,
    ScriptToDevtoolsControlMsg,
};
#[cfg(feature = "multiprocess")]
use embedder_traits::queue_for_processes;
#[cfg(feature = "multiprocess")]
use embedder_traits::resources::ResourceBytes;
use embedder_traits::resources::{self, Resource};
use embedder_traits::user_contents::{UserContentManagerId, UserContents};
use embedder_traits::{
    AnimationState, EmbedderControlId, EmbedderControlResponse, EmbedderMsg, EmbedderProxy,
    FocusSequenceNumber, GenericEmbedderProxy, InputEvent, InputEventAndId, InputEventId,
    InputEventOutcome, JSValue, JavaScriptEvaluationError, JavaScriptEvaluationId, KeyboardEvent,
    LoadStatus, MediaSessionActionType, MediaSessionEvent, MediaSessionPlaybackState,
    MouseButtonAction, MouseButtonEvent, NO_PRIVATE_SESSION, NewWebViewDetails, PaintHitTestResult,
    PaperSize, PdfError, PdfRequestId, PermissionFeature, Theme, ViewportDetails, WakeLockDelegate,
    WakeLockType, WebDriverCommandMsg, WebDriverCookieCommand, WebDriverLoadStatusMessage,
    WebDriverScriptCommand, files_of_send_keys, route_for_processes,
};
use euclid::default::Size2D as UntypedSize2D;
use fonts::SystemFontServiceProxy;
use ipc_channel::router::ROUTER;
use keyboard_types::{Key, KeyState, Modifiers, NamedKey};
use layout_api::{LayoutFactory, ScriptThreadFactory};
use log::{debug, error, info, trace, warn};
use media::WindowGLContext;
use net::image_cache::ImageCacheFactoryImpl;
use net_traits::blob_url_store::{BlobUrlTransferGuard, parse_blob_url};
use net_traits::filemanager_thread::FileManagerThreadMsg;
use net_traits::pub_domains::{Site, is_same_site, registered_domain_name};
use net_traits::request::{Referrer, UpgradeInsecureNavigations};
use net_traits::response::PendingRedirect;
use net_traits::third_party::{self, Above};
use net_traits::{
    self, AsyncRuntime, CoreResourceMsg, FetchThread, ReferrerPolicy, ResourceThreads,
};
use paint_api::{
    PaintMessage, PaintProxy, PinchZoomInfos, PipelineExitSource, SendableFrameTree,
    WebRenderExternalImageIdManager,
};
use pixels::ImageCodec;
#[cfg(feature = "multiprocess")]
use preck_media::MediaProcessRequest;
#[cfg(feature = "multiprocess")]
use preck_wasm_requests::CompilerRequest;
use profile_traits::mem::ProfilerMsg;
use profile_traits::{mem, time};
use rand::rngs::SmallRng;
use rand::seq::IndexedRandom;
use rand::{RngExt, SeedableRng, make_rng};
use rustc_hash::{FxHashMap, FxHashSet};
use script_traits::{
    ConstellationInputEvent, DiscardBrowsingContext, DocumentActivity, LeftPage, MouseButtons,
    NewPipelineInfo, RestoredHistoryState, ScriptThreadMessage, UpdatePipelineIdReason,
};
use servo_background_hang_monitor::HangMonitorRegister;
use servo_base::generic_channel;
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSend, GenericSender, GenericSharedMemory,
    RoutedReceiver, SendError,
};
use servo_base::id::{
    BrowsingContextId, CONSTELLATION_PIPELINE_NAMESPACE_ID, FIRST_CONTENT_PIPELINE_NAMESPACE_ID,
    HistoryStateId, MessagePortId, MessagePortRouterId, PainterId, PipelineId, PipelineNamespace,
    PipelineNamespaceId, PipelineNamespaceRequest, ScriptEventLoopId, ServiceWorkerId, WebViewId,
    WorkerId,
};
use servo_base::threadboost::{BoostAffinity, ThreadPriority};
#[cfg(feature = "bluetooth")]
use servo_bluetooth_traits::BluetoothRequest;
use servo_canvas::canvas_paint_thread::CanvasPaintThread;
use servo_canvas_traits::ConstellationCanvasMsg;
use servo_canvas_traits::canvas::{CanvasId, CanvasMsg};
use servo_config::prefs::Preferences;
use servo_config::{opts, pref};
use servo_constellation_traits::{
    AuxiliaryWebViewCreationRequest, AuxiliaryWebViewCreationResponse, ConstellationInterest,
    EmbedderToConstellationMessage, HistoryEntryKey, HistoryTraversalSource, IFrameLoadInfo,
    IFrameLoadInfoWithData, IFrameSizeMsg, IFrameVisiblePart, KeptEntryScroll, LoadData,
    LoadOrigin, LogEntry, MessagePortMsg, NavigationHistoryBehavior, NavigationRequestNumber,
    PaintMetricEvent, PortMessageTask, PortTransferInfo, RemoteFocusOperation, SWManagerSenders,
    ScreenshotReadinessResponse, ScriptToConstellationMessage, ScriptToConstellationSender,
    ScrollStateUpdate, ServiceWorkerAlgorithm, ServiceWorkerManagerFactory,
    ServiceWorkerManagerMsg, ServiceWorkerMsg, SessionHistoryTraversalRequest,
    SharedWorkerClientMessage, SharedWorkerConnect, SharedWorkerManagerMessage,
    SharedWorkerManagerSenders, StructuredSerializedData, TargetSnapshotParams, TraversalDirection,
    UserContentManagerAction, WindowSizeType, WorkerAnimationFrameTick,
    service_worker_manager_channel,
};
use servo_url::{Host, ImmutableOrigin, OriginSnapshot, ServoUrl};
use storage_traits::StorageThreads;
use storage_traits::cache_storage::CacheStorageThreadMessage;
use storage_traits::client_storage::connection::ToClient;
use storage_traits::client_storage::{ClientStorageThreadMessage, StorageKey};
use storage_traits::indexeddb::{IndexedDBThreadMsg, SyncOperation};
use storage_traits::webstorage_thread::{WebStorageThreadMsg, WebStorageType};
#[cfg(feature = "webgpu")]
use webgpu::canvas_context::WebGpuExternalImageMap;
#[cfg(feature = "webgpu")]
use webgpu_traits::{WebGPU, WebGPURequest};

use super::embedder::ConstellationToEmbedderMsg;
use crate::ancestors::{OriginDetails, click_reaches, details_to_tell, list_fits, pages_above};
use crate::animation_providers::AnimationProviders;
use crate::broadcastchannel::BroadcastChannels;
use crate::browsingcontext::{
    BrowsingContext, FullyActiveBrowsingContextsIterator, NewBrowsingContextInfo,
};
use crate::constellation_webview::{
    ConstellationWebView, LostPage, ManagerClaim, ManagerShare, OngoingHistoryTraversalRequest,
    OpenedWithNoopener,
};
use crate::crash::{crash_load_data, load_from_history, restored_after_crash};
use crate::event_loop::{EventLoop, place_page};
use crate::frame_request::{FrameLoad, load_for_parent, route_frame_load};
use crate::kept_history_states::origin_to_keep;
use crate::left_page::left_page_to_discard;
use crate::load_checks::{is_address_of_a_page, is_initial_about_blank, load_after_crash};
use crate::manager_sender::ManagerSender;
#[cfg(feature = "multiprocess")]
use crate::media_processes::{MediaProcessSetup, MediaProcesses, web_view_of_page};
#[cfg(feature = "multiprocess")]
use crate::orphaned_ports::OrphanedPorts;
use crate::pending_pdfs::PendingPdfs;
use crate::pipeline::{Pipeline, TabPage};
use crate::port_backlog::{MOST_SHARED_IN_ONE_MESSAGE, PortBacklog, PortSender, what_goes_after};
use crate::port_transfer::{Asker, MessagePortInfo, TransferState, may_disentangle};
use crate::private_session::{NewPrivateSessionThreads, PrivateSessionThreads};
#[cfg(feature = "multiprocess")]
use crate::redirect::{Redirected, follow_redirect, redirected_load};
use crate::room_for_scripts::RoomForScripts;
use crate::serviceworker::ServiceWorkerUnprivilegedContent;
use crate::serviceworker_updates::{PendingStateUpdates, ServiceWorkerManagerKey};
use crate::session_history::{
    LoadAskedBy, NeedsToReload, SessionHistoryChange, SessionHistoryDiff, TiesCut, address_before,
};
use crate::sharedworker::{
    SharedWorkerManagerHandle, SharedWorkerManagerHost, SharedWorkerRecord,
    SharedWorkerUnprivilegedContent,
};
use crate::tab_pages::{Place, Standing, a_page_made_in_belongs_to_its_tab, belongs_to_its_tab};
use crate::ties::goes_to_another_site;
use crate::{frame_load, keyboard_focus, resubmission, sandbox_limits, webdriver_cookies};

struct PendingApprovalNavigation {
    /// The request that the embedder was asked about.
    number: NavigationRequestNumber,
    load_data: LoadData,
    history_behaviour: NavigationHistoryBehavior,
    target_snapshot_params: TargetSnapshotParams,
    asked_by: LoadAskedBy,
}

type PendingApprovalNavigations = FxHashMap<PipelineId, PendingApprovalNavigation>;

/// A navigation that a frame asked for from another event loop than its parent's, kept until the
/// parent's event loop has answered with a number for the new page. What is loaded is what is
/// kept here, which the frame's own process said, and not the parent's: the parent may be of
/// another site, which may neither choose it nor read it (docs/design/process-broker.md).
struct AskedFrameLoad {
    /// The number that the parent's answer must carry.
    request: u64,
    /// The page that asked. It may be left before the parent's event loop answers.
    source_id: PipelineId,
    load_data: LoadData,
    history_handling: NavigationHistoryBehavior,
    /// History has since started to load the frame again. The page that asked is the frame's
    /// page until that document comes, but the load must not end the newer traversal.
    overtaken: bool,
    /// The load is that of a redirect to another site (#941): the pending page that it takes the
    /// place of, and the redirect.
    #[cfg(feature = "multiprocess")]
    redirected: Option<(PipelineId, PendingRedirect)>,
}

/// The process of `record` is about to be sent a message that carries `port`: it holds the port
/// from now on, and may post to its other end (check 65).
#[cfg(feature = "multiprocess")]
fn hand_port_to(
    message_ports: &FxHashMap<MessagePortId, MessagePortInfo>,
    record: &preck_broker::ProcessRecord,
    port: MessagePortId,
) {
    record.hand_port(port);
    if let Some(other) = message_ports
        .get(&port)
        .and_then(|info| info.entangled_with)
    {
        record.hand_other_end(port, other);
    }
}

/// Send the messages that did not go with the transfer of `port_id`, as ones that came after it,
/// and only then end the port if the one that it was entangled with is gone.
fn send_what_goes_after(
    router: &GenericCallback<MessagePortMsg>,
    port_id: MessagePortId,
    tasks: VecDeque<PortMessageTask>,
    disentangled: bool,
) {
    if tasks.is_empty() {
        return;
    }
    for task in tasks {
        if router.send(MessagePortMsg::NewTask(port_id, task)).is_err() {
            return warn!("Constellation failed to send what waited for a port.");
        }
    }
    if disentangled {
        let _ = router.send(MessagePortMsg::CompleteDisentanglement(port_id));
    }
}

#[cfg(feature = "webgpu")]
/// WebRender related objects required by WebGPU threads
struct WebRenderWGPU {
    /// List of Webrender external images
    webrender_external_image_id_manager: WebRenderExternalImageIdManager,

    /// WebGPU data that supplied to Webrender for rendering
    wgpu_image_map: WebGpuExternalImageMap,
}

/// A browsing context group.
///
/// <https://html.spec.whatwg.org/multipage/#browsing-context-group>
#[derive(Debug, Default)]
pub(crate) struct BrowsingContextGroup {
    /// The set of all event loops in this BrowsingContextGroup.
    /// We store the event loops in a map
    /// indexed by registered domain name (as a `Host`) to event loops.
    /// It is important that scripts with the same eTLD+1,
    /// who are part of the same browsing-context group
    /// share an event loop, since they can use `document.domain`
    /// to become same-origin, at which point they can share DOM objects.
    event_loops: HashMap<Host, Weak<EventLoop>>,

    /// The set of all WebGPU channels in this BrowsingContextGroup.
    #[cfg(feature = "webgpu")]
    webgpus: HashMap<Host, WebGPU>,
}

impl BrowsingContextGroup {
    /// Make `event_loop` the one of the group for the site of the page that `load_data` loads.
    fn add_event_loop(&mut self, event_loop: &Rc<EventLoop>, load_data: &LoadData) {
        // A sandboxed page is of no site, and shares its event loop with none.
        if load_data
            .creation_sandboxing_flag_set
            .contains(SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG)
        {
            return;
        }
        if let Some(host) = registered_domain_name(&load_data.url) {
            self.event_loops.insert(host, Rc::downgrade(event_loop));
        }
    }
}

impl Drop for BrowsingContextGroup {
    fn drop(&mut self) {
        #[cfg(feature = "webgpu")]
        for webgpu in self.webgpus.values() {
            // Request that the WebGPU exit, but do not wait for it to do so. We are explicitly
            // avoiding a synchronous wait here in the middle of Constellation operation. If
            // it becomes necessary in the future these receivers could be waited on asynchronously
            // via polling.
            if let Some((sender, _)) = generic_channel::oneshot() &&
                let Err(error) = webgpu.exit(sender)
            {
                warn!("Failed to request WebGPU exit: {error}.");
            }
        }
    }
}

struct WorkerAnimationFrameProvider {
    webview_id: WebViewId,
    sender: GenericSender<WorkerAnimationFrameTick>,
    tick_pending: bool,
}

/// What the first process gave a shared worker manager's process, and what it knows of it
/// (docs/design/process-broker.md, section 5.9 and check 37).
#[cfg(feature = "multiprocess")]
struct SharedWorkerChannels {
    /// The manager's record and its channel to the network.
    admitted: preck_broker::AdmittedWorker,
    /// Its channels to storage.
    storage: StorageThreads,
    /// Its channel to the constellation, which each worker that connects to it is given.
    script_to_constellation: ScriptToConstellationSender,
    /// Its channel to the developer tools, made when the first worker that has one connects.
    #[cfg(feature = "devtools")]
    to_devtools: OnceCell<Option<GenericCallback<ScriptToDevtoolsControlMsg>>>,
}

/// What the constellation keeps of a service worker manager that it sends to.
struct ServiceWorkerManagerHandle {
    sender: ManagerSender<ServiceWorkerMsg>,
    compile_share: ManagerShare,
}

/// Those of `listed` that are still there, in their order: what a page of another event loop
/// counts and reaches as child frames.
fn existing_contexts<'a, T>(
    contexts: &'a FxHashMap<BrowsingContextId, T>,
    listed: &'a [BrowsingContextId],
) -> impl Iterator<Item = BrowsingContextId> + 'a {
    listed
        .iter()
        .copied()
        .filter(|id| contexts.contains_key(id))
}

#[cfg(test)]
mod existing_contexts_tests {
    use rustc_hash::FxHashMap;
    use servo_base::id::{BrowsingContextId, Index, PipelineNamespaceId};

    use super::existing_contexts;

    #[test]
    fn a_closed_context_is_not_a_child() {
        let id = |index| BrowsingContextId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(index).unwrap(),
        };
        let (closed, open) = (id(1), id(2));
        let contexts = FxHashMap::from_iter([(open, ())]);
        let listed = [closed, open];

        let children: Vec<_> = existing_contexts(&contexts, &listed).collect();
        assert_eq!(children, [open]);
        assert_eq!(existing_contexts(&contexts, &[closed]).next(), None);
    }
}

/// Whether a browsing context shows the document of this pipeline.
pub(crate) fn is_shown(
    pipelines: &FxHashMap<PipelineId, Pipeline>,
    browsing_contexts: &FxHashMap<BrowsingContextId, BrowsingContext>,
    pipeline_id: PipelineId,
) -> bool {
    pipelines.get(&pipeline_id).is_some_and(|pipeline| {
        browsing_contexts
            .get(&pipeline.browsing_context_id)
            .is_some_and(|context| context.pipeline_id == pipeline_id)
    })
}

/// Whether every document above `browsing_context_id` is the one that its frame or tab shows.
pub(crate) fn is_in_shown_page(
    pipelines: &FxHashMap<PipelineId, Pipeline>,
    browsing_contexts: &FxHashMap<BrowsingContextId, BrowsingContext>,
    browsing_context_id: BrowsingContextId,
) -> bool {
    let mut context = browsing_contexts.get(&browsing_context_id);
    while let Some(parent) = context.and_then(|context| context.parent_pipeline_id) {
        if !is_shown(pipelines, browsing_contexts, parent) {
            return false;
        }
        context = pipelines
            .get(&parent)
            .and_then(|pipeline| browsing_contexts.get(&pipeline.browsing_context_id));
    }
    true
}

/// The `Constellation` itself. In the servo browser, there is one
/// constellation, which maintains all of the browser global data.
/// In embedded applications, there may be more than one constellation,
/// which are independent of each other.
///
/// The constellation may be in a different process from the pipelines,
/// and communicates using IPC.
///
/// It is parameterized over a `LayoutThreadFactory` and a
/// `ScriptThreadFactory` (which in practice are implemented by
/// `LayoutThread` in the `layout` crate, and `ScriptThread` in
/// the `script` crate). Script and layout communicate using a `Message`
/// type.
pub struct Constellation<STF, SWF> {
    /// An ipc-sender/threaded-receiver pair
    /// to facilitate installing pipeline namespaces in threads
    /// via a per-process installer.
    namespace_receiver: RoutedReceiver<PipelineNamespaceRequest>,
    pub(crate) namespace_ipc_sender: GenericSender<PipelineNamespaceRequest>,

    /// The page that is being made next, if its history entry has
    /// `history.scrollRestoration` set to `manual`.
    new_page_with_manual_scroll: Option<PipelineId>,

    /// The navigations of content processes that were redirected to another site, from the
    /// gates of their network channels (#941).
    #[cfg(feature = "multiprocess")]
    redirect_receiver: Receiver<(PipelineId, Redirected, preck_broker::RedirectPlace)>,
    #[cfg(feature = "multiprocess")]
    pub(crate) redirect_sender: Sender<(PipelineId, Redirected, preck_broker::RedirectPlace)>,

    /// The requests for a pipeline namespace of the processes that have a gate, each with the
    /// record of the process that asked.
    #[cfg(feature = "multiprocess")]
    process_namespace_receiver: Receiver<preck_broker::NamespaceAsked>,

    /// What the gate of a new process is given to put its requests into.
    #[cfg(feature = "multiprocess")]
    pub(crate) process_namespace_sender: Sender<preck_broker::NamespaceAsked>,

    /// What content processes say about their media processes, through their gates.
    #[cfg(feature = "multiprocess")]
    media_receiver: RoutedReceiver<MediaProcessRequest>,
    #[cfg(feature = "multiprocess")]
    pub(crate) media_ipc_sender: GenericSender<MediaProcessRequest>,
    /// Where it is `None`, content processes are given no media process.
    #[cfg(feature = "multiprocess")]
    pub(crate) media_process: Option<MediaProcessSetup>,
    #[cfg(feature = "multiprocess")]
    media_processes: MediaProcesses,

    /// Where compilers of WebAssembly modules are asked for (issue #1990).
    #[cfg(feature = "multiprocess")]
    pub(crate) wasm_compiler: Option<GenericSender<CompilerRequest>>,

    /// A [`Vec`] of all [`EventLoop`]s that have been created for this [`Constellation`].
    /// This will be cleaned up periodically. This stores weak references so that [`EventLoop`]s
    /// can be stopped when they are no longer used.
    event_loops: Vec<Weak<EventLoop>>,

    /// An IPC channel for script threads to send messages to the constellation.
    /// This is the script threads' view of `script_receiver`.
    pub(crate) script_sender: GenericSender<(WebViewId, PipelineId, ScriptToConstellationMessage)>,

    /// A channel for the constellation to receive messages from script threads.
    /// This is the constellation's view of `script_sender`.
    script_receiver:
        Receiver<Result<(WebViewId, PipelineId, ScriptToConstellationMessage), SendError>>,

    /// A handle to register components for hang monitoring.
    /// None when in multiprocess mode.
    pub(crate) background_monitor_register: Option<Box<dyn BackgroundHangMonitorRegister>>,

    /// In single process mode, a join handle on the BHM worker thread.
    background_monitor_register_join_handle: Option<JoinHandle<()>>,

    /// When running in single-process mode, this is a channel to the shared BackgroundHangMonitor
    /// for all [`EventLoop`]s. This will be `None` in multiprocess mode.
    background_monitor_control_sender: Option<GenericSender<BackgroundHangMonitorControlMsg>>,

    /// A channel for the background hang monitor to send messages
    /// to the constellation.
    #[cfg_attr(not(feature = "multiprocess"), expect(unused))]
    pub(crate) background_hang_monitor_sender: GenericSender<HangAlert>,

    /// A channel for the constellation to receiver messages
    /// from the background hang monitor.
    background_hang_monitor_receiver: RoutedReceiver<HangAlert>,

    /// Receiver of messages from the service worker manager.
    sw_manager_receiver: RoutedReceiver<ServiceWorkerManagerMsg>,

    /// Sender of messages from the service worker manager.
    /// Necessary for algorithms like <https://w3c.github.io/ServiceWorker/#update-state-algorithm>,
    /// which broadcast messages to multiple pipelines.
    sw_manager_sender: GenericSender<ServiceWorkerManagerMsg>,

    /// As `sw_manager_receiver`, for the managers of private pages. The channel that a message
    /// comes on says which kind of page its manager belongs to.
    private_sw_manager_receiver: RoutedReceiver<ServiceWorkerManagerMsg>,

    /// As `sw_manager_sender`, for the managers of private pages.
    private_sw_manager_sender: GenericSender<ServiceWorkerManagerMsg>,

    /// Service workers waiting for their state update tasks to complete at step 21 of
    /// <https://w3c.github.io/ServiceWorker/#installation-algorithm>.
    service_workers_pending_update: PendingStateUpdates,

    /// A factory for creating layouts. This allows customizing the kind
    /// of layout created for a [`Constellation`] and prevents a circular crate
    /// dependency between script and layout.
    pub(crate) layout_factory: Arc<dyn LayoutFactory>,

    /// A channel for the embedder (renderer and libservo) to send messages to the [`Constellation`].
    embedder_to_constellation_receiver: Receiver<EmbedderToConstellationMessage>,

    /// A channel through which messages can be sent to the embedder. This is not used by the `Constellation`
    /// itself but only needed to create an `EventLoop`.
    /// Messages from the `Constellation` to the embedder are sent using the `constellation_to_embedder_proxy`
    pub(crate) embedder_proxy: EmbedderProxy,

    /// A channel through which messages can be sent to the embedder.
    pub(crate) constellation_to_embedder_proxy: GenericEmbedderProxy<ConstellationToEmbedderMsg>,

    /// A channel (the implementation of which is port-specific) for the
    /// constellation to send messages to `Paint`.
    pub(crate) paint_proxy: PaintProxy,

    /// Bookkeeping data for all webviews in the constellation.
    webviews: FxHashMap<WebViewId, ConstellationWebView>,

    /// Channels for the constellation to send messages to the public
    /// resource-related threads. There are two groups of resource threads: one
    /// for public browsing, and one for private browsing.
    pub(crate) public_resource_threads: ResourceThreads,

    /// Channels for the constellation to send messages to the private
    /// resource-related threads.  There are two groups of resource
    /// threads: one for public browsing, and one for private
    /// browsing.
    pub(crate) private_resource_threads: ResourceThreads,

    /// Channels for the constellation to send messages to the public
    /// storage-related threads. There are two groups of storage threads: one
    /// for public browsing, and one for private browsing.
    pub(crate) public_storage_threads: StorageThreads,

    /// Channels for the constellation to send messages to the private
    /// storage-related threads.  There are two groups of storage
    /// threads: one for public browsing, and one for private
    /// browsing.
    pub(crate) private_storage_threads: StorageThreads,

    /// The number of the current private session. It grows each time a session ends.
    pub(crate) private_session: u64,

    /// The private session numbered `private_session` could not be started: there is no private
    /// web view, and a new one is refused until it can be.
    private_session_missing: bool,

    /// The threads of the current private session, for the embedder's managers.
    private_session_threads: PrivateSessionThreads,

    /// Starts the threads of the next private session.
    new_private_session_threads: NewPrivateSessionThreads,

    /// The threads of ended private sessions that an event loop of theirs may still speak to.
    /// They hold nothing.
    ended_private_sessions: Vec<(u64, ResourceThreads, StorageThreads)>,

    /// A channel for the constellation to send messages to the font
    /// cache thread.
    pub(crate) system_font_service: Arc<SystemFontServiceProxy>,

    /// A channel for the constellation to send messages to the
    /// devtools thread.
    #[cfg(feature = "devtools")]
    pub(crate) devtools_sender: Option<Sender<DevtoolsControlMsg>>,

    /// A (potentially) IPC-based channel to the developer tools, if enabled. This allows
    /// `EventLoop`s to send messages to then. Shared with all `EventLoop`s.
    #[cfg(feature = "devtools")]
    pub script_to_devtools_callback: OnceCell<Option<GenericCallback<ScriptToDevtoolsControlMsg>>>,

    /// An IPC channel for the constellation to send messages to the
    /// bluetooth thread.
    #[cfg(feature = "bluetooth")]
    pub(crate) bluetooth_ipc_sender: GenericSender<BluetoothRequest>,

    /// A map of origin to sender to a Service worker manager.
    sw_managers: HashMap<ServiceWorkerManagerKey, ServiceWorkerManagerHandle>,

    /// <https://html.spec.whatwg.org/multipage/#shared-worker-manager>
    shared_worker_managers: HashMap<(ImmutableOrigin, bool), SharedWorkerManagerHandle>,
    shared_worker_manager_hosts: HashMap<ScriptEventLoopId, SharedWorkerManagerHost>,
    /// The channels that the first process gave each shared worker manager's process, with what
    /// it knows of the process (docs/design/process-broker.md, section 5.9). Empty unless the
    /// engine runs in several processes.
    #[cfg(feature = "multiprocess")]
    shared_worker_channels: HashMap<(ImmutableOrigin, bool), SharedWorkerChannels>,
    shared_worker_exit_sender: Sender<ScriptEventLoopId>,
    shared_worker_exit_receiver: Receiver<ScriptEventLoopId>,
    shared_worker_owner_activity: HashMap<PipelineId, bool>,
    shared_worker_has_loading_document: bool,

    /// A channel for the constellation to send messages to the
    /// time profiler thread.
    pub(crate) time_profiler_chan: time::ProfilerChan,

    /// A channel for the constellation to send messages to the
    /// memory profiler thread.
    pub(crate) mem_profiler_chan: mem::ProfilerChan,

    /// WebRender related objects required by WebGPU threads
    #[cfg(feature = "webgpu")]
    webrender_wgpu: WebRenderWGPU,

    /// A map of message-port Id to info.
    message_ports: FxHashMap<MessagePortId, MessagePortInfo>,

    /// A map of router-id to ipc-sender, to route messages to ports.
    message_port_routers: FxHashMap<MessagePortRouterId, GenericCallback<MessagePortMsg>>,

    /// The event loop of each message-port router, to know which globals end with a process.
    #[cfg(feature = "multiprocess")]
    message_port_router_loops: FxHashMap<MessagePortRouterId, ScriptEventLoopId>,

    /// The ports on their way that no living process answers for, and when they are given up.
    #[cfg(feature = "multiprocess")]
    orphaned_ports: OrphanedPorts,

    /// Bookkeeping for BroadcastChannel functionnality.
    broadcast_channels: BroadcastChannels,

    /// Tracks which pipelines have registered interest in each notification category.
    pipeline_interests: FxHashMap<ConstellationInterest, FxHashSet<PipelineId>>,

    /// The set of all the pipelines in the browser.  (See the `pipeline` module
    /// for more details.)
    pipelines: FxHashMap<PipelineId, Pipeline>,

    /// The origins in tabs that the storage threads were last told of: of ordinary pages, and
    /// of private ones.
    origins_in_tabs: [BTreeSet<String>; 2],

    worker_animation_frame_providers: AnimationProviders<WorkerAnimationFrameProvider>,

    /// The set of all the browsing contexts in the browser.
    browsing_contexts: FxHashMap<BrowsingContextId, BrowsingContext>,

    /// Pipeline IDs are namespaced in order to avoid name collisions,
    /// and the namespaces are allocated by the constellation.
    next_pipeline_namespace_id: Cell<PipelineNamespaceId>,

    /// Senders to notify WebDriver of navigation events, keyed by webview.
    webdriver_load_status_senders: FxHashMap<WebViewId, GenericSender<WebDriverLoadStatusMessage>>,

    /// The top-level browsing contexts with a navigation in progress, as last reported to
    /// WebDriver.
    webdriver_navigating_webviews: FxHashSet<WebViewId>,

    /// Are we shutting down?
    shutting_down: bool,

    /// When the quit goes on without the pages that have not ended. `None` until the browser
    /// quits.
    quit_deadline: Option<Instant>,

    /// Set when that time has passed: threads that still run are not waited for.
    gave_up_on_pages: bool,

    /// Which script thread may keep more of the scripts that it has read: that of the page in front.
    room_for_scripts: RoomForScripts,

    /// Have we seen any warnings? Hopefully always empty!
    /// The buffer contains `(thread_name, reason)` entries.
    handled_warnings: VecDeque<(Option<String>, String)>,

    /// The random number generator and probability for closing pipelines.
    /// This is for testing the hardening of the constellation.
    random_pipeline_closure: Option<(SmallRng, f32)>,

    /// Phantom data that keeps the Rust type system happy.
    phantom: PhantomData<(STF, SWF)>,

    /// Entry point to create and get channels to a WebGLThread.
    #[cfg(feature = "webgl")]
    pub(crate) webgl_threads: Option<servo_canvas_traits::webgl::WebGLThreads>,

    /// The XR device registry
    pub(crate) webxr_registry: Option<webxr_api::Registry>,

    /// Lazily initialized channels for canvas paint thread.
    canvas: OnceCell<(Sender<ConstellationCanvasMsg>, GenericSender<CanvasMsg>)>,

    /// Navigation requests from script awaiting approval from the embedder.
    pending_approval_navigations: PendingApprovalNavigations,

    /// The navigations of frames that wait for their parent's event loop, the newest for each.
    asked_frame_loads: FxHashMap<BrowsingContextId, AskedFrameLoad>,

    /// The number of the last one.
    last_frame_request: u64,

    /// The number of the newest navigation that the embedder was asked about.
    last_navigation_request: NavigationRequestNumber,

    /// The pipelines that were told to reload for the person, and have not asked for it yet.
    reloads_asked_for: FxHashSet<PipelineId>,

    /// How many times a document was left: the order of `Pipeline::left_at`.
    pages_left: u64,

    /// The pipelines that were told to stop and have not answered. What they ask for meanwhile
    /// was asked before they stopped, so it is not loaded.
    stopping: FxHashSet<PipelineId>,

    /// The scripts that the embedder has sent to a page and that are not answered, and the page
    /// that was asked. A page that goes answers none (its process may have ended with the script
    /// still waiting in it), so this answers for it (issue #1375).
    pending_javascript_evaluations: FxHashMap<JavaScriptEvaluationId, PipelineId>,

    /// The questions for a page as a PDF that are not answered, and the page that was asked.
    pending_pdfs: PendingPdfs,

    /// Bitmask which indicates which combination of mouse buttons are
    /// currently being pressed.
    pressed_mouse_buttons: MouseButtons,

    /// The currently activated keyboard modifiers.
    active_keyboard_modifiers: Modifiers,

    /// If True, exits on thread failure instead of displaying about:failure
    hard_fail: bool,

    /// Pipeline ID of the active media session.
    active_media_session: Option<PipelineId>,

    /// The pages that hold a screen wake lock. The system is kept awake while there is one.
    screen_wake_lock_holders: HashSet<PipelineId>,

    /// Provider for OS-level screen wake lock acquisition and release.
    wake_lock_provider: Box<dyn WakeLockDelegate>,

    /// The image bytes associated with the BrokenImageIcon embedder resource.
    /// Read during startup and provided to image caches that are created
    /// on an as-needed basis, rather than retrieving it every time.
    #[cfg(feature = "multiprocess")]
    pub(crate) broken_image_icon_data: ResourceBytes,

    /// The process manager.
    #[cfg(feature = "multiprocess")]
    pub(crate) process_manager: crate::process_manager::ProcessManager,

    /// The async runtime.
    async_runtime: Box<dyn AsyncRuntime>,

    /// A vector of [`JoinHandle`]s used to ensure full termination of threaded [`EventLoop`]s
    /// which are runnning in the same process.
    event_loop_join_handles: Vec<JoinHandle<()>>,

    /// A list of URLs that can access privileged internal APIs.
    pub(crate) privileged_urls: Vec<ServoUrl>,

    /// Whether no proxy is set, which every content process is told (XP12).
    pub(crate) connection_is_direct: bool,

    /// The [`ImageCacheFactory`] to use for all `ScriptThread`s when we are running in
    /// single-process mode. In multi-process mode, each process will create its own
    /// [`ImageCacheFactoryImpl`].
    pub(crate) image_cache_factory: Arc<ImageCacheFactoryImpl>,

    /// A map from `UserContentManagerId` to the `UserContents` for that manager.
    /// Multiple `WebView`s can share the same `UserContentManager` and any mutations
    /// to the `UserContents` need to be forwared to all the `ScriptThread`s that host
    /// the relevant `WebView`.
    pub(crate) user_contents_for_manager_id: FxHashMap<UserContentManagerId, UserContents>,

    /// Whether Servo is online or not. This is controlled by the embedder.
    online: bool,
}

/// State needed to construct a constellation.
pub struct InitialConstellationState {
    /// A channel through which messages can be sent to the embedder. This is not used by the `Constellation`
    /// itself but only needed to create an `EventLoop`.
    /// Messages from the `Constellation` to the embedder are sent using the `constellation_to_embedder_proxy`
    pub embedder_proxy: EmbedderProxy,

    /// A channel through which messages can be sent to the embedder.
    pub constellation_to_embedder_proxy: GenericEmbedderProxy<ConstellationToEmbedderMsg>,

    /// A channel through which messages can be sent to `Paint` in-process.
    pub paint_proxy: PaintProxy,

    /// A channel to the developer tools, if applicable.
    #[cfg(feature = "devtools")]
    pub devtools_sender: Option<Sender<DevtoolsControlMsg>>,

    /// A channel to the bluetooth thread.
    #[cfg(feature = "bluetooth")]
    pub bluetooth_thread: GenericSender<BluetoothRequest>,

    /// The [`ImageCodec`] to use when creating new image caches.
    pub image_codec: Arc<dyn ImageCodec>,

    /// A proxy to the `SystemFontService` which manages the list of system fonts.
    pub system_font_service: Arc<SystemFontServiceProxy>,

    /// A channel to the resource thread.
    pub public_resource_threads: ResourceThreads,

    /// A channel to the resource thread.
    pub private_resource_threads: ResourceThreads,

    /// A channel to the storage thread.
    pub public_storage_threads: StorageThreads,

    /// A channel to the storage thread.
    pub private_storage_threads: StorageThreads,

    /// Where the embedder's managers read the threads of the current private session.
    pub private_session_threads: PrivateSessionThreads,

    /// Starts the threads of a new private session.
    pub new_private_session_threads: NewPrivateSessionThreads,

    /// A channel to the time profiler thread.
    pub time_profiler_chan: time::ProfilerChan,

    /// A channel to the memory profiler thread.
    pub mem_profiler_chan: mem::ProfilerChan,

    /// A [`WebRenderExternalImageIdManager`] used to lazily start up the WebGPU threads.
    pub webrender_external_image_id_manager: WebRenderExternalImageIdManager,

    /// Entry point to create and get channels to a WebGLThread.
    #[cfg(feature = "webgl")]
    pub webgl_threads: Option<servo_canvas_traits::webgl::WebGLThreads>,

    /// The XR device registry
    pub webxr_registry: Option<webxr_api::Registry>,

    #[cfg(feature = "webgpu")]
    pub wgpu_image_map: WebGpuExternalImageMap,

    /// A list of URLs that can access privileged internal APIs.
    pub privileged_urls: Vec<ServoUrl>,

    /// Whether no proxy is set.
    pub connection_is_direct: bool,

    /// The async runtime.
    pub async_runtime: Box<dyn AsyncRuntime>,

    /// The wake lock provider for acquiring and releasing OS-level screen wake locks.
    pub wake_lock_provider: Box<dyn WakeLockDelegate>,

    /// Where compilers of WebAssembly modules are asked for, if WebAssembly is on (issue #1990).
    #[cfg(feature = "multiprocess")]
    pub wasm_compiler: Option<GenericSender<CompilerRequest>>,

    /// What media processes are started with, if content processes are to have them.
    #[cfg(feature = "multiprocess")]
    pub media_process: Option<MediaProcessSetup>,
}

/// The number of warnings to include in each crash report.
const WARNINGS_BUFFER_SIZE: usize = 32;

/// The channel on which the thread `what` says that it has left, or `None`, with a line in the log.
fn exit_channel(what: &str) -> Option<(GenericSender<()>, GenericReceiver<()>)> {
    let channel = generic_channel::channel();
    if channel.is_none() {
        warn!("The {what} thread is not told to exit: no channel could be made");
    }
    channel
}

/// How long a quit waits for the storage threads, all of them together. One that has not answered
/// by then is left behind.
const STORAGE_EXIT_WAIT: Duration = Duration::from_secs(5);

/// Wait for the thread `what` until `deadline`, if it was told to leave.
fn wait_for_exit(
    what: &str,
    channel: Option<(GenericSender<()>, GenericReceiver<()>)>,
    deadline: Instant,
) {
    if let Some((sender, receiver)) = channel {
        // So that a thread that has gone without an answer is not waited for.
        drop(sender);
        // Past the deadline an answer that is already there is still taken.
        let left = deadline.saturating_duration_since(Instant::now());
        if receiver.try_recv_timeout(left).is_err() {
            warn!("Exit {what} thread failed");
        }
    }
}

/// How long a quit waits for the pages to run their last handlers and end. More than
/// `EXIT_COMPONENT_WAIT`, after which the hang monitor ends scripts that still run and their
/// synchronous requests; what it cannot end is left behind after this time.
const QUIT_WAIT: Duration = Duration::from_secs(10);

impl<STF, SWF> Constellation<STF, SWF>
where
    STF: ScriptThreadFactory,
    SWF: ServiceWorkerManagerFactory,
{
    /// Create a new constellation thread.
    #[servo_tracing::instrument(skip(state, layout_factory))]
    pub fn start(
        embedder_to_constellation_receiver: Receiver<EmbedderToConstellationMessage>,
        state: InitialConstellationState,
        layout_factory: Arc<dyn LayoutFactory>,
        random_pipeline_closure_probability: Option<f32>,
        random_pipeline_closure_seed: Option<usize>,
        hard_fail: bool,
    ) {
        thread::Builder::new()
            .name("Constellation".to_owned())
            .spawn(move || {
                servo_base::threadboost::boost_thread(ThreadPriority::Elevated, BoostAffinity::Boost);
                let (script_ipc_sender, script_ipc_receiver) =
                    generic_channel::channel().expect("ipc channel failure");
                let script_receiver =
                    route_for_processes(script_ipc_receiver, opts::get().multiprocess)
                        .expect("a thread to read a channel");

                let (namespace_ipc_sender, namespace_ipc_receiver) =
                    generic_channel::channel().expect("ipc channel failure");
                let namespace_receiver = namespace_ipc_receiver.route_preserving_errors();
                #[cfg(feature = "multiprocess")]
                let (process_namespace_sender, process_namespace_receiver) =
                    queue_for_processes();

                #[cfg(feature = "multiprocess")]
                let (media_ipc_sender, media_ipc_receiver) =
                    generic_channel::channel().expect("ipc channel failure");
                #[cfg(feature = "multiprocess")]
                let media_receiver =
                    route_for_processes(media_ipc_receiver, opts::get().multiprocess)
                        .expect("a thread to read a channel");

                #[cfg(feature = "multiprocess")]
                let (redirect_sender, redirect_receiver) = unbounded();

                let (background_hang_monitor_ipc_sender, background_hang_monitor_ipc_receiver) =
                    generic_channel::channel().expect("ipc channel failure");
                let background_hang_monitor_receiver =
                    route_for_processes(background_hang_monitor_ipc_receiver, opts::get().multiprocess)
                        .expect("a thread to read a channel");

                let (sw_manager_sender, sw_manager_receiver) =
                    service_worker_manager_channel(opts::get().multiprocess)
                        .expect("a channel for service worker managers");
                let (private_sw_manager_sender, private_sw_manager_receiver) =
                    service_worker_manager_channel(opts::get().multiprocess)
                        .expect("a channel for service worker managers");
                let (shared_worker_exit_sender, shared_worker_exit_receiver) = unbounded();

                // If we are in multiprocess mode,
                // a dedicated per-process hang monitor will be initialized later inside the content process.
                // See run_content_process in servo/lib.rs

                let (
                    background_monitor_register,
                    background_monitor_register_join_handle,
                    background_monitor_control_sender
                ) = if opts::get().multiprocess {
                    (None, None, None)
                } else {
                    let (
                        background_hang_monitor_control_ipc_sender,
                        background_hang_monitor_control_ipc_receiver,
                    ) = generic_channel::channel().expect("ipc channel failure");
                    let (register, join_handle) = HangMonitorRegister::init(
                        background_hang_monitor_ipc_sender.clone(),
                        background_hang_monitor_control_ipc_receiver,
                        opts::get().background_hang_monitor,
                    );
                    (
                        Some(register),
                        Some(join_handle),
                        Some(background_hang_monitor_control_ipc_sender),
                    )
                };

                PipelineNamespace::install(CONSTELLATION_PIPELINE_NAMESPACE_ID);

                #[cfg(feature = "webgpu")]
                let webrender_wgpu = WebRenderWGPU {
                    webrender_external_image_id_manager: state.webrender_external_image_id_manager,
                    wgpu_image_map: state.wgpu_image_map,
                };

                let broken_image_icon_data = resources::read_bytes(Resource::BrokenImageIcon);

                // Every page is noted as it is made (`net_traits::third_party`).
                third_party::every_page_is_noted();

                let mut constellation: Constellation<STF, SWF> = Constellation {
                    event_loops: Default::default(),
                    sw_manager_sender,
                    sw_manager_receiver,
                    private_sw_manager_sender,
                    private_sw_manager_receiver,
                    shared_worker_managers: Default::default(),
                    shared_worker_manager_hosts: HashMap::new(),
                    #[cfg(feature = "multiprocess")]
                    shared_worker_channels: HashMap::new(),
                    shared_worker_exit_sender,
                    shared_worker_exit_receiver,
                    shared_worker_owner_activity: Default::default(),
                    shared_worker_has_loading_document: false,
                    service_workers_pending_update: Default::default(),
                    namespace_receiver,
                    namespace_ipc_sender,
                    new_page_with_manual_scroll: None,
                    #[cfg(feature = "multiprocess")]
                    redirect_receiver,
                    #[cfg(feature = "multiprocess")]
                    redirect_sender,
                    #[cfg(feature = "multiprocess")]
                    process_namespace_receiver,
                    #[cfg(feature = "multiprocess")]
                    process_namespace_sender,
                    #[cfg(feature = "multiprocess")]
                    media_receiver,
                    #[cfg(feature = "multiprocess")]
                    media_ipc_sender,
                    #[cfg(feature = "multiprocess")]
                    media_process: state.media_process,
                    #[cfg(feature = "multiprocess")]
                    wasm_compiler: state.wasm_compiler,
                    #[cfg(feature = "multiprocess")]
                    media_processes: Default::default(),
                    script_sender: script_ipc_sender,
                    background_hang_monitor_sender: background_hang_monitor_ipc_sender,
                    background_hang_monitor_receiver,
                    background_monitor_register,
                    background_monitor_register_join_handle,
                    background_monitor_control_sender,
                    script_receiver,
                    embedder_to_constellation_receiver,
                    layout_factory,
                    embedder_proxy: state.embedder_proxy,
                    constellation_to_embedder_proxy: state.constellation_to_embedder_proxy,
                    paint_proxy: state.paint_proxy,
                    webviews: Default::default(),
                    #[cfg(feature = "devtools")]
                    devtools_sender: state.devtools_sender,
                    #[cfg(feature = "devtools")]
                    script_to_devtools_callback: Default::default(),
                    #[cfg(feature = "bluetooth")]
                    bluetooth_ipc_sender: state.bluetooth_thread,
                    public_resource_threads: state.public_resource_threads,
                    private_resource_threads: state.private_resource_threads,
                    public_storage_threads: state.public_storage_threads,
                    private_storage_threads: state.private_storage_threads,
                    private_session: 0,
                    private_session_missing: false,
                    private_session_threads: state.private_session_threads,
                    new_private_session_threads: state.new_private_session_threads,
                    ended_private_sessions: Vec::new(),
                    system_font_service: state.system_font_service,
                    sw_managers: Default::default(),
                    message_ports: Default::default(),
                    #[cfg(feature = "multiprocess")]
                    orphaned_ports: Default::default(),
                    message_port_routers: Default::default(),
                    #[cfg(feature = "multiprocess")]
                    message_port_router_loops: Default::default(),
                    broadcast_channels: Default::default(),
                    pipeline_interests: Default::default(),
                    pipelines: Default::default(),
                    origins_in_tabs: Default::default(),
                    worker_animation_frame_providers: Default::default(),
                    browsing_contexts: Default::default(),
                    next_pipeline_namespace_id: Cell::new(FIRST_CONTENT_PIPELINE_NAMESPACE_ID),
                    time_profiler_chan: state.time_profiler_chan,
                    mem_profiler_chan: state.mem_profiler_chan.clone(),
                    phantom: PhantomData,
                    webdriver_load_status_senders: Default::default(),
                    webdriver_navigating_webviews: Default::default(),
                    #[cfg(feature = "webgpu")]
                    webrender_wgpu,
                    shutting_down: false,
                    quit_deadline: None,
                    gave_up_on_pages: false,
                    room_for_scripts: RoomForScripts::default(),
                    handled_warnings: VecDeque::new(),
                    random_pipeline_closure: random_pipeline_closure_probability.map(|probability| {
                        let rng = random_pipeline_closure_seed
                            .map(|seed| SmallRng::seed_from_u64(seed as u64))
                            .unwrap_or_else(make_rng);
                        warn!("Randomly closing pipelines using seed {random_pipeline_closure_seed:?}.");
                        (rng, probability)
                    }),
                    #[cfg(feature = "webgl")]
                    webgl_threads: state.webgl_threads,
                    webxr_registry: state.webxr_registry,
                    canvas: OnceCell::new(),
                    pending_approval_navigations: Default::default(),
                    asked_frame_loads: Default::default(),
                    last_frame_request: 0,
                    last_navigation_request: Default::default(),
                    reloads_asked_for: Default::default(),
                    pages_left: 0,
                    stopping: Default::default(),
                    pending_javascript_evaluations: Default::default(),
                    pending_pdfs: Default::default(),
                    pressed_mouse_buttons: MouseButtons::empty(),
                    active_keyboard_modifiers: Modifiers::empty(),
                    hard_fail,
                    active_media_session: None,
                    screen_wake_lock_holders: HashSet::new(),
                    wake_lock_provider: state.wake_lock_provider,
                    #[cfg(feature = "multiprocess")]
                    broken_image_icon_data: broken_image_icon_data.clone(),
                    #[cfg(feature = "multiprocess")]
                    process_manager: crate::process_manager::ProcessManager::new(state.mem_profiler_chan),
                    async_runtime: state.async_runtime,
                    event_loop_join_handles: Default::default(),
                    privileged_urls: state.privileged_urls,
                    connection_is_direct: state.connection_is_direct,
                    image_cache_factory: Arc::new(ImageCacheFactoryImpl::new(
                        state.image_codec.clone(),
                        broken_image_icon_data,
                    )),
                    user_contents_for_manager_id: Default::default(),
                    // Servo is online by default.
                    online: true,
                };

                constellation.run();
            })
            .expect("Thread spawning failed");
    }

    /// Whether or not the embedder has put Servo in online mode or offline mode.
    pub(crate) fn online(&self) -> bool {
        self.online
    }

    /// What the constellation holds that grows with the pages that a session has seen.
    fn collect_memory_report(&self, sender: mem::ReportsChan) {
        mem::perform_memory_report(|ops| {
            let mut reports = vec![mem::Report {
                path: profile_traits::path!["constellation", "session-history"],
                kind: mem::ReportKind::ExplicitJemallocHeapSize,
                size: self
                    .webviews
                    .values()
                    .map(|webview| webview.session_history.size(ops))
                    .sum(),
            }];
            #[cfg(feature = "multiprocess")]
            reports.push(mem::Report {
                path: profile_traits::path!["preck-broker", "noted-requests"],
                kind: mem::ReportKind::ExplicitJemallocHeapSize,
                size: self
                    .process_records()
                    .map(|record| record.noted_requests_size())
                    .sum(),
            });
            sender.send(mem::ProcessReports::new(reports));
        });
    }

    fn event_loops(&self) -> Vec<Rc<EventLoop>> {
        self.event_loops
            .iter()
            .filter_map(|weak_event_loop| weak_event_loop.upgrade())
            .collect()
    }

    pub(crate) fn add_event_loop(&mut self, event_loop: &Rc<EventLoop>) {
        self.event_loops.push(Rc::downgrade(event_loop));
    }

    pub(crate) fn add_event_loop_join_handle(&mut self, join_handle: JoinHandle<()>) {
        self.event_loop_join_handles.push(join_handle);
    }

    /// Tells each event loop with a page of a `WebView` which WebGL contexts of that `WebView`
    /// are lost.
    fn handle_webgl_contexts_lost(&self, contexts: Vec<(WebViewId, u64)>) {
        let mut of_webview: FxHashMap<WebViewId, Vec<u64>> = FxHashMap::default();
        for (webview_id, context) in contexts {
            of_webview.entry(webview_id).or_default().push(context);
        }
        for (webview_id, contexts) in of_webview {
            let mut told = FxHashSet::default();
            for pipeline in self.pipelines.values() {
                if pipeline.webview_id != webview_id || !told.insert(pipeline.event_loop.id()) {
                    continue;
                }
                let message = ScriptThreadMessage::LoseWebGLContexts(contexts.clone());
                if let Err(error) = pipeline.event_loop.send(message) {
                    warn!("Could not tell an event loop about lost WebGL contexts: {error}");
                }
            }
        }
    }

    fn clean_up_finished_script_event_loops(&mut self) {
        self.event_loop_join_handles
            .retain(|join_handle| !join_handle.is_finished());
        self.event_loops
            .retain(|event_loop| event_loop.upgrade().is_some());
    }

    /// The main event loop for the constellation.
    fn run(&mut self) {
        while !self.shutting_down ||
            !self.pipelines.is_empty() ||
            !self.shared_worker_manager_hosts.is_empty()
        {
            if self
                .quit_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
            {
                warn!(
                    "Quitting without {} pipelines, which did not end within {QUIT_WAIT:?}",
                    self.pipelines.len()
                );
                self.gave_up_on_pages = true;
                break;
            }
            // Randomly close a pipeline if --random-pipeline-closure-probability is set
            // This is for testing the hardening of the constellation.
            self.maybe_close_random_pipeline();
            self.handle_request();
            self.settle_room_for_scripts();
            self.finish_completed_session_history_traversal_requests();
            self.report_pending_loads();
            self.update_shared_worker_lifetimes();
            self.end_unneeded_shared_worker_managers();
            self.clean_up_finished_script_event_loops();
            self.retire_ended_private_sessions();
        }
        self.handle_shutdown();

        if !opts::get().multiprocess {
            style::global_style_data::StyleThreadPool::shutdown();
        }

        // Shut down the `FetchThread` if it has been started at any time.
        FetchThread::exit();

        // Note: the last thing the constellation does, is asking the embedder to
        // shut down. This helps ensure we've shut down all our internal threads before
        // de-initializing Servo (see the `thread_count` warning on MacOS).
        debug!("Asking embedding layer to complete shutdown.");
        self.constellation_to_embedder_proxy
            .send(ConstellationToEmbedderMsg::ShutdownComplete);
    }

    /// Helper that sends a message to the event loop of a given pipeline, logging the
    /// given failure message and returning `false` on failure.
    fn send_message_to_pipeline(
        &mut self,
        pipeline_id: PipelineId,
        message: ScriptThreadMessage,
        failure_message: &str,
    ) -> bool {
        let result = match self.pipelines.get(&pipeline_id) {
            Some(pipeline) => pipeline.event_loop.send(message),
            None => {
                warn!("{pipeline_id}: {failure_message}");
                return false;
            },
        };
        if let Err(err) = result {
            self.handle_send_error(pipeline_id, err);
        }
        true
    }

    /// Generate a new pipeline id namespace. `None` when the 32-bit counter is used up: a number
    /// is never given twice, and none is given then (check 31 holds a process to a rate at which
    /// this takes years; it is the second guard).
    pub(crate) fn next_pipeline_namespace_id(&self) -> Option<PipelineNamespaceId> {
        let pipeline_namespace_id = self.next_pipeline_namespace_id.get();
        let next = pipeline_namespace_id.0.checked_add(1)?;
        self.next_pipeline_namespace_id
            .set(PipelineNamespaceId(next));
        Some(pipeline_namespace_id)
    }

    fn browsing_context_group_for_webview_id(
        &self,
        webview_id: &WebViewId,
    ) -> Option<Rc<RefCell<BrowsingContextGroup>>> {
        self.webviews
            .get(webview_id)
            .map(ConstellationWebView::browsing_context_group)
    }

    fn get_event_loop(
        &self,
        host: &Host,
        webview_id: &WebViewId,
    ) -> Result<Weak<EventLoop>, &'static str> {
        let Some(browsing_context_group) = self.browsing_context_group_for_webview_id(webview_id)
        else {
            return Err("Trying to get an event-loop for an unknown WebView");
        };
        browsing_context_group
            .borrow()
            .event_loops
            .get(host)
            .ok_or("Trying to get an event-loop from an unknown browsing context group")
            .cloned()
    }

    fn set_event_loop(&mut self, event_loop: &Rc<EventLoop>, host: Host, webview_id: &WebViewId) {
        let Some(browsing_context_group) = self.browsing_context_group_for_webview_id(webview_id)
        else {
            return warn!("Trying to add an event loop to an unknown WebView ({webview_id})");
        };

        if browsing_context_group
            .borrow_mut()
            .event_loops
            .insert(host, Rc::downgrade(event_loop))
            .is_some_and(|old_event_loop| old_event_loop.strong_count() != 0)
        {
            warn!("Double-setting an event loop for a site in {webview_id:?}");
        }
    }

    fn get_event_loop_for_new_pipeline(
        &self,
        load_data: &LoadData,
        webview_id: WebViewId,
        registered_domain: &Option<Host>,
    ) -> Option<Rc<EventLoop>> {
        // Never reuse an existing EventLoop when requesting a sandboxed origin.
        if load_data
            .creation_sandboxing_flag_set
            .contains(SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG)
        {
            return None;
        }

        // If this is an about:blank or about:srcdoc load, it must share the creator's
        // event loop. This must match the logic in the ScriptThread when determining
        // the proper origin. The parent's event loop is not taken for being the parent's:
        // a frame of another site that goes to `about:blank` must stay out of it.
        if load_data.url.matches_about_blank() || load_data.url.is_about_srcdoc() {
            if let Some(creator) = load_data
                .creator_pipeline_id
                .and_then(|pipeline_id| self.pipelines.get(&pipeline_id))
            {
                return Some(creator.event_loop.clone());
            }

            // The creator is gone (Back to a page that another one made). The new page has
            // the origin that asked for it, so it belongs to the event loop of that site.
            let LoadOrigin::Script(ref initiator) = load_data.load_origin else {
                return None;
            };
            let origin = ServoUrl::parse(&initiator.immutable().ascii_serialization()).ok()?;
            return self
                .get_event_loop(&registered_domain_name(&origin)?, &webview_id)
                .ok()?
                .upgrade();
        }

        self.get_event_loop(registered_domain.as_ref()?, &webview_id)
            .ok()?
            .upgrade()
    }

    fn get_or_create_event_loop_for_new_pipeline(
        &mut self,
        webview_id: WebViewId,
        load_data: &LoadData,
        is_private: bool,
    ) -> Result<Rc<EventLoop>, SendError> {
        let registered_domain_name = if load_data
            .creation_sandboxing_flag_set
            .contains(SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG)
        {
            None
        } else {
            registered_domain_name(&load_data.url)
        };

        if let Some(event_loop) =
            self.get_event_loop_for_new_pipeline(load_data, webview_id, &registered_domain_name)
        {
            return Ok(event_loop);
        }

        let share = self.compile_share_of(webview_id);
        let event_loop = EventLoop::spawn(self, is_private, share)?;
        if let Some(registered_domain_name) = registered_domain_name {
            self.set_event_loop(&event_loop, registered_domain_name, &webview_id);
        }
        Ok(event_loop)
    }

    /// Whose turn the WebAssembly compiles of the pages of `webview_id` are (issue #2070).
    fn compile_share_of(&self, webview_id: WebViewId) -> u64 {
        self.webviews
            .get(&webview_id)
            .map_or(0, |webview| webview.compile_share)
    }

    /// What `pipeline_id`, a page that uses the worker manager of `origin`, claims of that
    /// manager's compiles: nothing unless its tab's own page is of the manager's site.
    fn manager_claim_of(
        &self,
        pipeline_id: PipelineId,
        origin: &ImmutableOrigin,
    ) -> Option<(ManagerClaim, WebViewId, u64)> {
        let pipeline = self.pipelines.get(&pipeline_id)?;
        let webview = self.webviews.get(&pipeline.webview_id)?;
        let top_level = BrowsingContextId::from(pipeline.webview_id);
        let tab_page = if pipeline.browsing_context_id == top_level {
            pipeline
        } else {
            self.ancestor_pipelines_of_browsing_context_iter(pipeline.browsing_context_id)
                .last()
                .filter(|ancestor| ancestor.browsing_context_id == top_level)?
        };
        if !is_same_site(&tab_page.origin(), origin) {
            return None;
        }
        let claim = if webview.opened_by_page {
            ManagerClaim::OpenedTabOfItsSite
        } else {
            ManagerClaim::PersonsTabOfItsSite
        };
        Some((claim, pipeline.webview_id, webview.compile_share))
    }

    /// Whether the tab that holds a worker manager's share is closed, or now shows a page of
    /// another site than the manager's.
    fn manager_holder_left(&self, holder: Option<WebViewId>, origin: &ImmutableOrigin) -> bool {
        holder.is_some_and(|webview_id| {
            !self
                .browsing_contexts
                .get(&BrowsingContextId::from(webview_id))
                .and_then(|context| self.pipelines.get(&context.pipeline_id))
                .is_some_and(|page| is_same_site(&page.origin(), origin))
        })
    }

    /// The name that `webview_id` was opened under with `noopener`, while it still shows the
    /// blank page that it began with.
    fn name_for_first_page(&self, webview_id: WebViewId) -> Option<String> {
        let opened = self
            .webviews
            .get(&webview_id)?
            .opened_with_noopener
            .as_ref()?;
        let shown = self
            .browsing_contexts
            .get(&BrowsingContextId::from(webview_id))?
            .pipeline_id;
        (shown == opened.blank)
            .then(|| opened.name.clone())
            .flatten()
    }

    /// Helper function for creating a pipeline
    #[expect(clippy::too_many_arguments)]
    fn new_pipeline(
        &mut self,
        new_pipeline_id: PipelineId,
        browsing_context_id: BrowsingContextId,
        webview_id: WebViewId,
        parent_pipeline_id: Option<PipelineId>,
        opener: Option<BrowsingContextId>,
        initial_viewport_details: ViewportDetails,
        // TODO: we have to provide ownership of the LoadData
        // here, because it will be send on an ipc channel,
        // and ipc channels take onership of their data.
        // https://github.com/servo/ipc-channel/issues/138
        mut load_data: LoadData,
        is_private: bool,
        mut target_snapshot_params: TargetSnapshotParams,
        mut name: Option<String>,
        // Set for a page that is made in another browsing context group than its tab's, in an
        // event loop of its own.
        other_group: Option<&Rc<RefCell<BrowsingContextGroup>>>,
        // The state of the history entry, for a page that history loads again.
        history_state: Option<RestoredHistoryState>,
        // A redirect to another site that the page follows in place of fetching its address
        // (issue #941).
        redirect: Option<PendingRedirect>,
    ) {
        if self.shutting_down {
            return;
        }

        debug!("Creating new pipeline ({new_pipeline_id:?}) in {browsing_context_id}");
        let (webview_hidden, webview_state) = {
            let Some(webview) = self.webviews.get(&webview_id) else {
                warn!("Tried to create Pipeline for unknown WebViewId: {webview_id:?}");
                return;
            };
            (webview.hidden(), webview.state())
        };
        // The first page after the blank one of a window that was opened with `noopener` has no
        // other way to get the window's name.
        if parent_pipeline_id.is_none() {
            name = name.or_else(|| self.name_for_first_page(webview_id));
        }

        // A frame's page has no fewer limits than the page that embeds the frame, whatever
        // that page's process states. Which page that is, the frame's context says. This comes
        // before the choice of the event loop, which goes by the flags of the load.
        if let Some(parent) = self
            .browsing_contexts
            .get(&browsing_context_id)
            .and_then(|context| context.parent_pipeline_id)
        {
            sandbox_limits::add_to_nested_load(
                self.sandboxing_flags_of(parent),
                &mut load_data.creation_sandboxing_flag_set,
                &mut target_snapshot_params.sandboxing_flags,
            );
        }
        let sandboxing_flags = target_snapshot_params.sandboxing_flags;

        let compile_share = self.compile_share_of(webview_id);
        let event_loop = match other_group {
            Some(group) => {
                EventLoop::spawn(self, is_private, compile_share).inspect(|event_loop| {
                    group.borrow_mut().add_event_loop(event_loop, &load_data);
                })
            },
            None => {
                self.get_or_create_event_loop_for_new_pipeline(webview_id, &load_data, is_private)
            },
        };
        let event_loop = match event_loop {
            Ok(event_loop) => event_loop,
            Err(error) => {
                // There is no pipeline yet, so `handle_send_error` would ignore this. The page
                // cannot run without an event loop, and a crash page would need one too, so
                // all that can be done is to tell the embedder.
                error!("Could not start an event loop for {webview_id:?}: {error}");
                self.constellation_to_embedder_proxy
                    .send(ConstellationToEmbedderMsg::Panic(
                        webview_id,
                        format!("Could not start a content process ({error})"),
                        None,
                    ));
                return;
            },
        };

        // The parent's display lists may embed the page. Which page is the parent is what the
        // constellation knows of the frame, not what the message that started the load says.
        let parent = self
            .browsing_contexts
            .get(&browsing_context_id)
            .and_then(|browsing_context| browsing_context.parent_pipeline_id);
        self.place_page(parent, new_pipeline_id, webview_id);
        // A frame that is navigated to a blank page: its parent may `document.open()` it.
        if let Some(parent) = parent {
            event_loop.note_blank_page(
                new_pipeline_id,
                parent,
                &load_data,
                load_data.creation_sandboxing_flag_set | sandboxing_flags,
            );
        }

        // The process of this event loop now holds this page's site (and a file: page, if it is
        // one). It is recorded before the pipeline is sent, so that what the page asks for first
        // is already allowed (docs/design/process-broker.md).
        event_loop.hold_url(&load_data.url);
        // It is also named for this pipeline: the one navigation that the page makes for itself is
        // the only one that the process is given an address for (check 8, a name is used up).
        match &redirect {
            Some(redirect) => event_loop.name_redirect(new_pipeline_id, &load_data, redirect),
            None => event_loop.name_page(new_pipeline_id, &load_data),
        }
        // If another process made this page's number (an iframe of another site), that process
        // may no longer speak for it.
        #[cfg(feature = "multiprocess")]
        self.pipeline_is_of_one_process(new_pipeline_id, &event_loop);

        let user_content_manager_id = self
            .webviews
            .get(&webview_id)
            .and_then(|webview| webview.user_content_manager_id);

        // Before the page is sent: the network judges its requests by this.
        let above = Box::new(match (parent, &load_data.site_above) {
            (None, Some(site)) => Above::SeveralSites(site.clone()),
            _ => self.above_a_page_in(parent),
        });
        third_party::note_page(new_pipeline_id, (*above).clone(), is_private);
        // A content process is not given the list of excepted sites, only the answer for this
        // page. With one process the list is read where it is, so that a change holds at once.
        let excepted = opts::get().multiprocess && !is_private && third_party::excepts(&above);

        let new_pipeline_info = NewPipelineInfo {
            above,
            excepted,
            webview_state,
            parent_info: parent_pipeline_id,
            new_pipeline_id,
            browsing_context_id,
            opener,
            load_data,
            viewport_details: initial_viewport_details,
            user_content_manager_id,
            webview_hidden,
            target_snapshot_params,
            frame_name: name,
            history_state,
            manual_scroll_restoration: self.new_page_with_manual_scroll.take() ==
                Some(new_pipeline_id),
            redirect: redirect.map(Box::new),
        };
        let is_in_its_tab = self.a_new_page_belongs_to_its_tab(parent_pipeline_id);
        let pipeline = match Pipeline::spawn(
            new_pipeline_info,
            event_loop,
            self,
            webview_hidden,
            is_in_its_tab,
        ) {
            Ok(pipeline) => pipeline,
            Err(error) => return self.handle_send_error(new_pipeline_id, error),
        };

        assert!(!self.pipelines.contains_key(&new_pipeline_id));
        self.pipelines.insert(new_pipeline_id, pipeline);
        self.tell_storage_of_tabs(is_private);
    }

    /// Tells the storage threads of one kind of page which origins have a document in a tab, if
    /// that has changed: their sites are not deleted to make room.
    fn tell_storage_of_tabs(&mut self, is_private: bool) {
        let origins: BTreeSet<String> = self
            .pipelines
            .values()
            .filter(|pipeline| pipeline.event_loop.is_private() == is_private)
            .filter(|pipeline| !pipeline.left_its_tab)
            .map(|pipeline| pipeline.origin())
            .filter(|origin| origin.is_tuple())
            .map(|origin| origin.ascii_serialization().into_owned())
            .collect();
        let told = &mut self.origins_in_tabs[usize::from(is_private)];
        if *told == origins {
            return;
        }
        let threads = if is_private {
            &self.private_storage_threads
        } else {
            &self.public_storage_threads
        };
        threads.tell_of_origins_in_tabs(origins.iter().cloned().collect());
        *told = origins;
    }

    /// The page `page` is made in `webview_id`, in a frame of `parent` if there is one: tell the
    /// processes, before any of them holds `page` (docs/design/process-broker.md, check 18).
    fn place_page(&self, parent: Option<PipelineId>, page: PipelineId, webview_id: WebViewId) {
        let parent = parent
            .and_then(|parent| self.pipelines.get(&parent))
            .filter(|parent| parent.webview_id == webview_id)
            .map(|parent| (&*parent.event_loop, parent.id));
        place_page(&self.event_loops(), parent, page);
    }

    /// Get an iterator for the fully active browsing contexts in a subtree.
    fn fully_active_descendant_browsing_contexts_iter(
        &self,
        browsing_context_id: BrowsingContextId,
    ) -> FullyActiveBrowsingContextsIterator<'_> {
        FullyActiveBrowsingContextsIterator::new(
            browsing_context_id,
            &self.browsing_contexts,
            &self.pipelines,
        )
    }

    /// Get an iterator for the fully active browsing contexts in a tree.
    fn fully_active_browsing_contexts_iter(
        &self,
        webview_id: WebViewId,
    ) -> FullyActiveBrowsingContextsIterator<'_> {
        self.fully_active_descendant_browsing_contexts_iter(BrowsingContextId::from(webview_id))
    }

    /// Enumerate the specified browsing context's ancestor pipelines up to
    /// the top-level pipeline.
    fn ancestor_pipelines_of_browsing_context_iter(
        &self,
        browsing_context_id: BrowsingContextId,
    ) -> impl Iterator<Item = &Pipeline> + '_ {
        let mut state: Option<PipelineId> = self
            .browsing_contexts
            .get(&browsing_context_id)
            .and_then(|browsing_context| browsing_context.parent_pipeline_id);
        std::iter::from_fn(move || {
            if let Some(pipeline_id) = state {
                let pipeline = self.pipelines.get(&pipeline_id)?;
                let browsing_context = self.browsing_contexts.get(&pipeline.browsing_context_id)?;
                state = browsing_context.parent_pipeline_id;
                Some(pipeline)
            } else {
                None
            }
        })
    }

    /// Enumerate the specified browsing context's ancestor-or-self pipelines up
    /// to the top-level pipeline.
    fn ancestor_or_self_pipelines_of_browsing_context_iter(
        &self,
        browsing_context_id: BrowsingContextId,
    ) -> impl Iterator<Item = &Pipeline> + '_ {
        let this_pipeline = self
            .browsing_contexts
            .get(&browsing_context_id)
            .map(|browsing_context| browsing_context.pipeline_id)
            .and_then(|pipeline_id| self.pipelines.get(&pipeline_id));
        this_pipeline
            .into_iter()
            .chain(self.ancestor_pipelines_of_browsing_context_iter(browsing_context_id))
    }

    /// Create a new browsing context and update the internal bookkeeping.
    #[expect(clippy::too_many_arguments)]
    fn new_browsing_context(
        &mut self,
        browsing_context_id: BrowsingContextId,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        parent_pipeline_id: Option<PipelineId>,
        viewport_details: ViewportDetails,
        is_private: bool,
        inherited_secure_context: Option<bool>,
        inherited_upgrade_insecure_navigations_set: HashSet<UpgradeInsecureNavigations>,
    ) {
        debug!("{browsing_context_id}: Creating new browsing context");
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            println!("Adding BrowsingContext for unknown WebView: {webview_id:?}");
            return;
        };

        // Override the viewport details if we have a pending change for that browsing context.
        let viewport_details = webview
            .take_pending_viewport_details(&browsing_context_id)
            .unwrap_or(viewport_details);
        let browsing_context = BrowsingContext::new(
            browsing_context_id,
            webview_id,
            pipeline_id,
            parent_pipeline_id,
            viewport_details,
            is_private,
            inherited_secure_context,
            inherited_upgrade_insecure_navigations_set,
        );
        self.browsing_contexts
            .insert(browsing_context_id, browsing_context);

        // If this context is a nested container, attach it to parent pipeline.
        if let Some(parent_pipeline_id) = parent_pipeline_id &&
            let Some(parent) = self.pipelines.get_mut(&parent_pipeline_id)
        {
            parent.add_child(browsing_context_id);
        }
    }

    /// The tab in front, if it is shown.
    fn shown_front_tab(&self) -> Option<WebViewId> {
        self.room_for_scripts.front.get().filter(|id| {
            self.webviews
                .get(id)
                .is_some_and(|webview| !webview.hidden())
        })
    }

    /// The tab is new, or shown again: it may be the one in front now.
    fn note_shown_tab(&mut self, webview_id: WebViewId, has_focus: bool) {
        let Some(is_private) = self.webviews.get(&webview_id).map(|tab| tab.is_private) else {
            return;
        };
        let front_is_shown = self.shown_front_tab().is_some();
        self.room_for_scripts
            .front
            .show(webview_id, is_private, has_focus, front_is_shown);
    }

    /// Called after every message, so nothing that changes which page is in front can be missed. It costs a few
    /// look-ups.
    fn settle_room_for_scripts(&mut self) {
        let front = self
            .shown_front_tab()
            .filter(|_| !self.shutting_down)
            .and_then(|id| self.browsing_contexts.get(&BrowsingContextId::from(id)))
            .and_then(|context| self.pipelines.get(&context.pipeline_id))
            .map(|pipeline| &pipeline.event_loop);
        self.room_for_scripts.settle(front);
    }

    /// Handles loading pages, navigation, and granting access to `Paint`.
    #[servo_tracing::instrument(skip_all)]
    fn handle_request(&mut self) {
        #[expect(clippy::large_enum_variant)]
        #[derive(Debug)]
        enum Request {
            /// The flag says whether the manager is that of private pages.
            ServiceWorkerManager(ServiceWorkerManagerMsg, bool),
            SharedWorkerManagerExited(ScriptEventLoopId),
            PipelineNamespace(PipelineNamespaceRequest),
            /// The same from a process that has a gate of its own, with its record.
            #[cfg(feature = "multiprocess")]
            ProcessPipelineNamespace(PipelineNamespaceRequest, Arc<preck_broker::ProcessRecord>),
            #[cfg(feature = "multiprocess")]
            MediaProcess(MediaProcessRequest),
            #[cfg(feature = "multiprocess")]
            Redirect(PipelineId, Redirected),
            Script((WebViewId, PipelineId, ScriptToConstellationMessage)),
            BackgroundHangMonitor(HangAlert),
            Embedder(EmbedderToConstellationMessage),
            #[cfg_attr(not(feature = "multiprocess"), expect(unused))]
            RemoveProcess(usize),
        }
        // Get one incoming request.
        // This is one of the few places where `Paint` is
        // allowed to panic. If one of the receiver.recv() calls
        // fails, it is because the matching sender has been
        // reclaimed, but this can't happen in normal execution
        // because the constellation keeps a pointer to the sender,
        // so it should never be reclaimed. A possible scenario in
        // which receiver.recv() fails is if some unsafe code
        // produces undefined behaviour, resulting in the destructor
        // being called. If this happens, there's not much we can do
        // other than panic.
        #[cfg(feature = "multiprocess")]
        self.end_orphaned_ports();
        #[cfg(feature = "multiprocess")]
        let deadline = self
            .orphaned_ports
            .next_due()
            .into_iter()
            .chain(self.quit_deadline)
            .chain(self.room_for_scripts.next_look())
            .min();
        #[cfg(not(feature = "multiprocess"))]
        let deadline = self
            .quit_deadline
            .into_iter()
            .chain(self.room_for_scripts.next_look())
            .min();

        let mut sel = Select::new();
        sel.recv(&self.sw_manager_receiver);
        sel.recv(&self.namespace_receiver);
        sel.recv(&self.script_receiver);
        sel.recv(&self.background_hang_monitor_receiver);
        sel.recv(&self.embedder_to_constellation_receiver);
        sel.recv(&self.shared_worker_exit_receiver);
        sel.recv(&self.private_sw_manager_receiver);

        #[cfg(feature = "multiprocess")]
        sel.recv(&self.media_receiver);
        #[cfg(feature = "multiprocess")]
        sel.recv(&self.redirect_receiver);
        #[cfg(feature = "multiprocess")]
        sel.recv(&self.process_namespace_receiver);

        // The lifelines of the processes come after the receivers above.
        const FIRST_LIFELINE: usize = if cfg!(feature = "multiprocess") {
            10
        } else {
            7
        };
        #[cfg(feature = "multiprocess")]
        self.process_manager.register(&mut sel);

        let request = {
            let oper = {
                let _span = profile_traits::trace_span!("handle_request::select").entered();
                match deadline {
                    None => sel.select(),
                    Some(deadline) => match sel.select_deadline(deadline) {
                        Ok(operation) => operation,
                        Err(_) => return,
                    },
                }
            };
            let index = oper.index();

            match index {
                0 => oper
                    .recv(&self.sw_manager_receiver)
                    .expect("Unexpected service worker manager channel panic in constellation")
                    .map(|message| Request::ServiceWorkerManager(message, false)),
                1 => oper
                    .recv(&self.namespace_receiver)
                    .expect("Unexpected script channel panic in constellation")
                    .map(Request::PipelineNamespace),
                2 => oper
                    .recv(&self.script_receiver)
                    .expect("Unexpected script channel panic in constellation")
                    .map(Request::Script),
                3 => oper
                    .recv(&self.background_hang_monitor_receiver)
                    .expect("Unexpected BHM channel panic in constellation")
                    .map(Request::BackgroundHangMonitor),
                4 => Ok(Request::Embedder(
                    oper.recv(&self.embedder_to_constellation_receiver)
                        .expect("Unexpected embedder channel panic in constellation"),
                )),
                5 => Ok(Request::SharedWorkerManagerExited(
                    oper.recv(&self.shared_worker_exit_receiver)
                        .expect("Unexpected shared worker exit channel disconnect"),
                )),
                6 => oper
                    .recv(&self.private_sw_manager_receiver)
                    .expect("Unexpected service worker manager channel panic in constellation")
                    .map(|message| Request::ServiceWorkerManager(message, true)),
                #[cfg(feature = "multiprocess")]
                7 => oper
                    .recv(&self.media_receiver)
                    .expect("Unexpected media process channel panic in constellation")
                    .map(Request::MediaProcess),
                #[cfg(feature = "multiprocess")]
                8 => {
                    // Taken: its place is free for the process's next one (#719).
                    let (pipeline_id, redirect, _) = oper
                        .recv(&self.redirect_receiver)
                        .expect("The constellation holds a sender of the redirects");
                    Ok(Request::Redirect(pipeline_id, redirect))
                },
                #[cfg(feature = "multiprocess")]
                9 => {
                    let (record, request) = oper
                        .recv(&self.process_namespace_receiver)
                        .expect("Unexpected namespace channel panic in constellation");
                    request.map(|request| Request::ProcessPipelineNamespace(request, record))
                },
                _ => {
                    // A process has ended and has been collected.
                    let process_index = index - FIRST_LIFELINE;
                    #[cfg(feature = "multiprocess")]
                    let _ = oper.recv(self.process_manager.receiver_at(process_index));
                    Ok(Request::RemoveProcess(process_index))
                },
            }
        };

        let request = match request {
            Ok(request) => request,
            Err(err) => return error!("Deserialization failed ({}).", err),
        };

        match request {
            Request::SharedWorkerManagerExited(manager_id) => {
                if let Some(host) = self.shared_worker_manager_hosts.remove(&manager_id) {
                    self.shared_worker_managers
                        .retain(|_, manager| manager.id != manager_id);
                    self.forget_shared_worker_channels();
                    match host {
                        SharedWorkerManagerHost::Thread(handle) => {
                            if handle.join().is_err() {
                                error!("Failed to join SharedWorker manager");
                            }
                        },
                        #[cfg(feature = "multiprocess")]
                        SharedWorkerManagerHost::Process => {},
                    }
                }
            },
            Request::ServiceWorkerManager(message, is_private) => {
                self.handle_request_from_service_worker_manager(message, is_private);
            },
            Request::PipelineNamespace(message) => {
                self.handle_request_for_pipeline_namespace(message, |_| {})
            },
            #[cfg(feature = "multiprocess")]
            Request::ProcessPipelineNamespace(message, record) => self
                .handle_request_for_pipeline_namespace(message, |namespace| {
                    record.note_namespace(namespace)
                }),
            #[cfg(feature = "multiprocess")]
            Request::MediaProcess(message) => self.handle_media_process_request(message),
            #[cfg(feature = "multiprocess")]
            Request::Redirect(pipeline_id, Redirected::Away(redirect)) => {
                self.handle_redirect_to_another_site(pipeline_id, *redirect)
            },
            #[cfg(feature = "multiprocess")]
            Request::Redirect(pipeline_id, Redirected::Within(status)) => {
                // The load of the page is now the request that follows the redirect: what a
                // later redirect or a reload starts from.
                if let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) {
                    follow_redirect(&mut pipeline.load_data, status);
                }
            },
            Request::Embedder(message) => self.handle_request_from_embedder(message),
            Request::Script(message) => {
                self.handle_request_from_script(message);
            },
            Request::BackgroundHangMonitor(message) => {
                self.handle_request_from_background_hang_monitor(message);
            },
            #[cfg(feature = "multiprocess")]
            Request::RemoveProcess(index) => {
                // A content process has ended (the thread of its lifeline collected it). If
                // pages were still running in it, it did not end because they were done.
                match self.process_manager.remove(index) {
                    crate::process_manager::ProcessOwner::ScriptEventLoop(event_loop_id) => {
                        self.media_processes.end(event_loop_id);
                        self.orphan_ports_of(event_loop_id);
                        self.handle_event_loop_lost(
                            event_loop_id,
                            "The content process of this page ended unexpectedly".to_string(),
                        );
                    },
                    crate::process_manager::ProcessOwner::ServiceWorkerManager {
                        key,
                        private_session,
                    } => {
                        // A manager of an ended private session was forgotten with it, and
                        // its key may by now be that of a new manager.
                        if !key.1 || private_session == self.private_session {
                            self.service_workers_pending_update.manager_gone(&key);
                        }
                    },
                }
            },
            #[cfg(not(feature = "multiprocess"))]
            Request::RemoveProcess(_) => {},
        }
    }

    /// A content process asks for a media process, or says that its own is of no more use. The
    /// gate has written the event loop and the number (check 19).
    #[cfg(feature = "multiprocess")]
    fn handle_media_process_request(&mut self, request: MediaProcessRequest) {
        match request {
            MediaProcessRequest::Start {
                event_loop,
                page,
                number,
                reply,
            } => {
                let record = self
                    .event_loops
                    .iter()
                    .filter_map(Weak::upgrade)
                    .find(|live| Some(live.id()) == event_loop)
                    .and_then(|live| live.process_record().cloned());
                // A start that passed the gate just before its process ended may be read
                // after the process's `RemoveProcess`, which would leave a media process that
                // no entry ends.
                let record = record.filter(|record| record.media_start_wanted(number));
                // The page is one that the process holds, so that muting a page mutes it, and
                // one that is open, so that its close ends what is started for it. A pipeline
                // that is closing does not count: its exit ends what the process has for it.
                let held = self
                    .pipelines
                    .values()
                    .filter(|pipeline| Some(pipeline.event_loop.id()) == event_loop)
                    .filter(|pipeline| !pipeline.event_loop.is_closing_pipeline(pipeline.id))
                    .map(|pipeline| pipeline.webview_id);
                let webview =
                    web_view_of_page(page, held, |webview| self.webviews.contains_key(webview));
                match (event_loop, record, webview, &self.media_process) {
                    (Some(event_loop), Some(record), Some(webview), Some(setup)) => self
                        .media_processes
                        .start(event_loop, webview, number, record, setup, reply),
                    // The content process or the page is gone meanwhile.
                    (_, record, ..) => {
                        if let Some(record) = record {
                            record.media_ended(number);
                        }
                        let _ = reply.send(None);
                    },
                }
            },
            MediaProcessRequest::Lost {
                event_loop, number, ..
            } => {
                if let Some(event_loop) = event_loop {
                    self.media_processes.end_lost(event_loop, number);
                }
            },
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_request_for_pipeline_namespace(
        &mut self,
        request: PipelineNamespaceRequest,
        note: impl FnOnce(PipelineNamespaceId),
    ) {
        let PipelineNamespaceRequest(sender) = request;
        match self.next_pipeline_namespace_id() {
            Some(namespace_id) => {
                // Before the answer: the process names numbers of it as soon as it has it.
                note(namespace_id);
                let _ = sender.send(namespace_id);
            },
            None => {
                error!("All the pipeline namespace numbers are used; a request is not answered")
            },
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_request_from_background_hang_monitor(&self, message: HangAlert) {
        // TODO: In case of a permanent hang being reported, add a "kill script" workflow,
        // via the embedder?
        warn!("Component hang alert: {:?}", message);
    }

    fn handle_request_from_service_worker_manager(
        &mut self,
        message: ServiceWorkerManagerMsg,
        is_private: bool,
    ) {
        match message {
            ServiceWorkerManagerMsg::UpdateWorkerState {
                worker_id,
                state,
                origin,
            } => {
                // Continuation of <https://w3c.github.io/ServiceWorker/#update-state-algorithm>
                // Step 4: For each settingsObject of settingsObjects, queue a task on settingsObject’s responsible event loop

                // Note: we need to track queued tasks per worker because of the "Wait for all the tasks queued"
                // happening at Step 21 of <https://w3c.github.io/ServiceWorker/#installation-algorithm>.
                let mut told = Vec::new();
                self.pipelines
                    .values()
                    .filter(|pipeline| {
                        pipeline.origin() == origin &&
                            pipeline.event_loop.is_private() == is_private &&
                            !pipeline
                                .event_loop
                                .is_of_ended_session(self.private_session)
                    })
                    .for_each(|pipeline| {
                        if pipeline
                            .event_loop
                            .send(ScriptThreadMessage::UpdateServiceWorkerState {
                                pipeline_id: pipeline.id,
                                webview_id: pipeline.webview_id,
                                origin: origin.clone(),
                                worker_id,
                                state: state.clone(),
                            })
                            .is_err()
                        {
                            error!(
                                "Failed to send UpdateServiceWorkerState to pipeline {}",
                                pipeline.id
                            );
                        } else {
                            told.push(pipeline.id);
                        }
                    });
                let manager = (origin, is_private);
                if self
                    .service_workers_pending_update
                    .begin(&manager, worker_id, told)
                {
                    self.finish_service_worker_install(&manager, worker_id);
                }
            },
            // Step 7 of <https://w3c.github.io/ServiceWorker/#install>
            ServiceWorkerManagerMsg::UpdateFound {
                registration_id,
                origin,
            } => {
                // Step 7. Let settingsObjects be all environment settings objects
                // whose origin is registration’s scope url’s origin.
                //
                // We implement this by sending out the relevant message to every single globalscope
                // that we know about. For Window and their corresponding DedicatedWorkerGlobalScope,
                // that is done by sending a message to the pipeline.
                //
                // A private page does not hear of an ordinary registration, nor the other way
                // round.
                self.pipelines
                    .values()
                    .filter(|pipeline| {
                        pipeline.origin() == origin &&
                            pipeline.event_loop.is_private() == is_private &&
                            !pipeline
                                .event_loop
                                .is_of_ended_session(self.private_session)
                    })
                    .for_each(|pipeline| {
                        if pipeline
                            .event_loop
                            .send(ScriptThreadMessage::ServiceWorkerUpdateFound {
                                pipeline_id: pipeline.id,
                                registration_id,
                            })
                            .is_err()
                        {
                            error!("Failed to send UpdateFound to pipeline {}", pipeline.id);
                        }
                    });
                // For sharedworkers, that is to send a message to the manager for that particular origin,
                // which then sends the message to each worker.
                if let Some(manager) = self
                    .shared_worker_managers
                    .get(&(origin.clone(), is_private)) &&
                    let Err(error) = manager.sender.send(
                        SharedWorkerManagerMessage::ServiceWorkerUpdateFound(registration_id),
                    )
                {
                    warn!(
                        "Failed to send update found for service worker to SharedWorker manager: {error}"
                    );
                }
                // Lastly we also send a message to each service worker manager for the origin. All globalscopes
                // will receive the message to search for the corresponding registration id.
                if let Some(manager) = self.sw_managers.get(&(origin, is_private)) &&
                    let Err(error) = manager
                        .sender
                        .send(ServiceWorkerMsg::ServiceWorkerUpdateFound(registration_id))
                {
                    error!(
                        "Failed to send ServiceWorkerUpdateFound to ServiceWorker manager: {error}"
                    );
                }
            },
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_request_from_embedder(&mut self, message: EmbedderToConstellationMessage) {
        trace_msg_from_embedder!(message, "{message:?}");
        match message {
            EmbedderToConstellationMessage::Exit => {
                self.handle_exit();
            },
            EmbedderToConstellationMessage::AllowNavigationResponse(
                pipeline_id,
                number,
                allowed,
            ) => {
                self.handle_allow_navigation_response(pipeline_id, number, allowed);
            },
            // Load a new page from a typed url.
            // It replaces a page of the tab that is still pending (self.pending_changes).
            EmbedderToConstellationMessage::LoadUrl(webview_id, url_request) => {
                let mut load_data = LoadData::new_for_new_unrelated_webview(url_request.url);
                load_data.user_navigation = true;

                if !url_request.headers.is_empty() {
                    load_data.headers.extend(url_request.headers);
                }

                let ctx_id = BrowsingContextId::from(webview_id);
                let pipeline_id = match self.browsing_contexts.get(&ctx_id) {
                    Some(ctx) => ctx.pipeline_id,
                    // The first page of the tab is still pending.
                    None => return self.replace_first_page(webview_id, load_data),
                };
                self.forget_reload_asked_for(pipeline_id);
                let cuts_ties = self.leaves_site(webview_id, pipeline_id, &load_data.url);
                // What waits in the history does not follow the newer wish of the person.
                let dropped = self.drop_queued_history_traversals(webview_id);
                // Since this is a top-level load, initiated by the embedder, go straight to load_url,
                // bypassing schedule_navigation.
                self.load_url(
                    webview_id,
                    pipeline_id,
                    load_data,
                    NavigationHistoryBehavior::Push,
                    TargetSnapshotParams::default(),
                    LoadAskedBy::Person,
                    cuts_ties,
                );
                if dropped {
                    // Should the load have started nothing, the page shown keeps its status.
                    self.finish_webview_traversal_if_idle(webview_id);
                }
            },
            // Create a new top level browsing context. Will use response_chan to return
            // the browsing context id.
            EmbedderToConstellationMessage::NewWebView(url, new_webview_details) => {
                self.handle_new_top_level_browsing_context(url, new_webview_details);
            },
            // Close a top level browsing context.
            EmbedderToConstellationMessage::CloseWebView(webview_id) => {
                info!(target: "preck::window", "{webview_id}: the embedder closes it");
                self.stop_event_loops_of_closing_webview(webview_id);
                self.tell_event_loops_of_closed_tab(webview_id);
                self.fire_beforeunload_in_closed_page(webview_id);
                self.handle_close_top_level_browsing_context(webview_id);
            },
            EmbedderToConstellationMessage::SetWebViewMuted(webview_id, muted) => {
                // Nothing is kept for a web view that is closed.
                #[cfg(feature = "multiprocess")]
                if self.webviews.contains_key(&webview_id) {
                    self.media_processes.set_muted(webview_id, muted);
                }
                #[cfg(not(feature = "multiprocess"))]
                let _ = (webview_id, muted);
            },
            EmbedderToConstellationMessage::SetWebViewHasSystemFocus(
                webview_id,
                has_system_focus,
            ) => {
                self.handle_set_has_system_focus(webview_id, has_system_focus);
            },
            // Handle a forward or back request
            EmbedderToConstellationMessage::TraverseHistory(request) => {
                self.handle_traverse_session_history_msg(request);
            },
            EmbedderToConstellationMessage::ChangeViewportDetails(
                webview_id,
                new_viewport_details,
                size_type,
            ) => {
                self.handle_change_viewport_details_msg(
                    webview_id,
                    new_viewport_details,
                    size_type,
                );
            },
            EmbedderToConstellationMessage::ThemeChange(webview_id, theme) => {
                self.handle_theme_change(webview_id, theme);
            },
            EmbedderToConstellationMessage::TickAnimation(webview_ids) => {
                self.handle_tick_animation(webview_ids)
            },
            EmbedderToConstellationMessage::NoLongerWaitingOnAsynchronousImageUpdates(
                pipeline_ids,
            ) => self.handle_no_longer_waiting_on_asynchronous_image_updates(pipeline_ids),
            EmbedderToConstellationMessage::WebDriverCommand(command) => {
                self.handle_webdriver_msg(command);
            },
            EmbedderToConstellationMessage::Reload(webview_id) => {
                self.handle_reload_msg(webview_id);
            },
            EmbedderToConstellationMessage::Stop(webview_id) => {
                self.handle_stop_message(webview_id);
            },
            EmbedderToConstellationMessage::LogEntry(event_loop_id, thread_name, entry) => {
                self.handle_log_entry(event_loop_id, thread_name, entry);
            },
            EmbedderToConstellationMessage::ForwardInputEvent(webview_id, event, hit_test) => {
                self.forward_input_event(webview_id, event, hit_test);
            },
            EmbedderToConstellationMessage::RefreshCursor(pipeline_id) => {
                self.handle_refresh_cursor(pipeline_id)
            },
            EmbedderToConstellationMessage::CollectMemoryReport(sender) => {
                self.collect_memory_report(sender);
            },
            EmbedderToConstellationMessage::ExitFullScreen(webview_id) => {
                self.handle_exit_fullscreen_msg(webview_id);
            },
            EmbedderToConstellationMessage::MediaSessionAction(action) => {
                self.handle_media_session_action_msg(action);
            },
            EmbedderToConstellationMessage::SetWebViewHidden(webview_id, hidden) => {
                self.set_webview_hidden(webview_id, hidden);
            },
            EmbedderToConstellationMessage::SetScrollStates(pipeline_id, scroll_states) => {
                self.handle_set_scroll_states(pipeline_id, scroll_states)
            },
            EmbedderToConstellationMessage::SetScrollBarHeld(pipeline_id, held) => {
                self.handle_set_scroll_bar_held(pipeline_id, held)
            },
            EmbedderToConstellationMessage::WebGLContextsLost(contexts) => {
                self.handle_webgl_contexts_lost(contexts)
            },
            EmbedderToConstellationMessage::PaintMetric(pipeline_id, paint_metric_event) => {
                self.handle_paint_metric(pipeline_id, paint_metric_event);
            },
            EmbedderToConstellationMessage::SaveAsPdf(webview_id, request, paper) => {
                self.handle_save_as_pdf(webview_id, request, paper);
            },
            EmbedderToConstellationMessage::EvaluateJavaScript(
                webview_id,
                evaluation_id,
                script,
            ) => {
                self.handle_evaluate_javascript(webview_id, evaluation_id, script);
            },
            EmbedderToConstellationMessage::CreateMemoryReport(sender) => {
                self.mem_profiler_chan.send(ProfilerMsg::Report(sender));
            },
            EmbedderToConstellationMessage::SendImageKeysForPipeline(pipeline_id, image_keys) => {
                if let Some(pipeline) = self.pipelines.get(&pipeline_id) {
                    // The process may name these keys for a canvas from now on (checks 33, 34).
                    #[cfg(feature = "multiprocess")]
                    pipeline.event_loop.hold_image_keys(&image_keys);
                    if pipeline
                        .event_loop
                        .send(ScriptThreadMessage::SendImageKeysBatch(
                            pipeline_id,
                            image_keys,
                        ))
                        .is_err()
                    {
                        warn!("Could not send image keys to pipeline {:?}", pipeline_id);
                    }
                } else {
                    warn!(
                        "Keys were generated for a pipeline ({:?}) that was
                            closed before the request could be fulfilled.",
                        pipeline_id
                    )
                }
            },
            EmbedderToConstellationMessage::PreferencesUpdated(updates) => {
                // Only the preferences that a content process is given at its start
                // (`Preferences::for_content_process`, issue #94) are passed on when they change.
                let updates: Vec<_> = updates
                    .iter()
                    .filter(|(name, _)| Preferences::is_given_to_content_processes(name))
                    .map(|(name, value)| (String::from(*name), value.clone()))
                    .collect();
                if !updates.is_empty() {
                    let event_loops = self
                        .pipelines
                        .values()
                        .map(|pipeline| pipeline.event_loop.clone());
                    for event_loop in event_loops {
                        let _ = event_loop
                            .send(ScriptThreadMessage::PreferencesUpdated(updates.clone()));
                    }
                }
            },
            EmbedderToConstellationMessage::SetConnectionIsDirect(direct) => {
                // For the content processes that start from now on, and for those there are.
                self.connection_is_direct = direct;
                for event_loop in self.event_loops() {
                    if let Err(error) =
                        event_loop.send(ScriptThreadMessage::SetConnectionIsDirect(direct))
                    {
                        warn!("Could not tell an event loop about the proxy: {error}");
                    }
                }
            },
            EmbedderToConstellationMessage::RequestScreenshotReadiness(webview_id) => {
                if let Some(webview) = self.webviews.get_mut(&webview_id) {
                    webview.handle_screenshot_readiness_request(
                        &self.browsing_contexts,
                        &self.pipelines,
                    );
                }
            },
            EmbedderToConstellationMessage::ActivationReaching(id) => {
                // The rule of new tabs, for the page that holds the control.
                let activation = self.last_activation_reaching(id.webview_id, id.pipeline_id);
                self.constellation_to_embedder_proxy.send(
                    ConstellationToEmbedderMsg::ActivationReaching(id, activation),
                );
            },
            EmbedderToConstellationMessage::EmbedderControlResponse(id, response, input) => {
                self.handle_embedder_control_response(id, response, input);
            },
            EmbedderToConstellationMessage::UserContentManagerAction(
                user_content_manager_id,
                action,
            ) => {
                self.handle_user_content_manager_action(user_content_manager_id, action);
            },
            EmbedderToConstellationMessage::UpdatePinchZoomInfos(pipeline_id, pinch_zoom) => {
                self.handle_update_pinch_zoom_infos(pipeline_id, pinch_zoom);
            },
            EmbedderToConstellationMessage::SetAccessibilityActive(webview_id, active) => {
                self.set_accessibility_active(webview_id, active);
            },
            EmbedderToConstellationMessage::ForwardAccessibilityAction(action_request, input) => {
                self.forward_accessibility_action(action_request, input);
            },
            EmbedderToConstellationMessage::ClearSessionHistory(webview_id) => {
                self.handle_clear_session_history(webview_id);
            },
            EmbedderToConstellationMessage::ForgetReadScripts => {
                self.handle_forget_read_scripts();
            },
            EmbedderToConstellationMessage::SetNetworkOnlineState(online) => {
                self.handle_set_network_online_state(online);
            },
            EmbedderToConstellationMessage::StoreCacheToDisk(sender) => {
                self.public_resource_threads.store_cache_to_disk(sender);
            },
            EmbedderToConstellationMessage::ResetPermission(webview_id, feature) => {
                self.handle_reset_permission(webview_id, feature);
            },
        }
    }

    fn mutate_user_contents_for_manager_id_and_notify_script_threads(
        &mut self,
        user_content_manager_id: UserContentManagerId,
        callback: impl FnOnce(&mut UserContents),
    ) {
        let event_loops = self.event_loops();
        let user_contents = self
            .user_contents_for_manager_id
            .entry(user_content_manager_id)
            .or_default();

        callback(user_contents);

        for event_loop in event_loops {
            let _ = event_loop.send(ScriptThreadMessage::SetUserContents(
                user_content_manager_id,
                user_contents.clone(),
            ));
        }
    }

    fn handle_user_content_manager_action(
        &mut self,
        user_content_manager_id: UserContentManagerId,
        action: UserContentManagerAction,
    ) {
        match action {
            UserContentManagerAction::AddUserScript(user_script) => {
                self.mutate_user_contents_for_manager_id_and_notify_script_threads(
                    user_content_manager_id,
                    |user_contents| {
                        user_contents.scripts.push(user_script);
                    },
                );
            },
            UserContentManagerAction::RemoveUserScript(user_script_id) => {
                self.mutate_user_contents_for_manager_id_and_notify_script_threads(
                    user_content_manager_id,
                    |user_contents| {
                        user_contents
                            .scripts
                            .retain(|user_script| user_script.id() != user_script_id);
                    },
                );
            },
            UserContentManagerAction::AddUserStyleSheet(user_stylesheet) => {
                self.mutate_user_contents_for_manager_id_and_notify_script_threads(
                    user_content_manager_id,
                    |user_contents| {
                        user_contents.stylesheets.push(user_stylesheet);
                    },
                );
            },
            UserContentManagerAction::RemoveUserStyleSheet(user_stylesheet_id) => {
                self.mutate_user_contents_for_manager_id_and_notify_script_threads(
                    user_content_manager_id,
                    |user_contents| {
                        user_contents
                            .stylesheets
                            .retain(|user_stylesheet| user_stylesheet.id() != user_stylesheet_id);
                    },
                );
            },
            UserContentManagerAction::DestroyUserContentManager => {
                self.user_contents_for_manager_id
                    .remove(&user_content_manager_id);

                for event_loop in self.event_loops() {
                    let _ = event_loop.send(ScriptThreadMessage::DestroyUserContentManager(
                        user_content_manager_id,
                    ));
                }
            },
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_evaluate_javascript(
        &mut self,
        webview_id: WebViewId,
        evaluation_id: JavaScriptEvaluationId,
        script: String,
    ) {
        let browsing_context_id = BrowsingContextId::from(webview_id);
        let Some(pipeline) = self
            .browsing_contexts
            .get(&browsing_context_id)
            .and_then(|browsing_context| self.pipelines.get(&browsing_context.pipeline_id))
        else {
            self.handle_finish_javascript_evaluation(
                evaluation_id,
                Err(JavaScriptEvaluationError::InternalError),
            );
            return;
        };

        let pipeline_id = pipeline.id;
        if pipeline
            .event_loop
            .send(ScriptThreadMessage::EvaluateJavaScript(
                webview_id,
                pipeline_id,
                evaluation_id,
                script,
            ))
            .is_err()
        {
            self.handle_finish_javascript_evaluation(
                evaluation_id,
                Err(JavaScriptEvaluationError::InternalError),
            );
        } else {
            self.pending_javascript_evaluations
                .insert(evaluation_id, pipeline_id);
        }
    }

    /// Asks the page of `webview_id` for itself as a PDF.
    fn handle_save_as_pdf(
        &mut self,
        webview_id: WebViewId,
        request: PdfRequestId,
        paper: PaperSize,
    ) {
        let browsing_context_id = BrowsingContextId::from(webview_id);
        let Some(pipeline) = self
            .browsing_contexts
            .get(&browsing_context_id)
            .and_then(|browsing_context| self.pipelines.get(&browsing_context.pipeline_id))
        else {
            self.finish_save_as_pdf(request, Err(PdfError::NotReady));
            return;
        };

        let pipeline_id = pipeline.id;
        let question = ScriptThreadMessage::SaveAsPdf(webview_id, pipeline_id, request, paper);
        if pipeline.event_loop.send(question).is_err() {
            self.finish_save_as_pdf(request, Err(PdfError::Failed));
        } else {
            self.pending_pdfs.ask(request, pipeline_id);
        }
    }

    fn finish_save_as_pdf(
        &mut self,
        request: PdfRequestId,
        result: Result<GenericSharedMemory, PdfError>,
    ) {
        self.constellation_to_embedder_proxy
            .send(ConstellationToEmbedderMsg::FinishSaveAsPdf(request, result));
    }

    /// Answers the questions for a PDF that the page `pipeline_id`, which is gone, has not answered.
    fn fail_pdfs(&mut self, pipeline_id: PipelineId) {
        for request in self.pending_pdfs.page_gone(pipeline_id) {
            self.finish_save_as_pdf(request, Err(PdfError::Failed));
        }
    }

    /// Answers the scripts that the page `pipeline_id`, which is gone, has not answered.
    fn fail_javascript_evaluations(&mut self, pipeline_id: PipelineId) {
        let unanswered: Vec<_> = self
            .pending_javascript_evaluations
            .extract_if(|_, asked| *asked == pipeline_id)
            .map(|(evaluation_id, _)| evaluation_id)
            .collect();
        for evaluation_id in unanswered {
            self.handle_finish_javascript_evaluation(
                evaluation_id,
                Err(JavaScriptEvaluationError::InternalError),
            );
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_request_from_script(
        &mut self,
        message: (WebViewId, PipelineId, ScriptToConstellationMessage),
    ) {
        // What the message names of other pages is checked against what the constellation knows
        // (docs/design/process-broker.md, issue #396): the gate of the process has checked what
        // its record can say.
        #[cfg(feature = "multiprocess")]
        let Some(message) = self.named_pages_are_the_senders(message) else {
            return;
        };
        let (webview_id, source_pipeline_id, mut content) = message;
        // Whether a page is the notice about a form is not for a page's process to say.
        resubmission::take_nothing_on_trust(&mut content);
        trace_script_msg!(content, "{source_pipeline_id}: {content:?}");

        if frame_load::uses_a_number_again(
            &content,
            |page| Some(&*self.pipelines.get(&page)?.event_loop),
            |context| self.browsing_contexts.contains_key(&context),
        ) {
            return;
        }

        // A page of an ended private session that has not exited yet: what it sends must not
        // reach the pages, workers or storage of the next one.
        if matches!(
            content,
            ScriptToConstellationMessage::NewBroadcastChannelRouter(..) |
                ScriptToConstellationMessage::NewBroadcastChannelNameInRouter(..) |
                ScriptToConstellationMessage::ScheduleBroadcast(..) |
                ScriptToConstellationMessage::NewClientStorageConnection(..) |
                ScriptToConstellationMessage::ServiceWorkerAlgorithm(..) |
                ScriptToConstellationMessage::ForwardDOMMessage(..) |
                ScriptToConstellationMessage::BroadcastStorageEvent(..)
        ) && self.is_of_ended_session(source_pipeline_id)
        {
            return;
        }

        self.note_carried_ports(&content, source_pipeline_id);

        match content {
            ScriptToConstellationMessage::ConnectSharedWorker(request) => {
                self.connect_shared_worker(webview_id, source_pipeline_id, request);
            },
            ScriptToConstellationMessage::CompleteMessagePortTransfer(router_id, ports) => {
                self.handle_complete_message_port_transfer(router_id, ports, source_pipeline_id);
            },
            ScriptToConstellationMessage::MessagePortTransferResult(
                router_id,
                succeeded,
                failed,
            ) => {
                self.handle_message_port_transfer_completed(router_id, succeeded);
                self.handle_message_port_transfer_failed(router_id, failed, source_pipeline_id);
            },
            ScriptToConstellationMessage::RerouteMessagePort(port_id, task) => {
                self.handle_reroute_messageport(port_id, task, source_pipeline_id);
            },
            ScriptToConstellationMessage::MessagePortShipped(port_id) => {
                self.handle_messageport_shipped(port_id, source_pipeline_id);
            },
            ScriptToConstellationMessage::NewMessagePortRouter(router_id, callback) => {
                self.handle_new_messageport_router(router_id, callback, source_pipeline_id);
            },
            ScriptToConstellationMessage::RemoveMessagePortRouter(router_id) => {
                self.handle_remove_messageport_router(router_id);
            },
            ScriptToConstellationMessage::NewMessagePort(router_id, port_id) => {
                self.handle_new_messageport(router_id, port_id);
            },
            ScriptToConstellationMessage::EntanglePorts(port1, port2) => {
                self.handle_entangle_messageports(port1, port2);
            },
            ScriptToConstellationMessage::DisentanglePorts(port1, port2) => {
                self.handle_disentangle_messageports(port1, port2);
            },
            ScriptToConstellationMessage::NewBroadcastChannelRouter(
                router_id,
                response_sender,
                origin,
            ) => {
                if self
                    .check_origin_against_pipeline(&source_pipeline_id, &origin)
                    .is_err()
                {
                    return warn!("Attempt to add broadcast router from an unexpected origin.");
                }
                self.broadcast_channels
                    .new_broadcast_channel_router(router_id, response_sender);
            },
            ScriptToConstellationMessage::NewBroadcastChannelNameInRouter(
                router_id,
                channel_name,
                origin,
            ) => {
                let Ok(is_private) =
                    self.check_origin_against_pipeline(&source_pipeline_id, &origin)
                else {
                    return warn!("Attempt to add channel name from an unexpected origin.");
                };
                let partition = self.channel_partition(source_pipeline_id, &origin);
                self.broadcast_channels
                    .new_broadcast_channel_name_in_router(
                        router_id,
                        channel_name,
                        origin,
                        is_private,
                        partition,
                    );
            },
            ScriptToConstellationMessage::RemoveBroadcastChannelNameInRouter(
                router_id,
                channel_name,
                origin,
            ) => {
                let Ok(is_private) =
                    self.check_origin_against_pipeline(&source_pipeline_id, &origin)
                else {
                    return warn!("Attempt to remove channel name from an unexpected origin.");
                };
                self.broadcast_channels
                    .remove_broadcast_channel_name_in_router(
                        router_id,
                        channel_name,
                        origin,
                        is_private,
                    );
            },
            ScriptToConstellationMessage::NewClientStorageConnection(origin, client) => {
                self.handle_new_client_storage_connection(source_pipeline_id, origin, client);
            },
            ScriptToConstellationMessage::RemoveBroadcastChannelRouter(router_id, origin) => {
                if self
                    .check_origin_against_pipeline(&source_pipeline_id, &origin)
                    .is_err()
                {
                    return warn!("Attempt to remove broadcast router from an unexpected origin.");
                }
                self.broadcast_channels
                    .remove_broadcast_channel_router(router_id);
            },
            ScriptToConstellationMessage::ScheduleBroadcast(router_id, message) => {
                let Ok(is_private) =
                    self.check_origin_against_pipeline(&source_pipeline_id, &message.origin)
                else {
                    return warn!(
                        "Attempt to schedule broadcast from an origin not matching the origin of the msg."
                    );
                };
                let partition = self.channel_partition(source_pipeline_id, &message.origin);
                self.broadcast_channels
                    .schedule_broadcast(router_id, message, is_private, partition);
            },
            ScriptToConstellationMessage::PipelineExited => {
                self.handle_pipeline_exited(source_pipeline_id, PipelineExitSource::Constellation);
            },
            ScriptToConstellationMessage::DiscardDocument { left } => {
                self.handle_discard_document(webview_id, source_pipeline_id, left);
            },
            ScriptToConstellationMessage::LeftScrolledAt(x, y) => {
                if let Some(webview) = self.webviews.get_mut(&webview_id) {
                    // A page that was left before it had loaded was not put back yet: the top
                    // that it says it is at is not where the person left it.
                    let not_put_back = webview.unrestored_scroll.remove(&source_pipeline_id);
                    if !not_put_back || (x, y) != (0., 0.) {
                        webview
                            .left_scroll_positions
                            .insert(source_pipeline_id, (x, y));
                    }
                }
            },
            ScriptToConstellationMessage::DiscardLeftPage => {
                self.handle_discard_left_page(webview_id, source_pipeline_id);
            },
            ScriptToConstellationMessage::DiscardTopLevelBrowsingContext => {
                // The page closes itself: it has fired `beforeunload` before it asked.
                info!(target: "preck::window", "{webview_id}: the page closes itself");
                self.handle_close_top_level_browsing_context(webview_id);
            },
            ScriptToConstellationMessage::FireBeforeUnloadInFrames => {
                self.fire_beforeunload_in_frames(source_pipeline_id);
            },
            ScriptToConstellationMessage::ScriptLoadedURLInIFrame(load_info) => {
                self.handle_script_loaded_url_in_iframe_msg(load_info);
            },
            ScriptToConstellationMessage::SetFrameTargetSnapshotParams(
                browsing_context_id,
                target_snapshot_params,
            ) => {
                // Only the page that embeds the frame says what its `<iframe>` has.
                if self
                    .browsing_contexts
                    .get(&browsing_context_id)
                    .is_some_and(|context| context.parent_pipeline_id == Some(source_pipeline_id))
                {
                    self.count_left_out_sandboxing_flags(
                        source_pipeline_id,
                        "SetFrameTargetSnapshotParams",
                        target_snapshot_params.sandboxing_flags,
                        self.sandboxing_flags_of(source_pipeline_id),
                    );
                    self.set_target_snapshot_params(browsing_context_id, target_snapshot_params);
                }
            },
            ScriptToConstellationMessage::ScriptNewIFrame(load_info) => {
                self.handle_script_new_iframe(load_info);
            },
            ScriptToConstellationMessage::CreateAuxiliaryWebView(load_info) => {
                self.handle_script_new_auxiliary(load_info);
            },
            ScriptToConstellationMessage::ChangeRunningAnimationsState(animation_state) => {
                self.handle_change_running_animations_state(source_pipeline_id, animation_state)
            },
            ScriptToConstellationMessage::RegisterWorkerAnimationFrameProvider(
                worker_id,
                sender,
            ) => self.handle_register_worker_animation_frame_provider(
                webview_id,
                source_pipeline_id,
                worker_id,
                sender,
            ),
            ScriptToConstellationMessage::UnregisterWorkerAnimationFrameProvider(worker_id) => self
                .handle_unregister_worker_animation_frame_provider(source_pipeline_id, worker_id),
            ScriptToConstellationMessage::ChangeWorkerAnimationFrameProviderState(
                worker_id,
                active,
            ) => self.handle_change_worker_animation_frame_provider_state(
                source_pipeline_id,
                worker_id,
                active,
            ),
            // Ask the embedder for permission to load a new page.
            ScriptToConstellationMessage::LoadUrl(
                mut load_data,
                history_handling,
                target_snapshot_params,
            ) => {
                // Not a content process's to say (with one process it arrives as it was sent).
                load_data.site_above = None;
                if !self.was_asked_to_close(source_pipeline_id) &&
                    self.may_load_in_place_of(source_pipeline_id, &load_data)
                {
                    self.schedule_navigation(
                        webview_id,
                        source_pipeline_id,
                        load_data,
                        history_handling,
                        target_snapshot_params,
                    );
                }
            },
            ScriptToConstellationMessage::Stopped => {
                self.stopping.remove(&source_pipeline_id);
            },
            ScriptToConstellationMessage::AbortLoadUrl => {
                self.handle_abort_load_url_msg(webview_id, source_pipeline_id);
            },
            ScriptToConstellationMessage::StopNavigationForDocumentOpen => {
                self.handle_stop_navigation_for_document_open(webview_id, source_pipeline_id);
            },
            ScriptToConstellationMessage::LoadFinished {
                aborted,
                initial_about_blank,
                iframe_told,
            } => self.handle_load_finished_message(
                webview_id,
                source_pipeline_id,
                aborted,
                initial_about_blank,
                iframe_told,
            ),
            // Handle navigating to a fragment
            ScriptToConstellationMessage::NavigatedToFragment(
                new_url,
                replacement_enabled,
                url_before,
                entry_key,
            ) => {
                self.handle_navigated_to_fragment(
                    source_pipeline_id,
                    new_url,
                    replacement_enabled,
                    url_before,
                    entry_key,
                );
            },
            ScriptToConstellationMessage::KeepEntryScroll(kept) => {
                self.handle_keep_entry_scroll(source_pipeline_id, kept);
            },
            // Handle a forward or back request
            ScriptToConstellationMessage::TraverseHistory(request) => {
                // Asked for before the page was stopped, and on the way since.
                if !self.stopping.contains(&source_pipeline_id) {
                    self.handle_traverse_session_history_msg(request);
                }
            },
            // Handle a push history state request.
            ScriptToConstellationMessage::PushHistoryState(
                history_state_id,
                url,
                url_before,
                entry_key,
            ) => {
                self.handle_push_history_state_msg(
                    source_pipeline_id,
                    history_state_id,
                    url,
                    url_before,
                    entry_key,
                );
            },
            ScriptToConstellationMessage::ReplaceHistoryState(history_state_id, url) => {
                self.handle_replace_history_state_msg(source_pipeline_id, history_state_id, url);
            },
            // Handle a joint session history length request.
            ScriptToConstellationMessage::JointSessionHistoryLength(response_sender) => {
                self.handle_joint_session_history_length(webview_id, response_sender);
            },
            // Notification that the new document is ready to become active
            ScriptToConstellationMessage::ActivateDocument => {
                self.handle_activate_document_msg(webview_id, source_pipeline_id);
            },
            ScriptToConstellationMessage::TopLevelHeadParsed => {
                self.handle_top_level_head_parsed(webview_id, source_pipeline_id);
            },
            // Update pipeline url after redirections
            ScriptToConstellationMessage::SetFinalUrl(final_url) => {
                // The script may have finished loading after we already started shutting down.
                if let Some(ref mut pipeline) = self.pipelines.get_mut(&source_pipeline_id) {
                    // The state of the entry that history loads is not for the document of
                    // another address that a redirect leads to.
                    if !final_url.is_equal_excluding_fragments(&pipeline.load_data.url) {
                        pipeline.history_state_id = None;
                    }
                    pipeline.set_url(final_url);
                    let is_private = pipeline.event_loop.is_private();
                    self.tell_storage_of_tabs(is_private);
                } else {
                    warn!("constellation got set final url message for dead pipeline");
                }
            },
            ScriptToConstellationMessage::PostRedirectedToGet => {
                if let Some(pipeline) = self.pipelines.get_mut(&source_pipeline_id) {
                    pipeline.load_data.drop_body();
                }
            },
            ScriptToConstellationMessage::ResendForm => {
                self.handle_resend_form(webview_id, source_pipeline_id);
            },
            ScriptToConstellationMessage::PostMessage {
                target: browsing_context_id,
                source: source_pipeline_id,
                target_origin: origin,
                source_origin,
                data,
            } => {
                self.handle_post_message_msg(
                    browsing_context_id,
                    source_pipeline_id,
                    origin,
                    source_origin,
                    data,
                );
            },
            ScriptToConstellationMessage::FocusAncestorBrowsingContextsForFocusingSteps(
                focused_child_browsing_context_id,
                sequence,
            ) => {
                self.handle_focus_ancestor_browsing_contexts_for_focusing_steps(
                    source_pipeline_id,
                    focused_child_browsing_context_id,
                    sequence,
                );
            },
            ScriptToConstellationMessage::FocusRemoteBrowsingContext(
                focused_browsing_context_id,
                remote_focus_operation,
            ) => {
                // Not through a handle from before the person sent the tab to another site.
                if self
                    .browsing_contexts
                    .get(&focused_browsing_context_id)
                    .is_some_and(|target| {
                        self.tabs_share_group(webview_id, target.webview_id) &&
                            self.may_ask_for_a_move(
                                source_pipeline_id,
                                target.pipeline_id,
                                &remote_focus_operation,
                            )
                    })
                {
                    self.handle_focus_remote_browsing_context(
                        focused_browsing_context_id,
                        remote_focus_operation,
                    );
                }
            },
            ScriptToConstellationMessage::RemoveIFrame(browsing_context_id, response_sender) => {
                self.close_browsing_context(webview_id, browsing_context_id);
                if let Err(e) = response_sender.send(()) {
                    warn!("Error replying to remove iframe ({})", e);
                }
            },
            ScriptToConstellationMessage::CreateCanvasPaintThread(size, response_sender) => {
                self.handle_create_canvas_paint_thread_msg(size, response_sender)
            },
            ScriptToConstellationMessage::LogEntry(event_loop_id, thread_name, entry) => {
                self.handle_log_entry(event_loop_id, thread_name, entry);
            },
            ScriptToConstellationMessage::GetBrowsingContextInfo(pipeline_id, response_sender) => {
                let result = self
                    .pipelines
                    .get(&pipeline_id)
                    .and_then(|pipeline| self.browsing_contexts.get(&pipeline.browsing_context_id))
                    .map(|ctx| (ctx.id, ctx.parent_pipeline_id));
                if let Err(e) = response_sender.send(result) {
                    warn!(
                        "Sending reply to get browsing context info failed ({:?}).",
                        e
                    );
                }
            },
            ScriptToConstellationMessage::GetTopForBrowsingContext(
                browsing_context_id,
                response_sender,
            ) => {
                let result = self
                    .browsing_contexts
                    .get(&browsing_context_id)
                    .map(|bc| bc.webview_id)
                    // A page that had this browsing context for its opener, before the
                    // person sent its tab to another site, finds none.
                    .filter(|top| self.tabs_share_group(webview_id, *top));
                if let Err(e) = response_sender.send(result) {
                    warn!(
                        "Sending reply to get top for browsing context info failed ({:?}).",
                        e
                    );
                }
            },
            ScriptToConstellationMessage::SetDocumentTreeChildren(children) => {
                if let Some(pipeline) = self.pipelines.get_mut(&source_pipeline_id) {
                    pipeline.set_document_tree_children(children);
                }
            },
            ScriptToConstellationMessage::GetChildBrowsingContextCount(
                browsing_context_id,
                response_sender,
            ) => {
                let count = self
                    .browsing_contexts
                    .get(&browsing_context_id)
                    .filter(|target| self.tabs_share_group(webview_id, target.webview_id))
                    .and_then(|browsing_context| self.pipelines.get(&browsing_context.pipeline_id))
                    .map(|pipeline| {
                        existing_contexts(&self.browsing_contexts, &pipeline.document_tree_children)
                            .count()
                    })
                    .unwrap_or_default();
                if let Err(error) = response_sender.send(count) {
                    warn!("Sending reply to get child browsing context count failed ({error:?}).",);
                }
            },

            ScriptToConstellationMessage::GetChildBrowsingContextId(
                browsing_context_id,
                index,
                response_sender,
            ) => {
                let result = self
                    .browsing_contexts
                    .get(&browsing_context_id)
                    .filter(|target| self.tabs_share_group(webview_id, target.webview_id))
                    .and_then(|bc| self.pipelines.get(&bc.pipeline_id))
                    .and_then(|pipeline| {
                        existing_contexts(&self.browsing_contexts, &pipeline.document_tree_children)
                            .nth(index)
                    });
                if let Err(error) = response_sender.send(result) {
                    warn!("Sending reply to get child browsing context ID failed ({error:?}).",);
                }
            },
            ScriptToConstellationMessage::IsCurrentlyFullyActive(pipeline_id, response_sender) => {
                if let Err(error) = response_sender
                    .send(self.get_activity(pipeline_id) == DocumentActivity::FullyActive)
                {
                    warn!("Sending reply to get document activity failed ({error:?}).");
                }
            },
            ScriptToConstellationMessage::SetDocumentOriginDetails(origin, ancestor_origins) => {
                self.handle_set_document_origin_details(
                    source_pipeline_id,
                    origin,
                    ancestor_origins,
                );
            },
            // The two questions about a page's origin are answered from the constellation's own
            // records. Asked of the script thread that has the page, two script threads that ask
            // each other wait for good (#1260).
            ScriptToConstellationMessage::GetDocumentOrigin(pipeline_id, response_sender) => {
                let origin = self
                    .origin_details_of(pipeline_id)
                    .map(|(origin, _)| origin);
                if let Err(error) = response_sender.send(origin) {
                    warn!("Sending reply to get the origin of a document failed ({error:?}).");
                }
            },
            ScriptToConstellationMessage::GetDocumentOriginDetails(
                pipeline_id,
                response_sender,
            ) => {
                let details = self.origin_details_of(pipeline_id);
                if let Err(error) = response_sender.send(details) {
                    warn!(
                        "Sending reply to get the origin details of a document failed ({error:?})."
                    );
                }
            },
            ScriptToConstellationMessage::ServiceWorkerStateUpdateDone(worker_id, pipeline_id) => {
                self.handle_service_worker_state_update_done(worker_id, pipeline_id);
            },
            ScriptToConstellationMessage::ServiceWorkerAlgorithm(algorithm) => {
                self.handle_serviceworker_algorithm(source_pipeline_id, algorithm);
            },
            ScriptToConstellationMessage::ForwardDOMMessage(msg_vec, scope_url) => {
                let Some(pipeline) = self.pipelines.get(&source_pipeline_id) else {
                    return warn!("DOMMessage for a service worker from a closed pipeline.");
                };
                if third_party::is_embedded(source_pipeline_id, &pipeline.origin()) {
                    return warn!("DOMMessage for a service worker from an embedded document.");
                }
                let key = (scope_url.origin(), pipeline.event_loop.is_private());
                if let Some(mgr) = self.sw_managers.get(&key) {
                    let _ = mgr
                        .sender
                        .send(ServiceWorkerMsg::ForwardDOMMessage(msg_vec, scope_url));
                } else {
                    warn!("Unable to forward DOMMessage for postMessage call");
                }
            },
            ScriptToConstellationMessage::RegisterInterest(interest) => {
                self.pipeline_interests
                    .entry(interest)
                    .or_default()
                    .insert(source_pipeline_id);
            },
            ScriptToConstellationMessage::UnregisterInterest(interest) => {
                if let Some(set) = self.pipeline_interests.get_mut(&interest) {
                    set.remove(&source_pipeline_id);
                    if set.is_empty() {
                        self.pipeline_interests.remove(&interest);
                    }
                }
            },
            ScriptToConstellationMessage::BroadcastStorageEvent(
                storage,
                url,
                key,
                old_value,
                new_value,
            ) => {
                self.handle_broadcast_storage_event(
                    source_pipeline_id,
                    storage,
                    url,
                    key,
                    old_value,
                    new_value,
                );
            },
            ScriptToConstellationMessage::MediaSessionEvent(pipeline_id, event) => {
                // Unlikely at this point, but we may receive events coming from
                // different media sessions, so we set the active media session based
                // on Playing events.
                // The last media session claiming to be in playing state is set to
                // the active media session.
                // Events coming from inactive media sessions are discarded.
                if self.active_media_session.is_some() &&
                    let MediaSessionEvent::PlaybackStateChange(ref state) = event &&
                    !matches!(
                        state,
                        MediaSessionPlaybackState::Playing | MediaSessionPlaybackState::Paused
                    )
                {
                    return;
                };
                self.active_media_session = Some(pipeline_id);
                self.constellation_to_embedder_proxy.send(
                    ConstellationToEmbedderMsg::MediaSessionEvent(webview_id, event),
                );
            },
            #[cfg(feature = "webgpu")]
            ScriptToConstellationMessage::RequestAdapter(response_sender, options, ids) => self
                .handle_wgpu_request(
                    webview_id,
                    source_pipeline_id,
                    ScriptToConstellationMessage::RequestAdapter(response_sender, options, ids),
                ),
            #[cfg(feature = "webgpu")]
            ScriptToConstellationMessage::GetWebGPUChan(response_sender) => self
                .handle_wgpu_request(
                    webview_id,
                    source_pipeline_id,
                    ScriptToConstellationMessage::GetWebGPUChan(response_sender),
                ),
            ScriptToConstellationMessage::TitleChanged(pipeline_id, title) => {
                self.handle_title_changed(pipeline_id, title);
            },
            ScriptToConstellationMessage::IFrameSizes(iframe_sizes) => {
                self.handle_iframe_size_msg(webview_id, iframe_sizes)
            },
            ScriptToConstellationMessage::IFrameVisibleParts(parts) => {
                self.handle_iframe_visible_parts_msg(parts)
            },
            ScriptToConstellationMessage::ReportMemory(sender) => {
                // get memory report and send it back.
                self.mem_profiler_chan
                    .send(mem::ProfilerMsg::Report(sender));
            },
            ScriptToConstellationMessage::FinishJavaScriptEvaluation(evaluation_id, result) => {
                // Only the page that was asked answers, and only once: the embedder has no
                // second place for an answer.
                if self.pending_javascript_evaluations.get(&evaluation_id) ==
                    Some(&source_pipeline_id)
                {
                    self.pending_javascript_evaluations.remove(&evaluation_id);
                    self.handle_finish_javascript_evaluation(evaluation_id, result)
                }
            },
            ScriptToConstellationMessage::FinishSaveAsPdf(request, result) => {
                // Only the page that was asked answers, and only once.
                if self.pending_pdfs.answered_by(request, source_pipeline_id) {
                    self.finish_save_as_pdf(request, result);
                }
            },
            ScriptToConstellationMessage::ForwardKeyboardScroll(pipeline_id, scroll, repeat) => {
                if let Some(pipeline) = self.pipelines.get(&pipeline_id) &&
                    let Err(error) =
                        pipeline
                            .event_loop
                            .send(ScriptThreadMessage::ForwardKeyboardScroll(
                                pipeline_id,
                                scroll,
                                repeat,
                            ))
                {
                    warn!("Could not forward {scroll:?} to {pipeline_id}: {error:?}");
                }
            },
            ScriptToConstellationMessage::RespondToScreenshotReadinessRequest(response) => {
                if let Some(webview) = self.webviews.get_mut(&webview_id) {
                    webview.handle_screenshot_readiness_response(
                        source_pipeline_id,
                        response,
                        &self.paint_proxy,
                    );
                }
            },
            ScriptToConstellationMessage::TriggerGarbageCollection => {
                for event_loop in self.event_loops() {
                    let _ = event_loop.send(ScriptThreadMessage::TriggerGarbageCollection);
                }
            },
            ScriptToConstellationMessage::AcquireWakeLock(type_) => match type_ {
                WakeLockType::Screen => self.acquire_screen_wake_lock(source_pipeline_id),
            },
            ScriptToConstellationMessage::ReleaseWakeLock(type_) => match type_ {
                WakeLockType::Screen => self.release_screen_wake_lock(source_pipeline_id),
            },
            ScriptToConstellationMessage::AddTupleToUpgradeInsecureNavigationsSet(tuple) => {
                let browsing_context_id = match self.pipelines.get(&source_pipeline_id) {
                    Some(pipeline) => pipeline.browsing_context_id,
                    None => {
                        warn!(
                            "{}: AddTupleToUpgradeInsecureNavigationsSet after closure",
                            source_pipeline_id
                        );
                        return;
                    },
                };
                let upgrade_insecure_navigations_set =
                    match self.browsing_contexts.get_mut(&browsing_context_id) {
                        Some(ctx) => &mut ctx.upgrade_insecure_navigations_set,
                        None => {
                            warn!(
                                "{}: AddTupleToUpgradeInsecureNavigationsSet in closed {}",
                                source_pipeline_id, browsing_context_id,
                            );
                            return;
                        },
                    };

                upgrade_insecure_navigations_set.insert(tuple);
            },
        }
    }

    fn is_of_ended_session(&self, pipeline_id: PipelineId) -> bool {
        self.pipelines.get(&pipeline_id).is_some_and(|pipeline| {
            pipeline
                .event_loop
                .is_of_ended_session(self.private_session)
        })
    }

    /// Check the origin of a message against that of the pipeline it came from.
    /// Note: this is still limited as a security check,
    /// see <https://github.com/servo/servo/issues/11722>
    /// On success, says whether the pipeline is that of a private page.
    fn check_origin_against_pipeline(
        &self,
        pipeline_id: &PipelineId,
        origin: &ImmutableOrigin,
    ) -> Result<bool, ()> {
        let (pipeline_origin, is_private) = match self.pipelines.get(pipeline_id) {
            Some(pipeline) => (pipeline.origin(), pipeline.event_loop.is_private()),
            None => {
                warn!("Received message from closed or unknown pipeline.");
                return Err(());
            },
        };
        if &pipeline_origin == origin {
            return Ok(is_private);
        }
        Err(())
    }

    /// Hands a new storage connection over to the client storage thread, if
    /// the pipeline can use storage for `origin`. Otherwise the client's end
    /// is dropped, which the client sees as the connection closing.
    fn handle_new_client_storage_connection(
        &self,
        pipeline_id: PipelineId,
        origin: ImmutableOrigin,
        client: GenericCallback<ToClient>,
    ) {
        // TODO: Shared and service workers send the pipeline of the document
        // that created them, which can be gone by the time they first use
        // storage. Their connection is then refused (see
        // workers/SharedWorker-creator-gone-storage.https.window.js), and
        // BroadcastChannel has the same problem. The constellation starts the
        // managers of these workers for an origin, so it could give each
        // manager its own channel, and check what its workers claim against
        // that origin rather than against a pipeline.
        if self
            .check_origin_against_pipeline(&pipeline_id, &origin)
            .is_err()
        {
            return warn!("Attempt to open a storage connection from an unexpected origin.");
        }
        let Some(storage_key) = StorageKey::new(origin) else {
            return warn!("Attempt to open a storage connection for an opaque origin.");
        };
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };
        let storage_threads = if pipeline.event_loop.is_private() {
            &self.private_storage_threads
        } else {
            &self.public_storage_threads
        };
        if let Err(error) = generic_channel::GenericSend::send(
            storage_threads,
            ClientStorageThreadMessage::NewConnection {
                storage_key,
                client,
            },
        ) {
            warn!("Failed to hand over a storage connection: {error:?}");
        }
    }

    fn reject_shared_worker_connection(&mut self, request: SharedWorkerConnect) {
        if let Err(error) = request.reply.send(SharedWorkerClientMessage::Error) {
            warn!("Failed to report SharedWorker connection failure: {error}");
        }
        let port_id = *request.port.message_port_id();
        if let Some(port) = self.message_ports.get(&port_id) {
            self.handle_disentangle_messageports(port_id, port.entangled_with);
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#shared-worker-manager>
    /// Implementations could use one per origin; that would not be observably different and enables more concurrency.
    fn connect_shared_worker(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        mut request: Box<SharedWorkerConnect>,
    ) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            self.reject_shared_worker_connection(*request);
            return;
        };
        if self.shutting_down ||
            pipeline
                .event_loop
                .is_of_ended_session(self.private_session) ||
            pipeline.webview_id != webview_id ||
            request.creation.init.inherited_secure_context.is_none()
        {
            self.reject_shared_worker_connection(*request);
            return;
        }
        let origin = request.creation.init.origin.clone();
        // The origin is the requesting process's to say; the manager's record will hold its
        // site. A process may ask only for an origin whose site it holds itself. An embedded
        // document shares no worker with its site.
        if !pipeline.event_loop.may_start_worker_of(&origin) ||
            third_party::is_embedded(pipeline_id, &origin)
        {
            self.reject_shared_worker_connection(*request);
            return;
        }
        let is_private = pipeline.event_loop.is_private();
        let key = (origin.clone(), is_private);
        let claim = self.manager_claim_of(pipeline_id, &origin);
        let holder_left = self.manager_holder_left(
            self.shared_worker_managers
                .get(&key)
                .and_then(|manager| manager.compile_share.holder()),
            &origin,
        );
        request.creation.browsing_context_id = pipeline.browsing_context_id;
        let (resource_threads, storage_threads) =
            self.shared_worker_threads(&key, &origin, is_private);
        // A claim on a blob URL goes with the worker, which may outlive the page.
        #[cfg(feature = "multiprocess")]
        {
            let handed_over = match (
                self.shared_worker_channels.get(&key),
                self.pipelines
                    .get(&pipeline_id)
                    .and_then(|pipeline| pipeline.event_loop.process_record()),
            ) {
                (Some(channels), Some(page)) => preck_broker::files::hand_over_claim(
                    page,
                    &channels.admitted.record,
                    &request.creation.url,
                ),
                _ => true,
            };
            if !handed_over {
                self.reject_shared_worker_connection(*request);
                return;
            }
        }
        request.creation.init.resource_threads = resource_threads.clone();
        request.creation.init.storage_threads = storage_threads;
        // The page's channel to the developer tools is in the group of the page's process
        // (#1450): a manager that is a process is given one of its own.
        #[cfg(all(feature = "devtools", feature = "multiprocess"))]
        if let Some(channels) = self.shared_worker_channels.get(&key) &&
            request.creation.init.to_devtools_sender.is_some()
        {
            request.creation.init.to_devtools_sender = channels
                .to_devtools
                .get_or_init(|| self.process_to_devtools_callback(&channels.admitted.record))
                .clone();
        }
        request.creation.init.script_to_constellation_chan =
            self.shared_worker_script_sender(&key, pipeline_id, webview_id);
        request.creation.init.pipeline_id = pipeline_id;
        request.creation.init.online = self.online;
        request.creation.webview_id = webview_id;
        if !self.shared_worker_managers.contains_key(&key) {
            let manager_id = ScriptEventLoopId::new();
            let compile_share = ManagerShare::new(self.compile_share_of(webview_id));
            let (sender, host) = match SharedWorkerUnprivilegedContent::spawn(
                self,
                origin,
                resource_threads,
                manager_id,
                self.shared_worker_exit_sender.clone(),
                compile_share.share.clone(),
                |senders| self.admit_shared_worker_manager(&key, senders),
            ) {
                Ok(manager) => manager,
                Err(error) => {
                    warn!("Failed to start SharedWorker manager: {error}");
                    self.take_back_shared_worker_claim(
                        &key,
                        &request.creation.url.transfer_guard(),
                    );
                    self.forget_shared_worker_channels();
                    self.reject_shared_worker_connection(*request);
                    return;
                },
            };
            let _ = sender.send(self.shared_worker_owner_state());
            let _ = sender.send(SharedWorkerManagerMessage::SetNetworkOnlineState(
                self.online,
            ));
            self.shared_worker_manager_hosts.insert(manager_id, host);
            self.shared_worker_managers.insert(
                key.clone(),
                SharedWorkerManagerHandle {
                    id: manager_id,
                    sender,
                    owners: HashSet::new(),
                    stays: false,
                    compile_share,
                },
            );
        }
        let manager = self
            .shared_worker_managers
            .get_mut(&key)
            .expect("The manager was there or has just been made");
        // Before the manager is told of the connection, so that what the worker compiles for this
        // page is in the right share.
        if let Some((claim, tab, share)) = claim {
            manager.compile_share.claim(claim, tab, share, holder_left);
        }
        manager.owners.insert(pipeline_id);
        // Its worker may ask in this page's name long after the page has closed.
        third_party::note_worker_connection(manager.id, pipeline_id);
        manager.stays |= request.creation.options.extended_lifetime;
        let manager = &manager.sender;
        // The manager's process holds the port that the page gives the worker (check 65).
        #[cfg(feature = "multiprocess")]
        if let Some(channels) = self.shared_worker_channels.get(&key) {
            request.port.for_each_port(&mut |port| {
                hand_port_to(&self.message_ports, &channels.admitted.record, port)
            });
        }
        let failure_reply = request.reply.clone();
        let port_id = *request.port.message_port_id();
        let blob_transfer = request.creation.url.transfer_guard();
        // <https://html.spec.whatwg.org/multipage/#dom-sharedworker>
        // Step 11. Enqueue the following steps to the shared worker manager:
        match manager.send(SharedWorkerManagerMessage::Connect(request)) {
            Ok(()) => blob_transfer.commit(),
            Err(error) => {
                warn!("Failed to send SharedWorker connection: {error}");
                self.shared_worker_managers.remove(&key);
                // Before the manager's record is closed: the request is gone, and its claim
                // with a blob URL is revoked when `blob_transfer` is dropped.
                self.take_back_shared_worker_claim(&key, &blob_transfer);
                self.forget_shared_worker_channels();
                let _ = failure_reply.send(SharedWorkerClientMessage::Error);
                if let Some(port) = self.message_ports.get(&port_id) {
                    self.handle_disentangle_messageports(port_id, port.entangled_with);
                }
            },
        }
    }

    /// The channels to the network and to storage that the manager of the shared workers of `key`
    /// is given. When the engine runs in several processes the manager is a process of its own,
    /// and gets channels of its own, which the first process checks, for a record that holds the
    /// site of the workers' origin and no other (docs/design/process-broker.md, section 5.9).
    /// They are made once for the manager; each worker that connects to it gets the same ones.
    fn shared_worker_threads(
        &mut self,
        key: &(ImmutableOrigin, bool),
        origin: &ImmutableOrigin,
        is_private: bool,
    ) -> (ResourceThreads, StorageThreads) {
        let (resource_threads, storage_threads) = if is_private {
            (
                &self.private_resource_threads,
                &self.private_storage_threads,
            )
        } else {
            (&self.public_resource_threads, &self.public_storage_threads)
        };
        #[cfg(feature = "multiprocess")]
        if opts::get().multiprocess {
            let script_sender = &self.script_sender;
            let channels = self
                .shared_worker_channels
                .entry(key.clone())
                .or_insert_with(|| {
                    let admitted = preck_broker::admit_worker(
                        preck_broker::worker_manager_label("SharedWorkerManager", origin),
                        origin,
                        resource_threads,
                        is_private,
                    );
                    let storage =
                        preck_broker::admit_storage_threads(&admitted.record, storage_threads);
                    let script_to_constellation =
                        preck_broker::admit_worker_script_to_constellation(
                            &admitted.record,
                            script_sender.clone(),
                        );
                    SharedWorkerChannels {
                        admitted,
                        storage,
                        script_to_constellation,
                        #[cfg(feature = "devtools")]
                        to_devtools: Default::default(),
                    }
                });
            return (
                channels.admitted.resource_threads.clone(),
                channels.storage.clone(),
            );
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (key, origin);
        (resource_threads.clone(), storage_threads.clone())
    }

    /// The channel to the constellation that a worker of the manager of `key` is given, for the page
    /// `pipeline_id` that connects to it. When the engine runs in several processes it is the
    /// manager's own, which the first process checks (check 37; it was the constellation's own
    /// sender), and the manager's record holds the page that connects, so that what the worker says
    /// for it passes. Otherwise it is the constellation's own, as before.
    fn shared_worker_script_sender(
        &self,
        key: &(ImmutableOrigin, bool),
        pipeline_id: PipelineId,
        webview_id: WebViewId,
    ) -> ScriptToConstellationSender {
        #[cfg(feature = "multiprocess")]
        if let Some(channels) = self.shared_worker_channels.get(key) {
            if let Some(pipeline) = self.pipelines.get(&pipeline_id) {
                let is_frame = self
                    .browsing_contexts
                    .get(&pipeline.browsing_context_id)
                    .is_some_and(|context| context.parent_pipeline_id.is_some());
                channels.admitted.record.hold_pipeline_as(
                    pipeline_id,
                    webview_id,
                    &pipeline.load_data.url,
                    is_frame,
                    self.belongs_to_its_tab(pipeline_id),
                );
                if let Some(tab_page) = &pipeline.tab_page {
                    channels
                        .admitted
                        .record
                        .set_page_of(pipeline_id, tab_page.address().clone());
                }
            }
            return channels.script_to_constellation.clone();
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (key, pipeline_id, webview_id);
        self.script_sender.clone()
    }

    /// Make the paint, font and namespace channels of the manager of `key` its own, when it is a
    /// process (check 37): they were the first process's own senders, which every manager held a
    /// copy of.
    fn admit_shared_worker_manager(
        &self,
        key: &(ImmutableOrigin, bool),
        senders: &mut SharedWorkerManagerSenders,
    ) -> Option<SharedWorkerRecord> {
        #[cfg(feature = "multiprocess")]
        if opts::get().multiprocess &&
            let Some(channels) = self.shared_worker_channels.get(key)
        {
            let record = &channels.admitted.record;
            senders.paint_api = preck_broker::admit_paint(
                record,
                self.paint_proxy.sender.clone(),
                self.paint_proxy.event_loop_waker.clone(),
            );
            senders.system_font_service_sender =
                preck_broker::admit_font_service(record, &senders.system_font_service_sender);
            senders.namespace_request_sender = preck_broker::admit_namespace_requests(
                record,
                self.process_namespace_sender.clone(),
            );
            return Some(record.clone());
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (key, senders);
        None
    }

    /// The page `pipeline_id` is closed: the shared worker managers that it connected to no longer
    /// speak for it. Their records held it from the connection on (`shared_worker_script_sender`),
    /// and the page's own process's record lets it go on `Drop for Pipeline`, which the managers'
    /// records have no part in; without this a manager kept every tab that ever connected to it,
    /// and so passed paint messages for the tab after it had gone to a page of another site
    /// (check 37, the second review of round 1). The record keeps naming it for `RELEASED_GRACE`,
    /// as a page's process does.
    fn release_pipeline_from_shared_worker_managers(&self, pipeline_id: PipelineId) {
        #[cfg(feature = "multiprocess")]
        for channels in self.shared_worker_channels.values() {
            channels.admitted.record.release_pipeline(pipeline_id);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = pipeline_id;
    }

    /// The manager of `key` did not start, or cannot be sent to: a claim on a blob URL that was
    /// handed to its process is taken back, so that dropping it revokes the token (#1143).
    fn take_back_shared_worker_claim(
        &self,
        key: &(ImmutableOrigin, bool),
        claim: &BlobUrlTransferGuard,
    ) {
        #[cfg(feature = "multiprocess")]
        if let Some(channels) = self.shared_worker_channels.get(key) {
            preck_broker::files::take_back_claim(&channels.admitted.record, claim);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (key, claim);
    }

    /// Let go of the channels of the shared worker managers that are gone, so that their gates end.
    fn forget_shared_worker_channels(&mut self) {
        #[cfg(feature = "multiprocess")]
        {
            let managers = &self.shared_worker_managers;
            self.shared_worker_channels.retain(|key, channels| {
                let kept = managers.contains_key(key);
                if !kept {
                    channels.admitted.record.close();
                }
                kept
            });
        }
    }

    /// The channel to the network that the manager of the service workers of `origin` is given:
    /// in several processes, one of its own that the first process checks, for a record that holds
    /// the site of `origin` and no other (docs/design/process-broker.md, section 5.9). The record
    /// is returned too: the manager's lifeline is watched with it.
    fn service_worker_resource_threads(
        resource_threads: &ResourceThreads,
        origin: &ImmutableOrigin,
        is_private: bool,
    ) -> (ResourceThreads, Option<SharedWorkerRecord>) {
        #[cfg(feature = "multiprocess")]
        if opts::get().multiprocess {
            let admitted = preck_broker::admit_worker(
                preck_broker::worker_manager_label("ServiceWorkerManager", origin),
                origin,
                resource_threads,
                is_private,
            );
            return (admitted.resource_threads, Some(admitted.record));
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (origin, is_private);
        (resource_threads.clone(), None)
    }

    /// <https://html.spec.whatwg.org/multipage/#permissible-worker>
    /// "the user agent has a navigable whose active document is not completely loaded"
    fn has_loading_document(&self) -> bool {
        self.browsing_contexts.values().any(|context| {
            self.pipelines
                .get(&context.pipeline_id)
                .is_some_and(|pipeline| !pipeline.completely_loaded)
        })
    }

    /// End each shared worker manager whose last page is closed: without this its process, or
    /// its thread, ran until the browser ended (issue #1210). Only the constellation sends a
    /// manager connections, so none can be on its way to one that is ended here; the next page
    /// that asks gets a new manager.
    ///
    /// While a page is loading the manager is left, so that the page after a reload can connect
    /// to the worker that the page before it had. One that was asked for a worker with
    /// `extendedLifetime` is left too: its worker goes on without a page.
    fn end_unneeded_shared_worker_managers(&mut self) {
        if self.shutting_down {
            return;
        }
        let unneeded: Vec<_> = self
            .shared_worker_managers
            .iter()
            .filter(|(_, manager)| {
                !manager.stays &&
                    !manager
                        .owners
                        .iter()
                        .any(|id| self.pipelines.contains_key(id))
            })
            .map(|(key, _)| key.clone())
            .collect();
        if unneeded.is_empty() || self.has_loading_document() {
            return;
        }
        for key in unneeded {
            if let Some(manager) = self.shared_worker_managers.remove(&key) &&
                let Err(error) = manager.sender.send(SharedWorkerManagerMessage::Exit)
            {
                warn!("Failed to stop SharedWorker manager: {error}");
            }
        }
        self.forget_shared_worker_channels();
    }

    fn shared_worker_owner_state(&self) -> SharedWorkerManagerMessage {
        let fully_active = self
            .pipelines
            .keys()
            .map(|id| (*id, self.get_activity(*id) == DocumentActivity::FullyActive))
            .collect();
        let has_loading_document = self.has_loading_document();
        SharedWorkerManagerMessage::UpdateOwners {
            fully_active,
            has_loading_document,
        }
    }

    fn update_shared_worker_lifetimes(&mut self) {
        if self.shared_worker_managers.is_empty() || self.shutting_down {
            return;
        }
        let SharedWorkerManagerMessage::UpdateOwners {
            fully_active,
            has_loading_document,
        } = self.shared_worker_owner_state()
        else {
            unreachable!()
        };
        if self.shared_worker_owner_activity == fully_active &&
            self.shared_worker_has_loading_document == has_loading_document
        {
            return;
        }
        for manager in self.shared_worker_managers.values() {
            if let Err(error) = manager
                .sender
                .send(SharedWorkerManagerMessage::UpdateOwners {
                    fully_active: fully_active.clone(),
                    has_loading_document,
                })
            {
                warn!("Failed to update SharedWorker owners: {error}");
            }
        }
        self.shared_worker_owner_activity = fully_active;
        self.shared_worker_has_loading_document = has_loading_document;
    }

    /// Returns `None` on every failure path, so callers can always reply to script.
    #[cfg(feature = "webgpu")]
    fn webgpu_chan_for_pipeline(
        &self,
        webview_id: WebViewId,
        source_pipeline_id: PipelineId,
    ) -> Option<WebGPU> {
        use webgpu::start_webgpu_thread;

        let Some(browsing_context_group) = self.browsing_context_group_for_webview_id(&webview_id)
        else {
            warn!("WebView ({webview_id:?}) not found when handling WebGPU request");
            return None;
        };
        let Some(source_pipeline) = self.pipelines.get(&source_pipeline_id) else {
            warn!("{source_pipeline_id}: ScriptMsg from closed pipeline");
            return None;
        };
        let Some(host) = registered_domain_name(source_pipeline.url()) else {
            warn!("Invalid host url");
            return None;
        };

        let mut browsing_context_group = browsing_context_group.borrow_mut();
        match browsing_context_group.webgpus.entry(host) {
            Entry::Vacant(v) => start_webgpu_thread(
                self.paint_proxy.cross_process_paint_api.clone(),
                self.webrender_wgpu
                    .webrender_external_image_id_manager
                    .clone(),
                self.webrender_wgpu.wgpu_image_map.clone(),
            )
            .map(|webgpu| {
                let msg = ScriptThreadMessage::SetWebGPUPort(webgpu.1);
                if let Err(e) = source_pipeline.event_loop.send(msg) {
                    warn!(
                        "{}: Failed to send SetWebGPUPort to pipeline ({:?})",
                        source_pipeline_id, e
                    );
                }
                v.insert(webgpu.0).clone()
            }),
            Entry::Occupied(o) => Some(o.get().clone()),
        }
    }

    #[servo_tracing::instrument(skip_all)]
    #[cfg(feature = "webgpu")]
    fn handle_wgpu_request(
        &mut self,
        webview_id: WebViewId,
        source_pipeline_id: PipelineId,
        request: ScriptToConstellationMessage,
    ) {
        let webgpu_chan = self.webgpu_chan_for_pipeline(webview_id, source_pipeline_id);
        match request {
            ScriptToConstellationMessage::RequestAdapter(response_sender, options, adapter_id) => {
                match webgpu_chan {
                    None => {
                        if let Err(e) = response_sender.send(None) {
                            warn!("Failed to send request adapter message: {}", e)
                        }
                    },
                    Some(webgpu_chan) => {
                        let adapter_request = WebGPURequest::RequestAdapter {
                            sender: response_sender,
                            options,
                            adapter_id,
                        };
                        if webgpu_chan.0.send(adapter_request).is_err() {
                            warn!("Failed to send request adapter message on WebGPU channel");
                        }
                    },
                }
            },
            ScriptToConstellationMessage::GetWebGPUChan(response_sender) => {
                if response_sender.send(webgpu_chan).is_err() {
                    warn!(
                        "{}: Failed to send WebGPU channel to pipeline",
                        source_pipeline_id
                    )
                }
            },
            _ => warn!("Wrong message type in handle_wgpu_request"),
        }
    }

    /// Say that an answer about a transfer is not taken: its router was not sent the port's
    /// messages. It counts against the process that was given the router's namespace, which
    /// for a shared worker is not that of the page the message names.
    fn refuse_port_transfer_result(&self, router_id: MessagePortRouterId, port_id: MessagePortId) {
        #[cfg(feature = "multiprocess")]
        if crate::port_transfer::refuse_answer_of(self.process_records(), router_id, port_id) {
            return;
        }
        warn!(
            "MessagePortTransferResult of {router_id:?} not taken for {port_id:?}, which it was \
             not sent"
        );
    }

    /// The records of the processes of pages and of shared workers.
    #[cfg(feature = "multiprocess")]
    fn process_records(&self) -> impl Iterator<Item = Arc<preck_broker::ProcessRecord>> {
        let pages = self
            .event_loops()
            .into_iter()
            .filter_map(|event_loop| event_loop.process_record().cloned());
        let managers = self
            .shared_worker_channels
            .values()
            .map(|channels| channels.admitted.record.clone());
        pages.chain(managers)
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_message_port_transfer_completed(
        &mut self,
        router_id: MessagePortRouterId,
        ports: Vec<MessagePortId>,
    ) {
        for port_id in ports.into_iter() {
            if let Some(info) = self.message_ports.get(&port_id) &&
                !info.state.may_answer(router_id)
            {
                self.refuse_port_transfer_result(router_id, port_id);
                continue;
            }
            let mut entry = match self.message_ports.entry(port_id) {
                Entry::Vacant(_) => {
                    warn!(
                        "Constellation received a port transfer completed msg for unknown messageport {port_id:?}",
                    );
                    continue;
                },
                Entry::Occupied(entry) => entry,
            };
            let info = entry.get_mut();
            let TransferState::CompletionInProgress(_, buffer) = &mut info.state else {
                warn!("Constellation received unexpected port transfer completed message");
                continue;
            };
            // The transfer was normally completed: what came meanwhile follows.
            let tasks = std::mem::take(buffer).into_tasks();
            info.state = TransferState::Managed(router_id);
            info.sent_off_by = None;
            info.keeper = None;
            let disentangled = info.entangled_with.is_none();
            if tasks.is_empty() {
                continue;
            }
            self.hand_ports(router_id, &tasks);
            if let Some(router) = self.message_port_routers.get(&router_id) {
                send_what_goes_after(router, port_id, tasks, disentangled);
            }
        }
    }

    fn handle_message_port_transfer_failed(
        &mut self,
        router_id: MessagePortRouterId,
        ports: FxHashMap<MessagePortId, PortTransferInfo>,
        source_pipeline_id: PipelineId,
    ) {
        if ports.is_empty() {
            return;
        }
        let sender = self.port_sender(source_pipeline_id);
        for (port_id, transfer_info) in ports.into_iter() {
            // Looked at before the entry is taken out: what is refused leaves the port as it is.
            if let Some(info) = self.message_ports.get(&port_id) &&
                !info.state.may_answer(router_id)
            {
                self.refuse_port_transfer_result(router_id, port_id);
                continue;
            }
            let Some(entry) = self.message_ports.remove(&port_id) else {
                warn!(
                    "Constellation received a port transfer completed msg for unknown messageport {port_id:?}",
                );
                continue;
            };
            let sender = sender.clone().counted_against(entry.keeper.clone());
            let new_info = match entry.state {
                TransferState::CompletionFailed(_, mut current_buffer) => {
                    // The transfer failed,
                    // and now the global has returned us the buffer we previously sent.
                    // So the next update is back to a "normal" transfer in progress.

                    // Tasks in the previous buffer are older,
                    // hence need to be added to the front of the current one.
                    current_buffer.put_back(transfer_info.port_message_queue, &sender);
                    // Update the state to transfer-in-progress.
                    MessagePortInfo {
                        state: TransferState::TransferInProgress(current_buffer),
                        entangled_with: entry.entangled_with,
                        sent_off_by: entry.sent_off_by,
                        keeper: entry.keeper,
                    }
                },
                TransferState::CompletionRequested(asker, _, mut current_buffer) => {
                    // Here, before the global who failed the last transfer could return us the buffer,
                    // another global already sent us a request to complete a new transfer.
                    // So we use the returned buffer to update
                    // the current-buffer(of new incoming messages),
                    // and we send everything to the global
                    // who is waiting for completion of the current transfer.

                    // Tasks in the previous buffer are older,
                    // hence need to be added to the front of the current one.
                    current_buffer.put_back(transfer_info.port_message_queue, &sender);
                    let disentangled = entry.entangled_with.is_none();
                    self.hand_over_port(port_id, &asker, current_buffer, disentangled);
                    MessagePortInfo::handed_over(asker, entry.entangled_with)
                },
                _ => {
                    warn!("Unexpected port transfer failed message received");
                    continue;
                },
            };
            self.message_ports.insert(port_id, new_info);
        }
    }

    /// Send `asker`, which waited for another's answer, what is kept for `port_id`: from here
    /// on it is the one that keeps the port on its way.
    fn hand_over_port(
        &mut self,
        port_id: MessagePortId,
        asker: &Asker,
        buffer: PortBacklog,
        disentangled: bool,
    ) {
        let mut tasks = buffer.into_tasks();
        let mut room = MOST_SHARED_IN_ONE_MESSAGE;
        let after = what_goes_after(&mut tasks, &mut room);
        self.hand_ports(asker.router, tasks.iter().chain(&after));
        if let Some(ipc_sender) = self.message_port_routers.get(&asker.router) {
            if ipc_sender
                .send(MessagePortMsg::CompletePendingTransfer(
                    port_id,
                    PortTransferInfo {
                        port_message_queue: tasks,
                        disentangled: disentangled && after.is_empty(),
                    },
                ))
                .is_err()
            {
                warn!("Constellation failed to send complete port transfer response.");
            }
            send_what_goes_after(ipc_sender, port_id, after, disentangled);
        } else {
            warn!("No message-port sender for {:?}", asker.router);
        }
        self.orphan_if_never_taken(port_id, asker.event_loop);
    }

    /// The process of `router` is about to be sent `tasks`: it holds the ports that they carry
    /// from now on (check 65).
    fn hand_ports<'a>(
        &self,
        router: MessagePortRouterId,
        tasks: impl IntoIterator<Item = &'a PortMessageTask>,
    ) {
        #[cfg(feature = "multiprocess")]
        {
            let mut ports = Vec::new();
            for task in tasks {
                task.data.for_each_port(&mut |port| ports.push(port));
            }
            if ports.is_empty() {
                return;
            }
            for record in self.process_records() {
                if record.may_name_as_its_own(router.namespace_id) {
                    ports
                        .iter()
                        .for_each(|port| hand_port_to(&self.message_ports, &record, *port));
                }
            }
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (router, tasks.into_iter());
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_complete_message_port_transfer(
        &mut self,
        router_id: MessagePortRouterId,
        ports: Vec<MessagePortId>,
        source_pipeline_id: PipelineId,
    ) {
        // Whoever is sent what waited keeps the port on its way from then on: what comes until
        // it has answered counts against it, and the port is given up if it ends before that.
        let (asked_by, keeper) = self.sending_of(source_pipeline_id);
        let mut response = FxHashMap::default();
        let mut room = MOST_SHARED_IN_ONE_MESSAGE;
        let mut after_response = Vec::new();
        for port_id in ports.into_iter() {
            let Some(info) = self.message_ports.get_mut(&port_id) else {
                warn!(
                    "Constellation asked to complete transfer for unknown messageport {port_id:?}",
                );
                continue;
            };
            let asker = Asker {
                router: router_id,
                event_loop: asked_by,
                keeper: keeper.clone(),
            };
            let Some(buffer) = info.asked(asker) else {
                continue;
            };
            let mut tasks = buffer.into_tasks();
            let after = what_goes_after(&mut tasks, &mut room);
            let disentangled = info.entangled_with.is_none();
            response.insert(
                port_id,
                PortTransferInfo {
                    port_message_queue: tasks,
                    disentangled: disentangled && after.is_empty(),
                },
            );
            if !after.is_empty() {
                after_response.push((port_id, after, disentangled));
            }
            self.orphan_if_never_taken(port_id, asked_by);
        }

        if !response.is_empty() {
            // Forward the buffered message-queue.
            self.hand_ports(
                router_id,
                response
                    .values()
                    .flat_map(|info| &info.port_message_queue)
                    .chain(after_response.iter().flat_map(|(_, after, _)| after)),
            );
            if let Some(ipc_sender) = self.message_port_routers.get(&router_id) {
                if ipc_sender
                    .send(MessagePortMsg::CompleteTransfer(response))
                    .is_err()
                {
                    warn!("Constellation failed to send complete port transfer response.");
                }
                for (port_id, after, disentangled) in after_response {
                    send_what_goes_after(ipc_sender, port_id, after, disentangled);
                }
            } else {
                warn!("No message-port sender for {:?}", router_id);
            }
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_reroute_messageport(
        &mut self,
        port_id: MessagePortId,
        task: PortMessageTask,
        source_pipeline_id: PipelineId,
    ) {
        let keeper = self.port_keeper(port_id);
        let sender = self.port_sender(source_pipeline_id).counted_against(keeper);
        if let Some(info) = self.message_ports.get(&port_id) &&
            let TransferState::Managed(router_id) = info.state
        {
            self.hand_ports(router_id, [&task]);
        }
        let Some(info) = self.message_ports.get_mut(&port_id) else {
            return warn!(
                "Constellation asked to re-route msg to unknown messageport {:?}",
                port_id
            );
        };
        match &mut info.state {
            TransferState::Managed(router_id) => {
                // We forward the message.
                // Note that if the port is transferred before the message is handled,
                // it will be sent back here and buffered while the transfer is ongoing.
                if let Some(ipc_sender) = self.message_port_routers.get(router_id) {
                    let _ = ipc_sender.send(MessagePortMsg::NewTask(port_id, task));
                } else {
                    warn!("No message-port sender for {:?}", router_id);
                }
            },
            TransferState::TransferInProgress(queue) |
            TransferState::CompletionInProgress(_, queue) |
            TransferState::CompletionFailed(_, queue) |
            TransferState::CompletionRequested(_, _, queue) => queue.push(task, &sender),
        }
    }

    /// Who sends a port in a message has given it up (check 65). A port that was not said to be
    /// sent off starts to wait here, and is noted as its sender's.
    fn note_carried_ports(
        &mut self,
        content: &ScriptToConstellationMessage,
        source_pipeline_id: PipelineId,
    ) {
        let mut ports = Vec::new();
        content.for_each_carried_port(&mut |port| ports.push(port));
        if ports.is_empty() {
            return;
        }
        let (sent_off_by, keeper) = self.sending_of(source_pipeline_id);
        for port_id in ports {
            let Some(info) = self.message_ports.get_mut(&port_id) else {
                continue;
            };
            let (starts_to_wait, dropped) = info.carried(sent_off_by, &keeper);
            if starts_to_wait {
                self.orphan_if_never_taken(port_id, sent_off_by);
            }
            if let Some(router_id) = dropped {
                self.drop_completion(router_id, port_id);
            }
        }
    }

    /// Tell the global of `router_id` that its request to take `port_id` gets no completion
    /// (#1760).
    fn drop_completion(&self, router_id: MessagePortRouterId, port_id: MessagePortId) {
        if let Some(router) = self.message_port_routers.get(&router_id) &&
            router
                .send(MessagePortMsg::CompletionDropped(port_id))
                .is_err()
        {
            warn!("Constellation failed to say that a port transfer is dropped.");
        }
    }

    /// The event loop that sends a port off with a message of `source_pipeline_id`, and the
    /// process that keeps the port on its way from then on.
    fn sending_of(
        &self,
        source_pipeline_id: PipelineId,
    ) -> (Option<ScriptEventLoopId>, Option<PortSender>) {
        let event_loop = self.event_loop_of_sender(source_pipeline_id);
        let sent_off_by = event_loop.as_ref().map(|event_loop| event_loop.id());
        #[cfg(feature = "multiprocess")]
        let keeper = event_loop
            .and_then(|event_loop| event_loop.process_record().cloned())
            .map(PortSender::Process);
        #[cfg(not(feature = "multiprocess"))]
        let keeper = None;
        (sent_off_by, keeper)
    }

    /// `port_id` has been sent off by `sent_off_by`: it is given up if that ends and nobody
    /// takes it (check 56).
    fn orphan_if_never_taken(
        &mut self,
        port_id: MessagePortId,
        sent_off_by: Option<ScriptEventLoopId>,
    ) {
        #[cfg(feature = "multiprocess")]
        if opts::get().multiprocess {
            self.orphaned_ports
                .shipped(port_id, sent_off_by, Instant::now());
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (port_id, sent_off_by);
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_messageport_shipped(
        &mut self,
        port_id: MessagePortId,
        source_pipeline_id: PipelineId,
    ) {
        let (sent_off_by, keeper) = self.sending_of(source_pipeline_id);
        if let Some(info) = self.message_ports.get_mut(&port_id) {
            let dropped = info.state.shipped();
            info.sent_off_by = sent_off_by;
            info.keeper = keeper;
            self.orphan_if_never_taken(port_id, sent_off_by);
            if let Some(router_id) = dropped {
                self.drop_completion(router_id, port_id);
            }
        } else {
            warn!(
                "Constellation asked to mark unknown messageport as shipped {:?}",
                port_id
            );
        }
    }

    /// The process that keeps `port_id` on its way, if it is on its way and that is known.
    fn port_keeper(&self, port_id: MessagePortId) -> Option<PortSender> {
        self.message_ports.get(&port_id)?.keeper.clone()
    }

    /// Whose a message for a port is, from the page that it came with.
    fn port_sender(&self, source_pipeline_id: PipelineId) -> PortSender {
        #[cfg(feature = "multiprocess")]
        {
            let record = self
                .event_loop_of_sender(source_pipeline_id)
                .and_then(|event_loop| event_loop.process_record().cloned());
            match record {
                Some(record) => return PortSender::Process(record),
                None if opts::get().multiprocess => return PortSender::Gone,
                None => {},
            }
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = source_pipeline_id;
        PortSender::Unbounded
    }

    /// The event loop whose message names `source_pipeline_id` as its page.
    fn event_loop_of_sender(&self, source_pipeline_id: PipelineId) -> Option<Rc<EventLoop>> {
        if let Some(pipeline) = self.pipelines.get(&source_pipeline_id) {
            return Some(pipeline.event_loop.clone());
        }
        // As for what a message names of other pages (`named_pages_are_the_senders`): a page
        // that the constellation has closed, or has not been told of, may be run by the process
        // that made its number.
        #[cfg(feature = "multiprocess")]
        return self.event_loops().into_iter().find(|event_loop| {
            event_loop
                .process_record()
                .is_some_and(|record| record.made_and_not_given_away(source_pipeline_id))
        });
        #[cfg(not(feature = "multiprocess"))]
        None
    }

    /// The process of `event_loop_id` has ended: what it sent off and nobody has taken yet is
    /// given up after [`WAIT_FOR_AN_ORPHANED_PORT`](crate::orphaned_ports).
    #[cfg(feature = "multiprocess")]
    fn orphan_ports_of(&mut self, event_loop_id: ScriptEventLoopId) {
        // Its globals answer no more: what they had already sent on does not wait for them.
        let mut gone = Vec::new();
        self.message_port_router_loops.retain(|router, event_loop| {
            let ended = *event_loop == event_loop_id;
            if ended {
                gone.push(*router);
            }
            !ended
        });
        for router in &gone {
            self.message_port_routers.remove(router);
        }
        self.end_waiting_for(|info| info.answerer_gone(|router| gone.contains(&router)));

        let ports = self
            .message_ports
            .iter()
            .filter(|(_, info)| info.sent_off_by == Some(event_loop_id) && info.state.is_waiting())
            .map(|(port_id, _)| *port_id);
        self.orphaned_ports
            .owner_ended(event_loop_id, ports, Instant::now());
    }

    /// End the ports whose time has passed, with what waits for them.
    #[cfg(feature = "multiprocess")]
    fn end_orphaned_ports(&mut self) {
        let message_ports = &self.message_ports;
        let ports = self.orphaned_ports.take_due(Instant::now(), |port_id| {
            message_ports
                .get(&port_id)
                .is_some_and(|info| info.state.is_waiting())
        });
        for port_id in ports {
            if let Some(info) = self.message_ports.get(&port_id) {
                let other = info.entangled_with;
                self.handle_disentangle_messageports(port_id, other);
            }
        }
    }

    fn handle_new_messageport_router(
        &mut self,
        router_id: MessagePortRouterId,
        message_port_callbacks: GenericCallback<MessagePortMsg>,
        source_pipeline_id: PipelineId,
    ) {
        // A shared or service worker's messages name the page that started it, but it runs in
        // another process and lives on when that one ends: its router is filed under no event loop.
        #[cfg(feature = "multiprocess")]
        if let Some(event_loop) = self.event_loop_of_sender(source_pipeline_id) &&
            event_loop
                .process_record()
                .is_some_and(|record| record.was_given_namespace(router_id.namespace_id))
        {
            self.message_port_router_loops
                .insert(router_id, event_loop.id());
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = source_pipeline_id;
        self.message_port_routers
            .insert(router_id, message_port_callbacks);
    }

    fn handle_remove_messageport_router(&mut self, router_id: MessagePortRouterId) {
        self.message_port_routers.remove(&router_id);
        #[cfg(feature = "multiprocess")]
        self.message_port_router_loops.remove(&router_id);
        self.end_waiting_for(|info| info.router_removed(router_id));
    }

    /// Apply `gone` to every port, for globals that answer no more, and send what waits to who
    /// asks for a port that no longer waits for one of them.
    fn end_waiting_for(
        &mut self,
        mut gone: impl FnMut(&mut MessagePortInfo) -> Option<(Asker, PortBacklog)>,
    ) {
        let handed: Vec<_> = self
            .message_ports
            .iter_mut()
            .filter_map(|(port_id, info)| {
                let (asker, buffer) = gone(info)?;
                Some((*port_id, asker, buffer, info.entangled_with.is_none()))
            })
            .collect();
        for (port_id, asker, buffer, disentangled) in handed {
            self.hand_over_port(port_id, &asker, buffer, disentangled);
        }
    }

    fn handle_new_messageport(&mut self, router_id: MessagePortRouterId, port_id: MessagePortId) {
        match self.message_ports.entry(port_id) {
            // If it's a new port, we should not know about it.
            Entry::Occupied(_) => warn!(
                "Constellation asked to start tracking an existing messageport {:?}",
                port_id
            ),
            Entry::Vacant(entry) => {
                let info = MessagePortInfo {
                    state: TransferState::Managed(router_id),
                    entangled_with: None,
                    sent_off_by: None,
                    keeper: None,
                };
                entry.insert(info);
            },
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_entangle_messageports(&mut self, port1: MessagePortId, port2: MessagePortId) {
        if let Some(info) = self.message_ports.get_mut(&port1) {
            info.entangled_with = Some(port2);
        } else {
            warn!(
                "Constellation asked to entangle unknown messageport: {:?}",
                port1
            );
        }
        if let Some(info) = self.message_ports.get_mut(&port2) {
            info.entangled_with = Some(port1);
        } else {
            warn!(
                "Constellation asked to entangle unknown messageport: {:?}",
                port2
            );
        }
    }

    #[servo_tracing::instrument(skip_all)]
    /// <https://html.spec.whatwg.org/multipage/#disentangle>
    fn handle_disentangle_messageports(
        &mut self,
        port1: MessagePortId,
        port2: Option<MessagePortId>,
    ) {
        // Disentangle initiatorPort and otherPort,
        // so that they are no longer entangled or associated with each other.
        // Note: If `port2` is some, then this is the first message
        // and `port1` is the initiatorPort, `port2` is the otherPort.
        // We can immediately remove the initiator.
        let initiator = self.message_ports.remove(&port1);
        // Whoever closed it, its number takes no room at its maker any more (#1600).
        #[cfg(feature = "multiprocess")]
        if initiator.is_some() {
            for record in self.process_records() {
                if record.may_name_as_its_own(port1.namespace_id) {
                    record.port_dropped(port1);
                }
            }
        }

        // Note: the none case is when otherPort sent this message
        // in response to completing its own local disentanglement.
        let Some(port2) = port2 else {
            return;
        };

        // The sender holds `port1` (check 65) and may name any port as the other one: only
        // the port that is entangled with `port1` is its to disentangle.
        if !may_disentangle(initiator.as_ref(), port2) {
            return warn!("Constellation asked to disentangle {port2:?} from a port not its own");
        }

        // Start disentanglement of the other port.
        if let Some(info) = self.message_ports.get_mut(&port2) {
            info.entangled_with = None;
            match &mut info.state {
                TransferState::Managed(router_id) => {
                    // We try to disentangle the other port now,
                    // and if it has been transfered out by the time the message is received,
                    // it will be ignored,
                    // and disentanglement will be completed as part of the transfer.
                    if let Some(ipc_sender) = self.message_port_routers.get(router_id) {
                        let _ = ipc_sender.send(MessagePortMsg::CompleteDisentanglement(port2));
                    } else {
                        warn!("No message-port sender for {:?}", router_id);
                    }
                },
                TransferState::CompletionInProgress(router_id, buffer) if buffer.is_empty() => {
                    if let Some(ipc_sender) = self.message_port_routers.get(router_id) {
                        let _ = ipc_sender.send(MessagePortMsg::CompleteDisentanglement(port2));
                    }
                },
                _ => {
                    // Note: the port is in transfer, disentanglement will complete along with it,
                    // or after what is kept for it has been sent.
                },
            }
        } else {
            warn!(
                "Constellation asked to disentangle unknown messageport: {:?}",
                port2
            );
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_service_worker_state_update_done(
        &mut self,
        worker_id: ServiceWorkerId,
        pipeline_id: PipelineId,
    ) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };
        let current = (pipeline.origin(), pipeline.event_loop.is_private());
        if let Some(manager) =
            self.service_workers_pending_update
                .done(&current, worker_id, pipeline_id)
        {
            self.finish_service_worker_install(&manager, worker_id);
        }
    }

    fn finish_service_worker_install(
        &self,
        key: &ServiceWorkerManagerKey,
        worker_id: ServiceWorkerId,
    ) {
        let Some(manager) = self.sw_managers.get(key) else {
            warn!("No service worker manager found for the origin of a job");
            return;
        };
        if manager
            .sender
            .send(ServiceWorkerMsg::FinishInstall(worker_id))
            .is_err()
        {
            warn!("Failed to send FinishInstall for worker {}", worker_id);
        }
    }

    /// <https://www.w3.org/TR/service-workers/#algorithms>
    /// Algorithms invoked from in-parallel steps run on the service worker mananager,
    /// per origin and routed by the constellation.
    #[servo_tracing::instrument(skip_all)]
    fn handle_serviceworker_algorithm(
        &mut self,
        pipeline_id: PipelineId,
        algorithm: ServiceWorkerAlgorithm,
    ) {
        let storage_key = match &algorithm {
            ServiceWorkerAlgorithm::StartRegister(job) => &job.storage_key,
            ServiceWorkerAlgorithm::Unregister(job) => &job.storage_key,
            ServiceWorkerAlgorithm::MatchServiceWorkerRegistration { storage_key, .. } => {
                storage_key
            },
        };
        let origin = storage_key.origin().clone();

        let Ok(is_private) = self.check_origin_against_pipeline(&pipeline_id, &origin) else {
            return warn!(
                "Attempt to schedule a serviceworker job from an origin not matching the origin of the job."
            );
        };

        // An embedded document has nothing to do with the workers that its site registered.
        if third_party::is_embedded(pipeline_id, &origin) {
            return warn!("Attempt to use service workers from an embedded document.");
        }

        // The worker's requests name the page that registers it.
        match &algorithm {
            ServiceWorkerAlgorithm::StartRegister(job) => third_party::note_worker_registration(
                &origin,
                is_private,
                &job.scope_url,
                &job.script_url,
                pipeline_id,
            ),
            ServiceWorkerAlgorithm::Unregister(job) => {
                third_party::note_worker_unregistration(&origin, is_private, &job.scope_url)
            },
            ServiceWorkerAlgorithm::MatchServiceWorkerRegistration { .. } => {},
        }

        // A manager's compiles count for the tab that it is started for, until a tab of its own
        // site uses it.
        let claim = self.manager_claim_of(pipeline_id, &origin);
        let holder_left = self.manager_holder_left(
            self.sw_managers
                .get(&(origin.clone(), is_private))
                .and_then(|manager| manager.compile_share.holder()),
            &origin,
        );
        let starter_share = self
            .pipelines
            .get(&pipeline_id)
            .map_or(0, |pipeline| self.compile_share_of(pipeline.webview_id));

        // This match is equivalent to Entry.or_insert_with but allows for early return.
        let manager = match self.sw_managers.entry((origin.clone(), is_private)) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let Some((own_sender, receiver)) = generic_channel::channel() else {
                    return warn!("No service worker manager for {origin:?}: no channel");
                };

                #[cfg_attr(not(feature = "multiprocess"), expect(unused_variables))]
                let (resource_threads, manager_record) = Self::service_worker_resource_threads(
                    if is_private {
                        &self.private_resource_threads
                    } else {
                        &self.public_resource_threads
                    },
                    &origin,
                    is_private,
                );

                let constellation_sender = if is_private {
                    self.private_sw_manager_sender.clone()
                } else {
                    self.sw_manager_sender.clone()
                };
                // A manager that is a process of its own speaks for its own origin only.
                #[cfg(feature = "multiprocess")]
                let constellation_sender = match &manager_record {
                    Some(record) => preck_broker::admit_service_worker_manager(
                        record,
                        &origin,
                        constellation_sender,
                    ),
                    None => constellation_sender,
                };

                // Its channel to the font service is its own as well, as a content process's is
                // (check 32): it asks under its own number, and ends no process.
                #[cfg(feature = "multiprocess")]
                let system_font_service_sender = match &manager_record {
                    Some(record) => preck_broker::admit_font_service(
                        record,
                        &self.system_font_service.to_sender(),
                    ),
                    None => self.system_font_service.to_sender(),
                };
                #[cfg(not(feature = "multiprocess"))]
                let system_font_service_sender = self.system_font_service.to_sender();

                let sw_senders = SWManagerSenders {
                    constellation_sender,
                    resource_threads,
                    own_sender: own_sender.clone(),
                    receiver,
                    paint_api: self.paint_proxy.cross_process_paint_api.clone(),
                    system_font_service_sender,
                    namespace_request_sender: self.namespace_ipc_sender.clone(),
                };
                // What a manager that is a process writes for painting is read in its own group of
                // the router (#1450); no rules are applied to it (F21). Its requests for
                // namespaces pass a gate with a thread of its own, with the rate of check 31, and
                // what it is given is noted on its record, for its service workers' numbers
                // (check 64). Its channel to the constellation is the gate above.
                #[cfg(feature = "multiprocess")]
                let sw_senders = match &manager_record {
                    Some(record) if opts::get().multiprocess => SWManagerSenders {
                        paint_api: match preck_broker::admit_paint_relay(
                            record,
                            self.paint_proxy.sender.clone(),
                            self.paint_proxy.event_loop_waker.clone(),
                        ) {
                            Ok(paint_api) => paint_api,
                            Err(error) => {
                                record.close();
                                return warn!(
                                    "No service worker manager for {origin:?}: no channel to paint ({error:?})"
                                );
                            },
                        },
                        namespace_request_sender: {
                            record.serves_service_workers_of(&origin);
                            preck_broker::admit_namespace_requests(
                                record,
                                self.process_namespace_sender.clone(),
                            )
                        },
                        ..sw_senders
                    },
                    _ => sw_senders,
                };

                let compile_share = ManagerShare::new(starter_share);
                // Before the record goes to what watches the process.
                let manager_sender = ManagerSender::new(
                    own_sender,
                    manager_record.as_ref().filter(|_| opts::get().multiprocess),
                    "service-worker-manager-port",
                );
                #[cfg(feature = "multiprocess")]
                if opts::get().multiprocess {
                    let Some((sender, receiver)) = generic_channel::channel() else {
                        if let Some(record) = &manager_record {
                            record.close();
                        }
                        return warn!("No service worker manager for {origin:?}: no lifeline");
                    };
                    let manager_origin = origin.clone();
                    let mut content =
                        ServiceWorkerUnprivilegedContent::new(sw_senders, origin, Some(sender));
                    content.wasm_compiler =
                        self.wasm_compiler.clone().zip(manager_record.as_ref()).map(
                            |(target, record)| {
                                preck_broker::admit_wasm_compiler(
                                    record,
                                    compile_share.share.clone(),
                                    target,
                                )
                            },
                        );

                    if let Ok(process) = content.spawn_multiprocess() {
                        self.process_manager.add(
                            receiver,
                            process,
                            crate::process_manager::ProcessOwner::ServiceWorkerManager {
                                key: (manager_origin, is_private),
                                private_session: self.private_session,
                            },
                            manager_record.expect("a manager's process has a record"),
                        );
                    } else {
                        return warn!("Failed to spawn process for SW manager.");
                    }
                } else {
                    let content = ServiceWorkerUnprivilegedContent::new(sw_senders, origin, None);
                    content.start::<SWF>(self.image_cache_factory.clone());
                }
                #[cfg(not(feature = "multiprocess"))]
                {
                    let content = ServiceWorkerUnprivilegedContent::new(sw_senders, origin, None);
                    content.start::<SWF>(self.image_cache_factory.clone());
                }

                entry.insert(ServiceWorkerManagerHandle {
                    sender: manager_sender,
                    compile_share,
                })
            },
        };
        if let Some((claim, tab, share)) = claim {
            manager.compile_share.claim(claim, tab, share, holder_left);
        }
        if let Err(err) = manager
            .sender
            .send(ServiceWorkerMsg::HandleAlgorithm(algorithm))
        {
            warn!("Failed to send algorithm to SW manager: {:?}", err);
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#concept-storage-broadcast>
    #[servo_tracing::instrument(skip_all)]
    fn handle_broadcast_storage_event(
        &self,
        pipeline_id: PipelineId,
        storage: WebStorageType,
        url: ServoUrl,
        key: Option<String>,
        old_value: Option<String>,
        new_value: Option<String>,
    ) {
        let Some(source_pipeline) = self.pipelines.get(&pipeline_id) else {
            warn!("Received storage event broadcast request from closed pipeline.");
            return;
        };

        // The event tells the other pages the address, so it must be one that the page can have.
        let Some(origin) = source_pipeline.origin_if_at(&url) else {
            return warn!(
                "Attempt to broadcast storage event from an origin not matching the source pipeline origin."
            );
        };

        let interested = match self
            .pipeline_interests
            .get(&ConstellationInterest::StorageEvent)
        {
            Some(set) => set,
            None => return,
        }
        .iter()
        .filter_map(|interested_id| self.pipelines.get(interested_id));

        // Step 3. Let remoteStorages be all Storage objects excluding storage whose:
        // type is storage's type
        // relevant settings object's origin is same origin with storage's relevant settings object's origin
        // and, if type is "session", whose relevant settings object's associated Document's
        // node navigable's traversable navigable is thisDocument's node navigable's
        // traversable navigable.
        for pipeline in interested {
            if pipeline.id == pipeline_id || pipeline.origin() != origin {
                continue;
            }

            // An embedded document keeps a storage of its own, which nothing else writes, and
            // hears nothing of what its site keeps.
            if third_party::is_embedded(pipeline_id, &origin) ||
                third_party::is_embedded(pipeline.id, &origin)
            {
                continue;
            }

            if !source_pipeline
                .event_loop
                .may_tell_of_storage(&pipeline.event_loop, &origin)
            {
                continue;
            }

            if storage == WebStorageType::Session &&
                pipeline.webview_id != source_pipeline.webview_id
            {
                continue;
            }

            let msg = ScriptThreadMessage::DispatchStorageEvent(
                pipeline.id,
                storage,
                url.clone(),
                key.clone(),
                old_value.clone(),
                new_value.clone(),
            );
            if let Err(err) = pipeline.event_loop.send(msg) {
                warn!(
                    "{}: Failed to broadcast storage event to pipeline ({:?}).",
                    pipeline.id, err
                );
            }
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_exit(&mut self) {
        debug!("Handling exit.");

        if self.shutting_down {
            return;
        }
        self.shutting_down = true;
        // A page cannot hold the browser open: see `run`.
        self.quit_deadline = Some(Instant::now() + QUIT_WAIT);

        for manager in self.shared_worker_managers.values() {
            if let Err(error) = manager.sender.send(SharedWorkerManagerMessage::Exit) {
                warn!("Failed to stop SharedWorker manager: {error}");
            }
        }

        // The pages run their last handlers as they are closed. A script that still runs after
        // `EXIT_COMPONENT_WAIT` is ended by the hang monitor.
        for event_loop in self.event_loops() {
            self.tell_event_loop_to_end(&event_loop);
        }

        // Close the top-level browsing contexts
        let browsing_context_ids: Vec<_> = self
            .browsing_contexts
            .values()
            .filter(|browsing_context| browsing_context.is_top_level())
            .map(|browsing_context| (browsing_context.webview_id, browsing_context.id))
            .collect();
        for (webview_id, browsing_context_id) in browsing_context_ids {
            debug!(
                "{}: Removing top-level browsing context",
                browsing_context_id
            );
            self.close_browsing_context(webview_id, browsing_context_id);
        }

        // Close any pending changes and pipelines
        let pending_changes: Vec<_> = self
            .webviews
            .values_mut()
            .flat_map(|webview| webview.pending_changes.drain(..))
            .collect();
        for pending in pending_changes {
            debug!(
                "{}: Removing pending browsing context",
                pending.browsing_context_id
            );
            self.close_browsing_context(pending.webview_id, pending.browsing_context_id);
            debug!("{}: Removing pending pipeline", pending.new_pipeline_id);
            self.close_pipeline(pending.new_pipeline_id, DiscardBrowsingContext::Yes);
        }

        // In case there are browsing contexts which weren't attached, we close them.
        let browsing_context_ids: Vec<_> = self
            .browsing_contexts
            .iter()
            .map(|(browsing_context_id, browsing_context)| {
                (*browsing_context_id, browsing_context.webview_id)
            })
            .collect();

        for (browsing_context_id, webview_id) in browsing_context_ids {
            debug!(
                "{}: Removing detached browsing context",
                browsing_context_id
            );
            self.close_browsing_context(webview_id, browsing_context_id);
        }

        // In case there are pipelines which weren't attached to the pipeline tree, we close them.
        let pipeline_ids: Vec<PipelineId> = self.pipelines.keys().cloned().collect();
        for pipeline_id in pipeline_ids {
            debug!("{}: Removing detached pipeline", pipeline_id);
            self.close_pipeline(pipeline_id, DiscardBrowsingContext::Yes);
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_shutdown(&mut self) {
        debug!("Handling shutdown.");

        for join_handle in self.event_loop_join_handles.drain(..) {
            if self.gave_up_on_pages && !join_handle.is_finished() {
                continue;
            }
            if join_handle.join().is_err() {
                error!("Failed to join on a script-thread.");
            }
        }

        self.mem_profiler_chan.send(mem::ProfilerMsg::Exit);

        // In single process mode, join on the background hang monitor worker thread.
        drop(self.background_monitor_register.take());
        // The monitor's thread ends when every script thread has left it.
        if let Some(join_handle) = self.background_monitor_register_join_handle.take() &&
            !self.gave_up_on_pages &&
            join_handle.join().is_err()
        {
            error!("Failed to join on the bhm background thread.");
        }

        // At this point, there are no active pipelines,
        // so we can safely block on other threads, without worrying about deadlock.
        // Channels to receive signals when threads are done exiting.
        // A thread whose answer has no channel is not told to leave, and not waited for.
        let core_exit = generic_channel::oneshot();
        let public_client_storage_exit = exit_channel("public client storage");
        let private_client_storage_exit = exit_channel("private client storage");
        let private_cache_storage_exit = exit_channel("private cache storage");
        let public_cache_storage_exit = exit_channel("public cache storage");
        let public_indexeddb_exit = exit_channel("public indexeddb");
        let private_indexeddb_exit = exit_channel("private indexeddb");
        let public_web_storage_exit = exit_channel("public web storage");
        let private_web_storage_exit = exit_channel("private web storage");

        for (_, resource_threads, storage_threads) in self.ended_private_sessions.drain(..) {
            Self::retire_private_threads(&resource_threads, &storage_threads);
        }
        // The network thread of the private session of now leaves too.
        let _ = self
            .private_resource_threads
            .send(net_traits::CoreResourceMsg::RetirePrivateSession);

        debug!("Exiting core resource threads.");
        let core_ipc_receiver = match core_exit {
            Some((sender, receiver)) => {
                if let Err(e) = self
                    .public_resource_threads
                    .send(net_traits::CoreResourceMsg::Exit(sender))
                {
                    warn!("Exit resource thread failed ({})", e);
                }
                Some(receiver)
            },
            None => {
                warn!("The resource thread is not told to exit: no channel could be made");
                None
            },
        };

        #[cfg(feature = "devtools")]
        if let Some(ref chan) = self.devtools_sender {
            debug!("Exiting devtools.");
            let msg = DevtoolsControlMsg::FromChrome(ChromeToDevtoolsControlMsg::ServerExitMsg);
            if let Err(e) = chan.send(msg) {
                warn!("Exit devtools failed ({:?})", e);
            }
        }

        debug!("Exiting public client storage thread.");
        if let Some((sender, _)) = &public_client_storage_exit &&
            let Err(e) = generic_channel::GenericSend::send(
                &self.public_storage_threads,
                ClientStorageThreadMessage::Exit(sender.clone()),
            )
        {
            warn!("Exit public client storage thread failed ({})", e);
        }
        debug!("Exiting private client storage thread.");
        if let Some((sender, _)) = &private_client_storage_exit &&
            let Err(e) = generic_channel::GenericSend::send(
                &self.private_storage_threads,
                ClientStorageThreadMessage::Exit(sender.clone()),
            )
        {
            warn!("Exit private client storage thread failed ({})", e);
        }

        debug!("Exiting public cache storage thread.");
        if let Some((sender, _)) = &public_cache_storage_exit &&
            let Err(e) = generic_channel::GenericSend::send(
                &self.public_storage_threads,
                CacheStorageThreadMessage::Exit(sender.clone()),
            )
        {
            warn!("Exit public cache storage thread failed ({})", e);
        }
        debug!("Exiting private cache storage thread.");
        if let Some((sender, _)) = &private_cache_storage_exit &&
            let Err(e) = generic_channel::GenericSend::send(
                &self.private_storage_threads,
                CacheStorageThreadMessage::Exit(sender.clone()),
            )
        {
            warn!("Exit private cache storage thread failed ({})", e);
        }

        debug!("Exiting public indexeddb resource threads.");
        if let Some((sender, _)) = &public_indexeddb_exit &&
            let Err(e) =
                self.public_storage_threads
                    .send(IndexedDBThreadMsg::Sync(SyncOperation::Exit(
                        sender.clone(),
                    )))
        {
            warn!("Exit public indexeddb thread failed ({})", e);
        }

        debug!("Exiting private indexeddb resource threads.");
        if let Some((sender, _)) = &private_indexeddb_exit &&
            let Err(e) =
                self.private_storage_threads
                    .send(IndexedDBThreadMsg::Sync(SyncOperation::Exit(
                        sender.clone(),
                    )))
        {
            warn!("Exit private indexeddb thread failed ({})", e);
        }

        debug!("Exiting public web storage thread.");
        if let Some((sender, _)) = &public_web_storage_exit &&
            let Err(e) = generic_channel::GenericSend::send(
                &self.public_storage_threads,
                WebStorageThreadMsg::Exit(sender.clone()),
            )
        {
            warn!("Exit public web storage thread failed ({})", e);
        }

        debug!("Exiting private web storage thread.");
        if let Some((sender, _)) = &private_web_storage_exit &&
            let Err(e) = generic_channel::GenericSend::send(
                &self.private_storage_threads,
                WebStorageThreadMsg::Exit(sender.clone()),
            )
        {
            warn!("Exit private web storage thread failed ({})", e);
        }

        #[cfg(feature = "bluetooth")]
        {
            debug!("Exiting bluetooth thread.");
            if let Err(e) = self.bluetooth_ipc_sender.send(BluetoothRequest::Exit) {
                warn!("Exit bluetooth thread failed ({})", e);
            }
        }

        debug!("Exiting service worker manager thread.");
        for (_, mgr) in self.sw_managers.drain() {
            if let Err(e) = mgr.sender.send(ServiceWorkerMsg::Exit) {
                warn!("Exit service worker manager failed ({})", e);
            }
        }

        let canvas_exit_receiver = if let Some((canvas_sender, _)) = self.canvas.get() {
            debug!("Exiting Canvas Paint thread.");
            let (canvas_exit_sender, canvas_exit_receiver) = unbounded();
            if let Err(e) = canvas_sender.send(ConstellationCanvasMsg::Exit(canvas_exit_sender)) {
                warn!("Exit Canvas Paint thread failed ({})", e);
            }
            Some(canvas_exit_receiver)
        } else {
            None
        };

        debug!("Exiting WebGPU threads.");
        #[cfg(feature = "webgpu")]
        {
            let receivers: Vec<_> = self
                .webviews
                .values()
                .flat_map(|webview| {
                    // This `take` is necessary as it ensures that WebViews that
                    // share a BrowsingContextGroup don't have their WebGPU
                    // entries processed more than once.
                    std::mem::take(&mut webview.browsing_context_group().borrow_mut().webgpus)
                })
                .filter_map(|(_, webgpu)| {
                    let Some((sender, receiver)) = generic_channel::oneshot() else {
                        warn!("A WebGPU thread is not told to exit: no channel could be made");
                        return None;
                    };
                    webgpu.exit(sender).is_ok().then_some(receiver)
                })
                .collect();

            for receiver in receivers {
                if let Err(error) = receiver.recv() {
                    warn!("Failed to receive exit response from WebGPU: {error:?}.");
                }
            }
        }

        debug!("Exiting GLPlayer thread.");
        WindowGLContext::get().exit();

        // Wait for the canvas thread to exit before shutting down the font service, as
        // canvas might still be using the system font service before shutting down.
        if let Some(canvas_exit_receiver) = canvas_exit_receiver {
            let _ = canvas_exit_receiver.recv();
        }

        debug!("Exiting the system font service thread.");
        self.system_font_service.exit();

        // Receive exit signals from threads.
        if let Some(receiver) = core_ipc_receiver &&
            let Err(e) = receiver.recv()
        {
            warn!("Exit resource thread failed ({:?})", e);
        }
        let storage_deadline = Instant::now() + STORAGE_EXIT_WAIT;
        let wait = |what, channel| wait_for_exit(what, channel, storage_deadline);
        wait("public client storage", public_client_storage_exit);
        wait("private client storage", private_client_storage_exit);
        wait("private cache storage", private_cache_storage_exit);
        wait("public cache storage", public_cache_storage_exit);
        wait("public indexeddb", public_indexeddb_exit);
        wait("private indexeddb", private_indexeddb_exit);
        wait("public web storage", public_web_storage_exit);
        wait("private web storage", private_web_storage_exit);

        debug!("Shutting-down IPC router thread in constellation.");
        ROUTER.shutdown();

        debug!("Shutting-down the async runtime in constellation.");
        self.async_runtime.shutdown();

        // What a content process wrote as it ended is still in its pipe (issue #936).
        #[cfg(feature = "multiprocess")]
        preck_process::drain_child_output(std::time::Duration::from_secs(1));
    }

    /// Stops waiting for all pending service worker state updates for the given pipeline.
    fn stop_waiting_for_pending_service_worker_state_update(&mut self, pipeline_id: &PipelineId) {
        // Remove the pipeline, and message the sw manager where no pipelines are left.
        for (manager, worker_id) in self.service_workers_pending_update.page_gone(*pipeline_id) {
            self.finish_service_worker_install(&manager, worker_id);
        }
    }

    fn handle_pipeline_exited(&mut self, pipeline_id: PipelineId, exit_source: PipelineExitSource) {
        debug!("{}: Exited", pipeline_id);
        // Also here: a page that is being closed may still have asked for a lock.
        self.release_screen_wake_lock(pipeline_id);
        self.release_pipeline_from_shared_worker_managers(pipeline_id);
        for manager in self.shared_worker_managers.values() {
            if let Err(error) = manager
                .sender
                .send(SharedWorkerManagerMessage::RemoveOwner(pipeline_id))
            {
                warn!("Failed to remove SharedWorker owner: {error}");
            }
        }
        self.remove_worker_animation_frame_providers_for_pipeline(pipeline_id);

        let Some(pipeline) = self.pipelines.remove(&pipeline_id) else {
            return;
        };
        self.tell_storage_of_tabs(pipeline.event_loop.is_private());
        self.doubt_title_of_page(
            pipeline.webview_id,
            pipeline.browsing_context_id,
            pipeline.id,
        );

        self.fail_javascript_evaluations(pipeline_id);
        self.fail_pdfs(pipeline_id);
        self.stop_waiting_for_pending_service_worker_state_update(&pipeline_id);

        // The media process of a page ends when its content process holds the page no more.
        #[cfg(feature = "multiprocess")]
        if !self.pipelines.values().any(|other| {
            other.webview_id == pipeline.webview_id &&
                other.event_loop.id() == pipeline.event_loop.id()
        }) {
            self.media_processes
                .end_page(pipeline.event_loop.id(), pipeline.webview_id);
        }

        // The network keeps the answers of the page's preloads; no request will use them now.
        // Every way a page goes ends here, the loss of its process too.
        let resource_threads = if pipeline.event_loop.is_private() {
            &self.private_resource_threads
        } else {
            &self.public_resource_threads
        };
        if let Err(error) = resource_threads.send(
            net_traits::CoreResourceMsg::ForgetPreloadsOfPage(pipeline_id),
        ) {
            warn!("Failed to forget the preloads of {pipeline_id}: {error}");
        }

        // Let the embedding layer release resources it is holding on this pipeline's behalf.
        self.constellation_to_embedder_proxy
            .send(ConstellationToEmbedderMsg::PipelineExited(pipeline_id));

        // Clean up any registered interests for this pipeline.
        self.pipeline_interests.retain(|_, set| {
            set.remove(&pipeline_id);
            !set.is_empty()
        });

        // Now that the Script and Constellation parts of Servo no longer have a reference to
        // this pipeline, tell `Paint` that it has shut down. This is delayed until the
        // last moment.
        self.paint_proxy.send(PaintMessage::PipelineExited(
            pipeline.webview_id,
            pipeline.id,
            exit_source,
        ));
    }

    /// A page says that it has sent the embedder a title or an icon. One that was left, and is
    /// kept in the history, may have been busy and not have heard of it yet (issue #2316). A
    /// page on its way to the tab hears of it when it gets there, and says both again. What a
    /// left page in another content process than the page shown sends is not passed on to the
    /// embedder, so the page shown is not asked then, however often that page sets its title.
    fn handle_title_changed(&mut self, pipeline_id: PipelineId, title: String) {
        let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) else {
            return;
        };
        pipeline.title = title;
        let (webview_id, browsing_context_id) = (pipeline.webview_id, pipeline.browsing_context_id);
        let own_process = pipeline
            .event_loop
            .is_in_own_process()
            .then(|| pipeline.event_loop.id());
        let unheard = own_process.is_some_and(|event_loop_id| {
            self.browsing_contexts
                .get(&BrowsingContextId::from(webview_id))
                .and_then(|shown| self.pipelines.get(&shown.pipeline_id))
                .is_some_and(|shown| shown.event_loop.id() != event_loop_id)
        });
        let pending = self.webviews.get(&webview_id).is_some_and(|webview| {
            webview
                .pending_changes
                .iter()
                .any(|change| change.new_pipeline_id == pipeline_id)
        });
        if !pending && !unheard {
            self.doubt_title_of_page(webview_id, browsing_context_id, pipeline_id);
        }
    }

    /// A title and an icon go from their document to the embedder directly, also from a page
    /// that is not the one shown: the `about:blank` of a new tab, made after the address given
    /// to the tab has loaded (issue #2308), or a page that was left (issue #2316). The embedder
    /// keeps the last one, so the page shown is asked for its own.
    fn doubt_title_of_page(
        &mut self,
        webview_id: WebViewId,
        browsing_context_id: BrowsingContextId,
        pipeline_id: PipelineId,
    ) {
        let top_level = BrowsingContextId::from(webview_id);
        let shown = self.browsing_contexts.get(&top_level);
        if browsing_context_id != top_level ||
            shown.is_some_and(|shown| shown.pipeline_id == pipeline_id)
        {
            return;
        }
        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            webview.title_in_doubt = true;
        }
        self.ask_for_doubted_title(webview_id);
    }

    /// Has the page shown say its title and icon again, if the embedder may have another page's.
    /// With a page still on its way to the tab this waits for it: its title may be out already.
    fn ask_for_doubted_title(&mut self, webview_id: WebViewId) {
        let top_level = BrowsingContextId::from(webview_id);
        let Some(shown) = self.browsing_contexts.get(&top_level) else {
            return;
        };
        let shown = shown.pipeline_id;
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        if !webview.title_in_doubt ||
            webview
                .pending_changes
                .iter()
                .any(|change| change.browsing_context_id == top_level)
        {
            return;
        }
        webview.title_in_doubt = false;
        self.send_message_to_pipeline(
            shown,
            ScriptThreadMessage::GetTitle(shown),
            "Title asked of a closed pipeline",
        );
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_send_error(&mut self, pipeline_id: PipelineId, error: SendError) {
        error!("Error sending message to {pipeline_id:?}: {error}",);

        // Ignore errors from unknown Pipelines.
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };

        // A script event loop in a process of its own cannot be reached any more, so the whole
        // process is lost, not only this pipeline. Treating it so means that the other pipelines
        // in it are reported at once and that the crash page is not put in the dead process again.
        if pipeline.event_loop.is_in_own_process() {
            let event_loop_id = pipeline.event_loop.id();
            return self.handle_event_loop_lost(
                event_loop_id,
                format!("The content process of this page could not be reached ({error})"),
            );
        }

        // Treat send error the same as receiving a panic message
        self.handle_panic_in_webview(
            pipeline.webview_id,
            &format!("Send failed ({error})"),
            &None,
        );
    }

    /// The script event loop `event_loop_id` can no longer run its pages: its process has ended,
    /// or cannot be reached. Every tab that had a page in it is told to the embedder
    /// (`WebViewDelegate::notify_crashed`, once for each tab) and shows a crash page that can be
    /// reloaded, exactly as after a panic in a script thread. A process that ended after its last
    /// page was closed has nothing to report.
    fn handle_event_loop_lost(&mut self, event_loop_id: ScriptEventLoopId, reason: String) {
        if self.shutting_down {
            return;
        }

        // Nothing new may be put in the lost event loop, or the crash page of the tab that was in
        // it would be started in the process that is gone.
        for webview in self.webviews.values() {
            webview
                .browsing_context_group()
                .borrow_mut()
                .event_loops
                .retain(|_, event_loop| {
                    event_loop
                        .upgrade()
                        .is_some_and(|event_loop| event_loop.id() != event_loop_id)
                });
        }

        // Pages that were already asked to close are not what any tab shows: they are only
        // forgotten. A process that is ended with no other page crashes no tab.
        let (closing, open): (Vec<_>, Vec<_>) = self
            .pipelines
            .values()
            .filter(|pipeline| pipeline.event_loop.id() == event_loop_id)
            .map(|pipeline| {
                let closing = pipeline.event_loop.is_closing_pipeline(pipeline.id);
                (pipeline.id, closing)
            })
            .partition(|(_, closing)| *closing);
        for (pipeline_id, _) in closing {
            self.handle_pipeline_exited(pipeline_id, PipelineExitSource::all());
        }
        if open.is_empty() {
            return;
        }
        warn!("{event_loop_id:?}: {reason}");
        self.handle_panic(Some(event_loop_id), reason, None);
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_panic(
        &mut self,
        event_loop_id: Option<ScriptEventLoopId>,
        reason: String,
        backtrace: Option<String>,
    ) {
        if self.hard_fail {
            // It's quite difficult to make Servo exit cleanly if some threads have failed.
            // Hard fail exists for test runners so we crash and that's good enough.
            error!("Pipeline failed in hard-fail mode.  Crashing!");
            process::exit(1);
        }

        let Some(event_loop_id) = event_loop_id else {
            return;
        };
        debug!("Panic handler for {event_loop_id:?}: {reason:?}",);

        let mut webview_ids = HashSet::new();
        let mut crashed_pipelines = Vec::new();
        for pipeline in self.pipelines.values() {
            if pipeline.event_loop.id() == event_loop_id {
                crashed_pipelines.push(pipeline.id);
                webview_ids.insert(pipeline.webview_id);
            }
        }

        let lost: FxHashSet<PipelineId> = crashed_pipelines.iter().copied().collect();
        for webview_id in webview_ids {
            self.handle_lost_pages(webview_id, &lost, &reason, &backtrace);
        }

        for pipeline_id in crashed_pipelines {
            self.close_pipeline(pipeline_id, DiscardBrowsingContext::No);
            // The pipeline is now unreachable, so we should consider it gone. We should
            // not try to send any subsequent messages to this pipeline. all() here ensures
            // that `Paint` cleans up the pipeline display immediately without waiting for
            // confirmation from the event loop.
            self.handle_pipeline_exited(pipeline_id, PipelineExitSource::all());
        }
    }

    /// The pages `lost` are gone. Only if the tab's own page is among them, or the one that it
    /// is loading, is the tab said to have crashed. A frame shows the crash page in its own
    /// place, and a page that only the history holds is loaded again when the person goes back.
    fn handle_lost_pages(
        &mut self,
        webview_id: WebViewId,
        lost: &FxHashSet<PipelineId>,
        reason: &str,
        backtrace: &Option<String>,
    ) {
        let top_level = BrowsingContextId::from(webview_id);
        // The tab's page is lost with whatever was loading (issue #1383). The history goes back
        // to the entry of that page first, so that the crash page is put there.
        let shown = self
            .browsing_contexts
            .get(&top_level)
            .map(|context| context.pipeline_id)
            .filter(|pipeline_id| lost.contains(pipeline_id));
        if let Some(shown) = shown {
            self.end_loads_of_lost_tab(webview_id, shown);
            // A send to the lost process that failed there has seen to all of this already.
            if !self.pipelines.contains_key(&shown) {
                return;
            }
        }
        let Some(webview) = self.webviews.get(&webview_id) else {
            return warn!("Lost pages of unknown WebView: {webview_id:?}");
        };
        let pending: FxHashSet<PipelineId> = webview
            .pending_changes
            .iter()
            .map(|change| change.new_pipeline_id)
            .collect();
        let pages: Vec<(PipelineId, BrowsingContextId)> = lost
            .iter()
            .filter_map(|pipeline_id| self.pipelines.get(pipeline_id))
            .filter(|pipeline| pipeline.webview_id == webview_id)
            .map(|pipeline| (pipeline.id, pipeline.browsing_context_id))
            .collect();
        for (pipeline_id, context_id) in &pages {
            if !pending.contains(pipeline_id) &&
                !is_shown(&self.pipelines, &self.browsing_contexts, *pipeline_id)
            {
                self.load_again_from_history(webview_id, *context_id, *pipeline_id);
            }
        }

        if shown.is_some() {
            return self.handle_panic_in_webview(webview_id, reason, backtrace);
        }

        for (pipeline_id, context_id) in pages {
            if self.is_in_a_lost_page(webview_id, context_id, lost) {
                continue;
            }
            if pending.contains(&pipeline_id) {
                self.replace_pending_load(webview_id, pipeline_id, reason, backtrace);
            } else if is_shown(&self.pipelines, &self.browsing_contexts, pipeline_id) {
                self.replace_lost_frame(webview_id, context_id, pipeline_id, reason, backtrace);
            }
        }
    }

    /// The page `shown` of a tab is lost: what the tab and its frames were loading ends, and
    /// the history is on the entry of the documents shown again, as before a traversal. What
    /// waited behind a traversal is not applied to the crash page.
    fn end_loads_of_lost_tab(&mut self, webview_id: WebViewId, shown: PipelineId) {
        self.drop_queued_history_traversals(webview_id);
        let top_level = BrowsingContextId::from(webview_id);
        let (distance, pipelines_to_close) =
            self.end_pending_load(webview_id, top_level, true, Some(shown));
        if distance != 0 {
            self.notify_history_changed(webview_id);
        }
        self.close_ended_pipelines(webview_id, pipelines_to_close);
    }

    /// Whether one of the pages that hold the frame `context_id` is among `lost`.
    fn is_in_a_lost_page(
        &self,
        webview_id: WebViewId,
        context_id: BrowsingContextId,
        lost: &FxHashSet<PipelineId>,
    ) -> bool {
        let parent_of =
            |context_id: BrowsingContextId| match self.browsing_contexts.get(&context_id) {
                Some(context) => context.parent_pipeline_id,
                // A frame whose first document has not come.
                None => self.webviews.get(&webview_id).and_then(|webview| {
                    webview
                        .pending_changes
                        .iter()
                        .filter(|change| change.browsing_context_id == context_id)
                        .find_map(|change| change.new_browsing_context_info.as_ref())
                        .and_then(|info| info.parent_pipeline_id)
                }),
            };
        let mut parent = parent_of(context_id);
        while let Some(pipeline_id) = parent {
            if lost.contains(&pipeline_id) {
                return true;
            }
            parent = self
                .pipelines
                .get(&pipeline_id)
                .and_then(|pipeline| parent_of(pipeline.browsing_context_id));
        }
        false
    }

    /// Makes the history load the lost page `pipeline_id` again, at every entry that it made.
    /// Returns what stands for the entry that the history is at.
    fn load_again_from_history(
        &mut self,
        webview_id: WebViewId,
        browsing_context_id: BrowsingContextId,
        pipeline_id: PipelineId,
    ) -> Option<NeedsToReload> {
        let load_data = load_from_history(self.refresh_load_data(pipeline_id)?);
        let on_entry = self.pipelines.get(&pipeline_id)?.history_entry_key;
        let webview = self.webviews.get_mut(&webview_id)?;
        let mut entry_keys = webview.session_history.entry_keys_in_order(pipeline_id);
        // History has cut all but one of the page's entries, or it never had another: the one
        // that the page is on, which a reload may have renamed.
        if entry_keys.is_empty() {
            entry_keys.push(on_entry);
        }
        // The first entry stays with the lost page's id.
        let mut documents = vec![pipeline_id];
        let present = webview.session_history.split_lost_document(
            browsing_context_id,
            pipeline_id,
            load_data,
            || {
                let id = PipelineId::new();
                documents.push(id);
                id
            },
        );
        webview
            .kept_entry_scrolls
            .split_lost_page(pipeline_id, documents.into_iter().zip(entry_keys));
        Some(present)
    }

    /// Shows the crash page in the frame `browsing_context_id`, whose page `pipeline_id` is
    /// gone. The page around it stays.
    fn replace_lost_frame(
        &mut self,
        webview_id: WebViewId,
        browsing_context_id: BrowsingContextId,
        pipeline_id: PipelineId,
        reason: &str,
        backtrace: &Option<String>,
    ) {
        let Some(context) = self.browsing_contexts.get(&browsing_context_id) else {
            return warn!("{browsing_context_id}: lost frame is missing");
        };
        let parent_pipeline_id = context.parent_pipeline_id;
        let viewport_details = context.viewport_details;
        let is_private = context.is_private;
        let Some(old_load_data) = self.refresh_load_data(pipeline_id) else {
            return warn!("{pipeline_id}: lost frame is missing");
        };
        let opener = self
            .pipelines
            .get(&pipeline_id)
            .and_then(|pipeline| pipeline.opener);
        let state = self.history_state_to_keep_through_crash(pipeline_id);
        let Some(replace) =
            self.load_again_from_history(webview_id, browsing_context_id, pipeline_id)
        else {
            return;
        };

        // What the frame was loading ends with it.
        let pending = self
            .webviews
            .get_mut(&webview_id)
            .map(|webview| {
                webview.remove_pending_changes_for_browsing_context_id(browsing_context_id)
            })
            .unwrap_or_default();
        for change in pending {
            self.close_pipeline(change.new_pipeline_id, DiscardBrowsingContext::No);
        }

        if old_load_data.crash.is_some() {
            return error!("crash page crashed");
        }

        let new_pipeline_id = PipelineId::new();
        self.new_pipeline(
            new_pipeline_id,
            browsing_context_id,
            webview_id,
            parent_pipeline_id,
            opener,
            viewport_details,
            crash_load_data(&old_load_data, reason, backtrace),
            is_private,
            TargetSnapshotParams::default(),
            None,
            None,
            None,
            None,
        );
        self.keep_history_state_of_lost_page(webview_id, new_pipeline_id, state);
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        webview.add_pending_change(SessionHistoryChange {
            webview_id,
            browsing_context_id,
            new_pipeline_id,
            replace: Some(replace),
            new_browsing_context_info: None,
            viewport_details,
            history_distance: 0,
            asked_by: LoadAskedBy::History,
            cuts_ties: None,
            in_place_of_lost_page: true,
        });
    }

    /// A load ends in the crash page: the process of the new page is gone. The page shown in
    /// its place so far stays until the crash page is there.
    fn replace_pending_load(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        reason: &str,
        backtrace: &Option<String>,
    ) {
        let Some(old_load_data) = self.refresh_load_data(pipeline_id) else {
            return warn!("{pipeline_id}: lost load is missing");
        };
        let opener = self
            .pipelines
            .get(&pipeline_id)
            .and_then(|pipeline| pipeline.opener);
        // The crash page of a tab or a frame is lost before it is there. The load ends as by
        // Stop, or the history would stay on the entry that the load was for (issues #1383 and
        // #1727). A frame whose first document has not come has no entry to go back to. One
        // Back can load the tab's page and a frame: the loss of the frame's crash page leaves
        // the tab's load, and the history, as they are.
        let top_level = BrowsingContextId::from(webview_id);
        if old_load_data.crash.is_some() &&
            let Some(webview) = self.webviews.get(&webview_id) &&
            let Some(change) = webview.pending_change_for_pipeline(pipeline_id) &&
            self.browsing_contexts
                .contains_key(&change.browsing_context_id) &&
            (change.browsing_context_id == top_level ||
                !webview.pending_changes.iter().any(|other| {
                    other.browsing_context_id == top_level && other.history_distance != 0
                }))
        {
            let context_id = change.browsing_context_id;
            // The crash page of a frame that has no step in the history has nothing to do
            // with the Backs that wait.
            if context_id == top_level || change.history_distance != 0 {
                self.drop_queued_history_traversals(webview_id);
            }
            // A traversal leaves the crash page of a frame pending. The process of this one is
            // gone, so it ends like any load.
            if let Some(webview) = self.webviews.get_mut(&webview_id) {
                for change in &mut webview.pending_changes {
                    if change.new_pipeline_id == pipeline_id {
                        change.in_place_of_lost_page = false;
                    }
                }
            }
            let (_, pipelines_to_close) =
                self.end_pending_load(webview_id, context_id, false, None);
            self.notify_history_changed(webview_id);
            self.set_frame_tree_for_webview(webview_id);
            self.close_ended_pipelines(webview_id, pipelines_to_close);
            if context_id == top_level {
                self.tell_embedder_of_crash(webview_id, reason.to_owned(), backtrace.clone());
            } else {
                self.settle_frame_if_no_load_is_coming(webview_id, context_id);
            }
            return error!("crash page crashed");
        }
        let Some(mut change) = self
            .webviews
            .get_mut(&webview_id)
            .and_then(|webview| webview.remove_pending_change_for_pipeline(pipeline_id))
        else {
            return;
        };
        let context = self.browsing_contexts.get(&change.browsing_context_id);
        let (parent_pipeline_id, is_private) = match change.new_browsing_context_info {
            Some(ref info) => (info.parent_pipeline_id, info.is_private),
            None => match context {
                Some(context) => (context.parent_pipeline_id, context.is_private),
                None => return warn!("{pipeline_id}: lost load of a closed frame"),
            },
        };
        let is_tab = change.browsing_context_id == BrowsingContextId::from(webview_id);
        if old_load_data.crash.is_some() {
            if is_tab {
                self.tell_embedder_of_crash(webview_id, reason.to_owned(), backtrace.clone());
            }
            return error!("crash page crashed");
        }

        // The group that was made for a page without ties may still know the lost event loop.
        if let Some(cut) = change.cuts_ties.as_mut() {
            cut.group = Default::default();
        }
        let new_pipeline_id = PipelineId::new();
        self.new_pipeline(
            new_pipeline_id,
            change.browsing_context_id,
            webview_id,
            parent_pipeline_id,
            opener.filter(|_| is_tab && change.cuts_ties.is_none()),
            change.viewport_details,
            crash_load_data(&old_load_data, reason, backtrace),
            is_private,
            TargetSnapshotParams::default(),
            None,
            change.cuts_ties.as_ref().map(|cut| &cut.group),
            None,
            None,
        );
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        if let Some(traversal) = webview.ongoing_history_traversal_request.as_mut() &&
            traversal.pipelines_awaiting_activation.remove(&pipeline_id)
        {
            traversal
                .pipelines_awaiting_activation
                .insert(new_pipeline_id);
        }
        // A load from history keeps the entry that it was for, so that the crash page gets there.
        // The tab's page goes into the history as the lost one would have.
        let replace = match change.replace {
            Some(NeedsToReload::Yes(..)) => change.replace.clone(),
            _ if is_tab => change.replace.clone(),
            // Told to the parent as a document that no `<iframe>` of its asked for.
            _ => Some(NeedsToReload::Yes(pipeline_id, old_load_data)),
        };
        // The tab's page stays, so its crash page can end like any load: by Stop, Back or
        // another address. The embedder hears of the crash when the page is there.
        if is_tab {
            webview.crash_to_report = Some((new_pipeline_id, reason.to_owned(), backtrace.clone()));
        }
        webview.add_pending_change(SessionHistoryChange {
            new_pipeline_id,
            replace,
            in_place_of_lost_page: !is_tab,
            ..change
        });
    }

    fn tell_embedder_of_crash(
        &self,
        webview_id: WebViewId,
        reason: String,
        backtrace: Option<String>,
    ) {
        self.constellation_to_embedder_proxy
            .send(ConstellationToEmbedderMsg::Panic(
                webview_id, reason, backtrace,
            ));
    }

    fn handle_panic_in_webview(
        &mut self,
        webview_id: WebViewId,
        reason: &str,
        backtrace: &Option<String>,
    ) {
        self.tell_embedder_of_crash(webview_id, reason.to_owned(), backtrace.clone());

        let browsing_context_id = BrowsingContextId::from(webview_id);
        let Some(browsing_context) = self.browsing_contexts.get(&browsing_context_id) else {
            return warn!("failed browsing context is missing");
        };
        let viewport_details = browsing_context.viewport_details;
        let is_private = browsing_context.is_private;
        let pipeline_id = browsing_context.pipeline_id;

        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return warn!("failed pipeline is missing");
        };
        let opener = pipeline.opener;
        let state = self.history_state_to_keep_through_crash(pipeline_id);

        let Some(old_load_data) = self.load_data_to_load_again(pipeline_id) else {
            return warn!("failed pipeline is missing");
        };
        let Some(replace) =
            self.load_again_from_history(webview_id, browsing_context_id, pipeline_id)
        else {
            return;
        };

        // The person may ask for something before the crash page is there, so the page that is
        // lost is kept, with what stands for it in the history.
        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            webview.lost_page = Some(LostPage {
                pipeline_id,
                opener,
                load_data: old_load_data.clone(),
                entry: replace.clone(),
                history_state: state.clone(),
            });
        }

        // The page shown and what the tab was loading end. The pages that only the history holds
        // stay as they are.
        let mut pipelines_to_close = vec![pipeline_id];
        if let Some(webview) = self.webviews.get(&webview_id) {
            pipelines_to_close.extend(
                webview
                    .pending_changes
                    .iter()
                    .filter(|change| change.browsing_context_id == browsing_context_id)
                    .map(|change| change.new_pipeline_id),
            );
        }
        for pipeline_id in pipelines_to_close {
            self.close_pipeline(pipeline_id, DiscardBrowsingContext::No);
        }

        if old_load_data.crash.is_some() {
            return error!("crash page crashed");
        }

        warn!("creating replacement pipeline for crash page");

        let new_pipeline_id = PipelineId::new();
        let new_load_data = crash_load_data(&old_load_data, reason, backtrace);

        self.new_pipeline(
            new_pipeline_id,
            browsing_context_id,
            webview_id,
            None,
            opener,
            viewport_details,
            new_load_data,
            is_private,
            TargetSnapshotParams::default(),
            None,
            None,
            None,
            None,
        );
        self.keep_history_state_of_lost_page(webview_id, new_pipeline_id, state);

        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return warn!("Adding pending change to unknown WebView: {webview_id:?}");
        };
        webview.add_pending_change(SessionHistoryChange {
            webview_id,
            browsing_context_id,
            new_pipeline_id,
            // The old page is closed already, so it is `Yes`.
            replace: Some(replace),
            new_browsing_context_info: None,
            viewport_details,
            history_distance: 0,
            asked_by: LoadAskedBy::History,
            in_place_of_lost_page: true,
            cuts_ties: None,
        });
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_set_has_system_focus(&mut self, webview_id: WebViewId, has_system_focus: bool) {
        // Another window takes the release of a button that is held.
        if !has_system_focus {
            self.cancel_held_press(webview_id);
        }
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return warn!("Tried to focus a nonexistent WebView: {webview_id:?}");
        };
        if has_system_focus {
            self.room_for_scripts
                .front
                .focus(webview_id, webview.is_private);
        }
        if !webview.set_has_system_focus(has_system_focus) {
            return;
        }

        let state = webview.state();
        for event_loop in self.event_loops() {
            if let Err(error) =
                event_loop.send(ScriptThreadMessage::UpdateWebViewState(state.clone()))
            {
                warn!(
                    "Sending to closed event loop ({:?}): {error}",
                    event_loop.id()
                );
            }
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_log_entry(
        &mut self,
        event_loop_id: Option<ScriptEventLoopId>,
        thread_name: Option<String>,
        entry: LogEntry,
    ) {
        if let LogEntry::Panic(ref reason, ref backtrace) = entry {
            self.handle_panic(event_loop_id, reason.clone(), Some(backtrace.clone()));
        }

        match entry {
            LogEntry::Panic(reason, _) | LogEntry::Error(reason) | LogEntry::Warn(reason) => {
                // VecDeque::truncate is unstable
                if WARNINGS_BUFFER_SIZE <= self.handled_warnings.len() {
                    self.handled_warnings.pop_front();
                }
                self.handled_warnings.push_back((thread_name, reason));
            },
        }
    }

    /// Take away the press of a mouse button that stands on a page of this web view, and tell
    /// the page (issue #2688).
    fn cancel_held_press(&mut self, webview_id: WebViewId) {
        let Some(press) = self
            .webviews
            .get_mut(&webview_id)
            .and_then(ConstellationWebView::take_held_press)
        else {
            return;
        };
        self.pressed_mouse_buttons &= !press.buttons;
        if let Some(pipeline) = self.pipelines.get(&press.pipeline_id) &&
            let Err(error) = pipeline
                .event_loop
                .send(ScriptThreadMessage::CancelPress(press.pipeline_id))
        {
            warn!("Sending CancelPress to script failed ({error}).");
        }
    }

    fn update_pressed_mouse_buttons(&mut self, event: &MouseButtonEvent) {
        let Ok(buttons) = MouseButtons::try_from(event.button) else {
            return;
        };
        match event.action {
            MouseButtonAction::Down => {
                self.pressed_mouse_buttons |= buttons;
            },
            MouseButtonAction::Up => {
                self.pressed_mouse_buttons &= !(buttons);
            },
        }
    }

    #[expect(deprecated)]
    fn update_active_keybord_modifiers(&mut self, event: &KeyboardEvent) {
        self.active_keyboard_modifiers = event.event.modifiers;

        // `KeyboardEvent::modifiers` contains the pre-existing modifiers before this key was
        // either pressed or released, but `active_keyboard_modifiers` should track the subsequent
        // state. If this event will update that state, we need to ensure that we are tracking what
        // the event changes.
        let Key::Named(named_key) = event.event.key else {
            return;
        };

        let modified_modifier = match named_key {
            NamedKey::Alt => Modifiers::ALT,
            NamedKey::AltGraph => Modifiers::ALT_GRAPH,
            NamedKey::CapsLock => Modifiers::CAPS_LOCK,
            NamedKey::Control => Modifiers::CONTROL,
            NamedKey::Fn => Modifiers::FN,
            NamedKey::FnLock => Modifiers::FN_LOCK,
            NamedKey::Meta => Modifiers::META,
            NamedKey::NumLock => Modifiers::NUM_LOCK,
            NamedKey::ScrollLock => Modifiers::SCROLL_LOCK,
            NamedKey::Shift => Modifiers::SHIFT,
            NamedKey::Symbol => Modifiers::SYMBOL,
            NamedKey::SymbolLock => Modifiers::SYMBOL_LOCK,
            NamedKey::Hyper => Modifiers::HYPER,
            // The web doesn't make a distinction between these keys (there is only
            // "meta") so map "super" to "meta".
            NamedKey::Super => Modifiers::META,
            _ => return,
        };
        match event.event.state {
            KeyState::Down => self.active_keyboard_modifiers.insert(modified_modifier),
            KeyState::Up => self.active_keyboard_modifiers.remove(modified_modifier),
        }
    }

    fn set_accessibility_active(&mut self, webview_id: WebViewId, active: bool) {
        if !(pref!(accessibility_enabled)) {
            return;
        }

        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };

        webview.accessibility_active = active;
        let Some(pipeline_id) = webview.active_top_level_pipeline_id else {
            return;
        };
        let epoch = webview.active_top_level_pipeline_epoch;
        // Forward the activation to the webview’s active top-level pipeline, if any. For inactive
        // pipelines (documents in bfcache), we only need to forward the activation if and when they
        // become active (see set_frame_tree_for_webview()).
        // There are two sites like this; this is the a11y activation site.
        self.send_message_to_pipeline(
            pipeline_id,
            ScriptThreadMessage::SetAccessibilityActive(pipeline_id, active, epoch),
            "Set accessibility active after closure",
        );
    }

    fn forward_accessibility_action(
        &mut self,
        action_request: ActionRequest,
        input: Option<InputEventId>,
    ) {
        let Some(pipeline_id) = self
            .pipelines
            .keys()
            .copied()
            .find(|&pipeline_id| TreeId::from(pipeline_id) == action_request.target_tree)
        else {
            warn!(
                "Could not complete accessibility action {action_request:?}: no matching pipeline."
            );
            return;
        };

        // An assistive tool that puts the focus on a field is the person asking: a frame gets the
        // keyboard for it. It is no click, so it does not count as use and opens no tabs.
        if action_request.action == accesskit::Action::Focus {
            self.hand_over_keyboard(pipeline_id);
        }

        // A press by an assistive tool is an act of the user, like a click on that page.
        if let Some(input) = input &&
            let Some(pipeline) = self.pipelines.get(&pipeline_id) &&
            let Some(webview) = self.webviews.get_mut(&pipeline.webview_id)
        {
            webview.last_activation = Some((pipeline_id, input));
            self.note_use_by_person(pipeline_id);
        }

        self.send_message_to_pipeline(
            pipeline_id,
            ScriptThreadMessage::ForwardAccessibilityAction(pipeline_id, action_request),
            "Action request failed: sending message to pipeline failed.",
        );
    }

    /// Make every document of the `WebView` that is fully active (the page and its frames) forget
    /// what it was told about a permission.
    fn handle_reset_permission(&mut self, webview_id: WebViewId, feature: PermissionFeature) {
        let pipeline_ids: Vec<PipelineId> = self
            .fully_active_browsing_contexts_iter(webview_id)
            .map(|browsing_context| browsing_context.pipeline_id)
            .collect();
        for pipeline_id in pipeline_ids {
            self.send_message_to_pipeline(
                pipeline_id,
                ScriptThreadMessage::ResetPermission(pipeline_id, feature),
                "Reset permission after closure",
            );
        }
    }

    fn handle_clear_session_history(&mut self, webview_id: WebViewId) {
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        webview.session_history.future.clear();
        webview.session_history.past.clear();
        self.prune_kept_history_states(webview_id);
        self.notify_history_changed(webview_id);
    }

    fn forward_input_event(
        &mut self,
        webview_id: WebViewId,
        event: InputEventAndId,
        hit_test_result: Option<PaintHitTestResult>,
    ) {
        if let InputEvent::MouseButton(event) = &event.event {
            self.update_pressed_mouse_buttons(event);
        }

        if let InputEvent::Keyboard(event) = &event.event {
            self.update_active_keybord_modifiers(event);
        }

        // The constellation tracks the state of pressed mouse buttons and keyboard
        // modifiers and updates the event here to reflect the current state.
        let pressed_mouse_buttons = self.pressed_mouse_buttons;
        let active_keyboard_modifiers = self.active_keyboard_modifiers;

        let event_id = event.id;
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            warn!("Got input event for unknown WebViewId: {webview_id:?}");
            self.constellation_to_embedder_proxy.send(
                ConstellationToEmbedderMsg::InputEventsHandled(
                    webview_id,
                    vec![InputEventOutcome {
                        id: event_id,
                        result: Default::default(),
                    }],
                ),
            );
            return;
        };

        let event = ConstellationInputEvent {
            hit_test_result,
            pressed_mouse_buttons,
            active_keyboard_modifiers,
            event,
        };

        let forwarded =
            webview.forward_input_event(event, &self.pipelines, &self.browsing_contexts);
        if let Some((pipeline_id, input)) = webview.last_activation &&
            input == event_id
        {
            self.note_use_by_person(pipeline_id);
        }
        if !forwarded {
            self.constellation_to_embedder_proxy.send(
                ConstellationToEmbedderMsg::InputEventsHandled(
                    webview_id,
                    vec![InputEventOutcome {
                        id: event_id,
                        result: Default::default(),
                    }],
                ),
            );
        }
    }

    /// The person used the page `pipeline_id`, and with it the pages around it.
    /// <https://html.spec.whatwg.org/multipage/#activation-notification>
    fn note_use_by_person(&mut self, pipeline_id: PipelineId) {
        let above = pages_above(pipeline_id, |page| self.parent_page_of(page));
        for page in std::iter::once(pipeline_id).chain(above) {
            if let Some(pipeline) = self.pipelines.get_mut(&page) {
                pipeline.used_by_person = true;
            }
        }
    }

    /// The page that the page `pipeline_id` is a frame of.
    fn parent_page_of(&self, pipeline_id: PipelineId) -> Option<PipelineId> {
        let context = self.pipelines.get(&pipeline_id)?.browsing_context_id;
        self.browsing_contexts.get(&context)?.parent_pipeline_id
    }

    /// The page that has the keyboard in the web view of the page `of`.
    fn keyboard_holder(&self, of: PipelineId) -> Option<PipelineId> {
        let webview = self.webviews.get(&self.pipelines.get(&of)?.webview_id)?;
        let context = self
            .browsing_contexts
            .get(&webview.focused_browsing_context_id)?;
        Some(context.pipeline_id)
    }

    /// [`keyboard_focus::may_move_keyboard`] by what the constellation knows.
    fn may_move_keyboard(&self, sender: PipelineId, target: PipelineId) -> bool {
        keyboard_focus::may_move_keyboard(
            sender,
            target,
            self.keyboard_holder(target),
            |page| self.parent_page_of(page),
            |page| self.keyboard_site_of(page),
            |page| {
                self.pipelines
                    .get(&page)
                    .is_some_and(|pipeline| pipeline.used_by_person)
            },
        )
    }

    /// [`keyboard_focus::may_ask_for_a_move`] by what the constellation knows.
    fn may_ask_for_a_move(
        &self,
        sender: PipelineId,
        target: PipelineId,
        operation: &RemoteFocusOperation,
    ) -> bool {
        let tab_key = match operation {
            RemoteFocusOperation::Sequential(_, start) => Some(match start {
                None => keyboard_focus::TabStart::Edge,
                Some(context)
                    if self
                        .pipelines
                        .get(&sender)
                        .is_some_and(|page| page.browsing_context_id == *context) =>
                {
                    keyboard_focus::TabStart::SendersFrame
                },
                Some(_) => keyboard_focus::TabStart::Elsewhere,
            }),
            _ => None,
        };
        keyboard_focus::may_ask_for_a_move(
            sender,
            target,
            self.keyboard_holder(target),
            tab_key,
            |page| self.parent_page_of(page),
            |sender, target| self.may_move_keyboard(sender, target),
        )
    }

    /// What [`Self::may_move_keyboard`] compares pages by: the site of the origin of `page`, or,
    /// for an opaque origin, the outermost frame or page that it was inherited from. So a blank
    /// frame in a `data:` page is of that page's site. [`Pipeline::origin`] cannot say this, so
    /// it is taken from what the two documents say, and only of two in one event loop: a process
    /// can say it of its own documents alone.
    fn keyboard_site_of(&self, mut page: PipelineId) -> Option<(Option<Site>, Option<PipelineId>)> {
        let opaque_claim = |pipeline: &Pipeline| {
            let (origin, _) = pipeline.document_origin_details.as_ref()?;
            let origin = origin.immutable();
            (!origin.is_tuple()).then(|| (pipeline.event_loop.id(), origin.clone()))
        };
        while let Some(parent) = self.parent_page_of(page) {
            let claim = self.pipelines.get(&page).and_then(opaque_claim);
            if claim.is_none() || claim != self.pipelines.get(&parent).and_then(opaque_claim) {
                break;
            }
            page = parent;
        }
        let origin = self.pipelines.get(&page)?.origin();
        Some(if origin.is_tuple() {
            (Some(Site::from_origin(&origin)), None)
        } else {
            (None, Some(page))
        })
    }

    /// A page ran its focusing steps and was refused the keyboard: give it back the focus state
    /// that it had by what the constellation knows.
    fn restore_focus_state(&mut self, pipeline_id: PipelineId) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };
        let Some(webview) = self.webviews.get(&pipeline.webview_id) else {
            return;
        };
        // The pages of the focus chain, from the one that has the keyboard to the top.
        let chain: Vec<&Pipeline> = self
            .ancestor_or_self_pipelines_of_browsing_context_iter(
                webview.focused_browsing_context_id,
            )
            .collect();
        let message = match chain.iter().position(|page| page.id == pipeline_id) {
            Some(place) => ScriptThreadMessage::FocusDocumentAsPartOfFocusingSteps(
                pipeline_id,
                pipeline.focus_sequence,
                place
                    .checked_sub(1)
                    .map(|below| chain[below].browsing_context_id),
            ),
            None => ScriptThreadMessage::UnfocusDocumentAsPartOfFocusingSteps(
                pipeline_id,
                pipeline.focus_sequence,
            ),
        };
        if let Err(error) = pipeline.event_loop.send(message) {
            self.handle_send_error(pipeline_id, error);
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_new_top_level_browsing_context(
        &mut self,
        url: ServoUrl,
        NewWebViewDetails {
            webview_id,
            viewport_details,
            user_content_manager_id,
            is_private,
            link,
        }: NewWebViewDetails,
    ) {
        // Refused whole: a private web view is never opened as an ordinary one.
        if is_private && !self.have_private_session() {
            self.constellation_to_embedder_proxy
                .send(ConstellationToEmbedderMsg::Panic(
                    webview_id,
                    NO_PRIVATE_SESSION.to_owned(),
                    None,
                ));
            return;
        }

        let pipeline_id = PipelineId::new();
        let browsing_context_id = BrowsingContextId::from(webview_id);
        let mut load_data = LoadData::new_for_new_unrelated_webview(url);
        // The embedder's own new tab. One that a page opens is `handle_script_new_auxiliary`'s.
        match link {
            None => load_data.user_navigation = true,
            // A tab for a link of a page is that page's doing, not the person's.
            // Nothing of a page crosses between private and ordinary, whatever the embedder does.
            Some(link)
                if link.private == is_private &&
                    matches!(load_data.url.scheme(), "http" | "https") =>
            {
                if link.upgrade_insecure_requests {
                    load_data.inherited_insecure_requests_policy =
                        Some(net_traits::request::InsecureRequestsPolicy::Upgrade);
                }
                load_data.inherited_upgrade_insecure_navigations_set = link
                    .upgrade_insecure_hosts
                    .into_iter()
                    .map(|(host, port)| UpgradeInsecureNavigations { host, port })
                    .collect();
                if let Some(origin) = link.origin {
                    load_data.load_origin = LoadOrigin::Script(origin);
                }
                load_data.referrer = link
                    .referrer
                    .map_or(Referrer::NoReferrer, Referrer::ReferrerUrl);
                load_data.referrer_policy = ReferrerPolicy::from(link.referrer_policy.as_str());
            },
            Some(_) => {},
        }

        // Register this new top-level browsing context id as a webview and set
        // its focused browsing context to be itself.
        let mut new_webview = ConstellationWebView::new(
            webview_id,
            // https://html.spec.whatwg.org/multipage/#creating-a-new-browsing-context-group
            Rc::new(RefCell::new(BrowsingContextGroup::default())),
            browsing_context_id,
            user_content_manager_id,
            is_private,
        );
        if load_data.url.as_str() == "about:blank" {
            new_webview.first_blank = Some(pipeline_id);
        }
        new_webview.add_pending_change(SessionHistoryChange {
            webview_id,
            browsing_context_id,
            new_pipeline_id: pipeline_id,
            replace: None,
            new_browsing_context_info: Some(NewBrowsingContextInfo {
                parent_pipeline_id: None,
                is_private,
                inherited_secure_context: None,
                // Kept by the tab, as a window that a page opens keeps its opener's.
                upgrade_insecure_navigations_set: load_data
                    .inherited_upgrade_insecure_navigations_set
                    .clone(),
            }),
            viewport_details,
            history_distance: 0,
            asked_by: LoadAskedBy::Person,
            in_place_of_lost_page: false,
            cuts_ties: None,
        });
        self.webviews.insert(webview_id, new_webview);
        self.note_shown_tab(webview_id, false);

        self.new_pipeline(
            pipeline_id,
            browsing_context_id,
            webview_id,
            None,
            None,
            viewport_details,
            load_data,
            is_private,
            TargetSnapshotParams::default(),
            None,
            None,
            None,
            None,
        );

        self.system_font_service
            .prefetch_font_keys_for_painter(PainterId::from(webview_id));
    }

    /// Ends the script threads that only hold pages of a web view that the embedder closes, also one that
    /// runs a script that never ends (issue #855): such a thread would never read that its pages are gone. The
    /// hang monitor waits a few seconds first, so that the last handlers of a healthy page run. A
    /// thread that also holds a page of another web view goes on. A page that closes itself with
    /// `window.close()` does not come here, because its script is to run on to its end.
    fn stop_event_loops_of_closing_webview(&mut self, webview_id: WebViewId) {
        if !self.webviews.contains_key(&webview_id) {
            return;
        }
        let mut event_loops: FxHashMap<ScriptEventLoopId, Rc<EventLoop>> = self
            .pipelines
            .values()
            .filter(|pipeline| pipeline.webview_id == webview_id)
            .map(|pipeline| (pipeline.event_loop.id(), pipeline.event_loop.clone()))
            .collect();
        for pipeline in self.pipelines.values() {
            if pipeline.webview_id != webview_id {
                event_loops.remove(&pipeline.event_loop.id());
            }
        }

        for (id, event_loop) in event_loops {
            // No new page may go to a thread that is exiting. Any group may name it: the blank
            // page of a tab opened with `noopener` is in a thread of its opener's group.
            for webview in self.webviews.values() {
                webview
                    .browsing_context_group()
                    .borrow_mut()
                    .event_loops
                    .retain(|_, other| other.upgrade().is_none_or(|other| other.id() != id));
            }
            self.tell_event_loop_to_end(&event_loop);
        }
    }

    /// Has the hang monitor signal the script of `event_loop` if it has not ended by itself
    /// within `EXIT_COMPONENT_WAIT`.
    fn tell_event_loop_to_end(&self, event_loop: &EventLoop) {
        let message = BackgroundHangMonitorControlMsg::ExitComponent(MonitoredComponentId(
            event_loop.id(),
            MonitoredComponentType::Script,
        ));
        // The monitor of this process, or the one of the event loop's own process.
        if let Some(sender) = &self.background_monitor_control_sender &&
            let Err(error) = sender.send(message.clone())
        {
            error!("Could not send message ({message:?}) to BHM: {error}");
        }
        event_loop.send_message_to_background_hang_monitor(&message);
    }

    #[servo_tracing::instrument(skip_all)]
    /// <https://html.spec.whatwg.org/multipage/#destroy-a-top-level-traversable>
    fn handle_close_top_level_browsing_context(&mut self, webview_id: WebViewId) {
        debug!("{webview_id}: Closing");

        // Here, so that a page that closes itself ends its media process too.
        #[cfg(feature = "multiprocess")]
        self.media_processes.close_webview(webview_id);

        self.send_webdriver_load_status(webview_id, LoadStatus::Stopped);
        self.webdriver_load_status_senders.remove(&webview_id);

        // Step 1. Let browsingContext be traversable's active browsing context.
        let browsing_context_id = BrowsingContextId::from(webview_id);
        // Step 2. For each historyEntry in traversable's session history
        // Step 2.1 Let document be historyEntry's document.
        // Step 2.2 If document is not null, then destroy a document and its
        // descendants given document.

        // Step 3. Remove browsingContext.
        // The page hears of its end when its pipeline exits, its frames are told here.
        if let Some(context) = self.browsing_contexts.get(&browsing_context_id) {
            self.hide_frames(context.pipeline_id);
        }
        self.close_browsing_context(webview_id, browsing_context_id);

        // Step 4. Remove traversable from the user interface (e.g., close or
        // hide its tab in a tabbed browser).
        self.constellation_to_embedder_proxy
            .send(ConstellationToEmbedderMsg::WebViewClosed(webview_id));

        // Step 5. Remove traversable from the user agent's top-level traversable set.
        let mut was_private = false;
        self.room_for_scripts.front.remove(webview_id);
        if let Some(mut webview) = self.webviews.remove(&webview_id) {
            was_private = webview.is_private;
            self.delete_history_states(was_private, webview.kept_history_states.all());
            // Any queued history traversal requests are never going to finish at this point,
            // so notify the embedder that they are now finished.
            if let Some(ongoing_request) = webview.ongoing_history_traversal_request {
                self.notify_embedder_of_completed_session_history_traversal_request(
                    &ongoing_request.traversal_request,
                );
            }
            for request in webview.session_history_traversal_request_queue.drain(..) {
                self.notify_embedder_of_completed_session_history_traversal_request(&request);
            }
        }

        debug!("{webview_id}: Closed");

        if was_private && !self.webviews.values().any(|webview| webview.is_private) {
            self.end_private_session();
        }
    }

    /// The last private web view is closed (`docs/design/ux/windows.md`, PV4). Its pages have
    /// been told to exit. Stop their workers, give later private pages new threads, and tell
    /// the old threads to cancel every request and drop all that they hold. Nothing here waits
    /// for a content process.
    fn end_private_session(&mut self) {
        // Pages: a script that hangs in a content process is stopped.
        for event_loop in self.event_loops() {
            if event_loop.is_private() {
                event_loop.send_message_to_background_hang_monitor(
                    &BackgroundHangMonitorControlMsg::Exit,
                );
            }
        }

        // Workers.
        self.shared_worker_managers
            .retain(|(_, is_private), manager| {
                if *is_private &&
                    let Err(error) = manager.sender.send(SharedWorkerManagerMessage::Exit)
                {
                    warn!("Failed to stop SharedWorker manager: {error}");
                }
                !*is_private
            });
        self.forget_shared_worker_channels();
        self.sw_managers.retain(|(_, is_private), manager| {
            if *is_private && let Err(error) = manager.sender.send(ServiceWorkerMsg::Exit) {
                warn!("Exit service worker manager failed ({error})");
            }
            !*is_private
        });
        self.service_workers_pending_update.private_session_ended();
        third_party::private_session_ended();
        self.broadcast_channels.forget_private();

        // A new set of threads. What still holds a sender of the old one cannot reach it.
        let ended = self.private_session;
        self.private_session += 1;
        let (resource_threads, storage_threads) =
            self.start_private_session().unwrap_or_else(|| {
                // Nothing of the ended session is reachable, and there is no other one.
                self.private_sw_manager_sender = GenericSender::dead();
                self.private_sw_manager_receiver = crossbeam_channel::never();
                (
                    ResourceThreads::new(GenericSender::dead()),
                    StorageThreads::new(
                        GenericSender::dead(),
                        GenericSender::dead(),
                        GenericSender::dead(),
                        GenericSender::dead(),
                    ),
                )
            });
        self.private_session_threads.replace(
            self.private_session,
            resource_threads.clone(),
            storage_threads.clone(),
        );
        let resource_threads =
            std::mem::replace(&mut self.private_resource_threads, resource_threads);
        let storage_threads = std::mem::replace(&mut self.private_storage_threads, storage_threads);
        // The new threads have heard of no tab.
        self.origins_in_tabs[1].clear();

        // Requests under way, then storage, then caches and the rest of the network's state.
        if let Err(error) = resource_threads.send(net_traits::CoreResourceMsg::EndPrivateSession) {
            warn!("Failed to end the private session of the network ({error})");
        }
        if let Err(error) = generic_channel::GenericSend::send(
            &storage_threads,
            WebStorageThreadMsg::EndPrivateSession,
        ) {
            warn!("Failed to end the private web storage ({error})");
        }
        if let Err(error) = storage_threads.send(IndexedDBThreadMsg::EndPrivateSession) {
            warn!("Failed to end the private IndexedDB ({error})");
        }
        if let Err(error) = generic_channel::GenericSend::send(
            &storage_threads,
            ClientStorageThreadMessage::EndPrivateSession,
        ) {
            warn!("Failed to end the private client storage ({error})");
        }
        if let Err(error) = generic_channel::GenericSend::send(
            &storage_threads,
            CacheStorageThreadMessage::EndPrivateSession,
        ) {
            warn!("Failed to end the private Cache API storage ({error})");
        }
        self.ended_private_sessions
            .push((ended, resource_threads, storage_threads));
    }

    /// Start what the private session numbered `self.private_session` needs: its threads and
    /// the channel that its service worker managers answer on. `None` if not all of it can be
    /// made; [`Self::private_session_missing`] then says so.
    fn start_private_session(&mut self) -> Option<(ResourceThreads, StorageThreads)> {
        let channel = service_worker_manager_channel(opts::get().multiprocess);
        let started = channel.and_then(|(sender, receiver)| {
            let threads = (self.new_private_session_threads)(self.private_session)?;
            self.private_sw_manager_sender = sender;
            self.private_sw_manager_receiver = receiver;
            Some(threads)
        });
        self.private_session_missing = started.is_none();
        if started.is_none() {
            error!("No private session could be started; private windows are refused");
        }
        started
    }

    /// Whether there is a private session for a new private web view. One that could not be
    /// started before is tried again.
    fn have_private_session(&mut self) -> bool {
        if !self.private_session_missing {
            return true;
        }
        let Some((resource_threads, storage_threads)) = self.start_private_session() else {
            return false;
        };
        self.private_session_threads.replace(
            self.private_session,
            resource_threads.clone(),
            storage_threads.clone(),
        );
        self.private_resource_threads = resource_threads;
        self.private_storage_threads = storage_threads;
        // The new threads have been told of nothing.
        self.origins_in_tabs[1].clear();
        true
    }

    /// End the threads of ended private sessions once no event loop of theirs is left.
    fn retire_ended_private_sessions(&mut self) {
        if self.ended_private_sessions.is_empty() {
            return;
        }
        let in_use: HashSet<u64> = self
            .event_loops()
            .iter()
            .filter(|event_loop| event_loop.is_private())
            .map(|event_loop| event_loop.private_session())
            .collect();
        self.ended_private_sessions
            .retain(|(session, resource_threads, storage_threads)| {
                if in_use.contains(session) {
                    return true;
                }
                Self::retire_private_threads(resource_threads, storage_threads);
                false
            });
    }

    fn retire_private_threads(
        resource_threads: &ResourceThreads,
        storage_threads: &StorageThreads,
    ) {
        let _ = resource_threads.send(net_traits::CoreResourceMsg::RetirePrivateSession);
        // Nobody waits for the answers.
        if let Some((sender, _)) = exit_channel("private web storage") {
            let _ = generic_channel::GenericSend::send(
                storage_threads,
                WebStorageThreadMsg::Exit(sender),
            );
        }
        if let Some((sender, _)) = exit_channel("private IndexedDB") {
            let _ = storage_threads.send(IndexedDBThreadMsg::Sync(SyncOperation::Exit(sender)));
        }
        if let Some((sender, _)) = exit_channel("private client storage") {
            let _ = generic_channel::GenericSend::send(
                storage_threads,
                ClientStorageThreadMessage::Exit(sender),
            );
        }
        if let Some((sender, _)) = exit_channel("private cache storage") {
            let _ = generic_channel::GenericSend::send(
                storage_threads,
                CacheStorageThreadMessage::Exit(sender),
            );
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_iframe_size_msg(&mut self, webview_id: WebViewId, iframe_sizes: Vec<IFrameSizeMsg>) {
        for IFrameSizeMsg {
            browsing_context_id,
            size,
            type_,
        } in iframe_sizes
        {
            self.resize_browsing_context(webview_id, size, type_, browsing_context_id);
        }
    }

    /// Pass what a page says about the visible part of its frames on to the pages in them.
    #[servo_tracing::instrument(skip_all)]
    fn handle_iframe_visible_parts_msg(&mut self, parts: Vec<IFrameVisiblePart>) {
        for IFrameVisiblePart {
            browsing_context_id,
            visible_part,
            frame_hidden,
        } in parts
        {
            // Only a frame has a part to be told, and only while the page that embeds it is there.
            let Some(pipeline) = self
                .browsing_contexts
                .get(&browsing_context_id)
                .filter(|context| {
                    context
                        .parent_pipeline_id
                        .is_some_and(|parent| self.pipelines.contains_key(&parent))
                })
                .and_then(|context| self.pipelines.get(&context.pipeline_id))
            else {
                continue;
            };
            let _ = pipeline
                .event_loop
                .send(ScriptThreadMessage::SetVisiblePart(
                    pipeline.id,
                    visible_part,
                    frame_hidden,
                ));
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_finish_javascript_evaluation(
        &mut self,
        evaluation_id: JavaScriptEvaluationId,
        result: Result<JSValue, JavaScriptEvaluationError>,
    ) {
        self.constellation_to_embedder_proxy.send(
            ConstellationToEmbedderMsg::FinishJavaScriptEvaluation(evaluation_id, result),
        );
    }

    #[servo_tracing::instrument(skip_all)]
    #[expect(clippy::fn_params_excessive_bools)]
    fn handle_subframe_load_finished(
        &mut self,
        pipeline_id: PipelineId,
        aborted: bool,
        initial_about_blank: bool,
    ) {
        let browsing_context_id = match self.pipelines.get(&pipeline_id) {
            Some(pipeline) => pipeline.browsing_context_id,
            None => return warn!("Subframe ({pipeline_id:?}) load finished after closure"),
        };
        let parent_pipeline_id = match self.browsing_contexts.get(&browsing_context_id) {
            Some(browsing_context) => browsing_context.parent_pipeline_id,
            None => {
                return warn!(
                    "Subframe ({pipeline_id:?}) load finished in closed {browsing_context_id:?}",
                );
            },
        };
        let Some(parent_pipeline_id) = parent_pipeline_id else {
            return warn!("Subframe ({pipeline_id:?}) has no parent");
        };

        let msg = ScriptThreadMessage::IFrameLoadFinished {
            target: browsing_context_id,
            parent: parent_pipeline_id,
            child: pipeline_id,
            aborted,
            initial_about_blank,
        };

        let result = match self.pipelines.get(&parent_pipeline_id) {
            Some(parent) => parent.event_loop.send(msg),
            None => {
                return warn!(
                    "Parent pipeline ({parent_pipeline_id:?}) browsing context loaded after closure",
                );
            },
        };

        if let Err(e) = result {
            self.handle_send_error(parent_pipeline_id, e);
        }
    }

    /// The script thread associated with pipeline_id has loaded a URL in an
    /// iframe via script. This will result in a new pipeline being spawned and
    /// a child being added to the parent browsing context. This message is never
    /// the result of a page navigation.
    #[servo_tracing::instrument(skip_all)]
    fn handle_script_loaded_url_in_iframe_msg(&mut self, load_info: IFrameLoadInfoWithData) {
        let IFrameLoadInfo {
            parent_pipeline_id,
            browsing_context_id,
            webview_id,
            new_pipeline_id,
            mut history_handling,
            target_snapshot_params,
            name,
            frame_request,
            ..
        } = load_info.info;
        self.count_left_out_sandboxing_flags(
            parent_pipeline_id,
            "ScriptLoadedURLInIFrame",
            target_snapshot_params.sandboxing_flags,
            self.sandboxing_flags_of(parent_pipeline_id),
        );

        // The gate dropped what it could. A message that passed it just before the page was
        // asked to close is dropped here (check 50).
        if self.was_asked_to_close(parent_pipeline_id) {
            return;
        }

        let mut load_data = load_info.load_data;
        if let Some(request) = frame_request {
            let Entry::Occupied(asked) = self.asked_frame_loads.entry(browsing_context_id) else {
                // Stopped, or replaced by a load of the parent's own. The `<iframe>` may have
                // got the question only after that load, and still wait for this answer.
                debug!("{browsing_context_id}: No load is asked for");
                return self.settle_frame(browsing_context_id, UpdatePipelineIdReason::NotLoaded);
            };
            if asked.get().request != request {
                // The frame has asked for something else since: that answer is on its way.
                return debug!("{browsing_context_id}: The load that was asked for is replaced");
            }
            let asked = asked.remove();
            #[cfg(feature = "multiprocess")]
            if let Some((old_pipeline_id, redirect)) = asked.redirected {
                let pending = self
                    .webviews
                    .get(&webview_id)
                    .is_some_and(|webview| webview.pipeline_is_pending(old_pipeline_id));
                if !pending {
                    self.settle_frame(browsing_context_id, UpdatePipelineIdReason::NotLoaded);
                    return;
                }
                let mut load_data = asked.load_data;
                load_data.creation_sandboxing_flag_set = target_snapshot_params.sandboxing_flags;
                return self.restart_redirected_page(
                    old_pipeline_id,
                    new_pipeline_id,
                    Some(parent_pipeline_id),
                    load_data,
                    target_snapshot_params,
                    name,
                    redirect,
                );
            }
            // As when it was asked: a page that the frame has left meanwhile loads nothing.
            let source = self.get_activity(asked.source_id);
            if asked.overtaken || route_frame_load(false, source, false) == FrameLoad::Drop {
                self.settle_frame(browsing_context_id, UpdatePipelineIdReason::NotLoaded);
                return;
            }
            load_data = asked.load_data;
            history_handling = asked.history_handling;
            // The flags are those of the `<iframe>` in the parent's page, as for any
            // navigation of a frame, not what the frame could see of it (issue #925).
            load_data.creation_sandboxing_flag_set = target_snapshot_params.sandboxing_flags;
        } else {
            // What the parent loads into its frame now is newer than what the frame asked for.
            self.asked_frame_loads.remove(&browsing_context_id);
            let shown = self
                .browsing_contexts
                .get(&browsing_context_id)
                .map(|context| context.pipeline_id);
            let event_loop = |page: PipelineId| {
                self.pipelines
                    .get(&page)
                    .map(|pipeline| pipeline.event_loop.id())
            };
            // That this is a reload is only the parent's word, and a reload is sent the state of
            // the entry shown.
            load_data.reload_navigation &= frame_load::parent_may_reload(
                shown.and_then(event_loop),
                event_loop(parent_pipeline_id),
            );
            if load_data.js_eval_result.is_some() {
                // What a frame asked for itself, above, was looked at when it asked. A parent
                // runs a script in the frame's window itself, so the two share an event loop.
                if !shown.is_some_and(|shown| {
                    event_loop(shown) == event_loop(parent_pipeline_id) &&
                        self.may_load_in_place_of(shown, &load_data)
                }) {
                    self.settle_frame(browsing_context_id, UpdatePipelineIdReason::Reload);
                    return;
                }
            }
        }

        // A frame has the kind of its parent, whatever the parent's process says.
        let is_private = {
            let parent_browsing_context_id = match self.pipelines.get(&parent_pipeline_id) {
                Some(pipeline) => pipeline.browsing_context_id,
                None => {
                    return warn!(
                        "{parent_pipeline_id}: Script loaded url in iframe \
                        {browsing_context_id} in closed parent pipeline",
                    );
                },
            };

            let Some(ctx) = self.browsing_contexts.get(&parent_browsing_context_id) else {
                return warn!(
                    "{parent_browsing_context_id}: Script loaded url in \
                     iframe {browsing_context_id} in closed parent browsing context",
                );
            };
            ctx.is_private
        };

        // The context's params are not taken from this message: they were taken when the frame
        // was made and are sent again at each change of its attributes, and this load may have
        // been asked for before the last change.
        let Some(browsing_context) = self.browsing_contexts.get(&browsing_context_id) else {
            return warn!(
                "{browsing_context_id}: Script loaded url in iframe with closed browsing context",
            );
        };

        // The page that the frame shows is the constellation's to say, not the process's
        // (docs/design/process-broker.md, check 17).
        // Script has looked at a page of the parent's own event loop itself, and has settled
        // what a frame asked for, where the person's activation counts too.
        let parent_event_loop = self
            .pipelines
            .get(&parent_pipeline_id)
            .map(|parent| parent.event_loop.id());
        let history_handling =
            frame_load::history_handling(history_handling, browsing_context.pipeline_id, |page| {
                let shown = self.pipelines.get(&page)?;
                let settled_by_script =
                    frame_request.is_some() || parent_event_loop == Some(shown.event_loop.id());
                (!settled_by_script).then_some(shown.completely_loaded)
            });

        let replace = if history_handling == NavigationHistoryBehavior::Replace {
            Some(NeedsToReload::No(browsing_context.pipeline_id))
        } else {
            None
        };

        let browsing_context_size = browsing_context.viewport_details;
        debug_assert_eq!(browsing_context_size, load_info.viewport_details);

        // Create the new pipeline, attached to the parent and push to pending changes
        self.note_scroll_restoration_of_reload(
            webview_id,
            browsing_context_id,
            &load_data,
            new_pipeline_id,
        );
        let history_state_id = self.history_state_of_reload(browsing_context_id, &load_data);
        let history_state = history_state_id.and_then(|id| {
            let flags =
                load_data.creation_sandboxing_flag_set | target_snapshot_params.sandboxing_flags;
            self.history_state_to_send(webview_id, flags, is_private, id)
        });
        self.new_pipeline(
            new_pipeline_id,
            browsing_context_id,
            webview_id,
            Some(parent_pipeline_id),
            None,
            browsing_context_size,
            load_data,
            is_private,
            target_snapshot_params,
            name,
            None,
            history_state,
            None,
        );
        self.set_history_state_of_new_page(new_pipeline_id, history_state_id);

        // A new address for a frame that history is loading again ends the whole traversal: the
        // new page follows the ones that are shown.
        let ended_pipelines = self.end_replaced_traversal(webview_id, browsing_context_id);
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            warn!("Could not find WebView for script-loaded iframe: ({webview_id:?})");
            return;
        };

        // This is a transitional implementation of
        // <https://html.spec.whatwg.org/multipage/#set-the-ongoing-navigation>
        // where setting the ongoing navigation should cancel any previously ongoing
        // navigation.
        let superseded_pending_changes =
            webview.remove_pending_changes_for_browsing_context_id(browsing_context_id);
        webview.add_pending_change(SessionHistoryChange {
            webview_id,
            browsing_context_id,
            new_pipeline_id,
            replace,
            // Browsing context for iframe already exists.
            new_browsing_context_info: None,
            viewport_details: load_info.viewport_details,
            history_distance: 0,
            asked_by: LoadAskedBy::Page(None),
            in_place_of_lost_page: false,
            cuts_ties: None,
        });
        for change in superseded_pending_changes {
            self.close_pipeline(change.new_pipeline_id, DiscardBrowsingContext::No);
        }
        self.close_ended_pipelines(webview_id, ended_pipelines);
    }

    /// The network redirected the load of the pending page `pipeline_id` to another site, and
    /// its process was not told (#941). The page is started again in the process of that site.
    #[cfg(feature = "multiprocess")]
    fn handle_redirect_to_another_site(
        &mut self,
        pipeline_id: PipelineId,
        redirect: PendingRedirect,
    ) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };
        let (webview_id, browsing_context_id) = (pipeline.webview_id, pipeline.browsing_context_id);
        // A load that was ended or replaced meanwhile goes nowhere.
        let Some(replaces) = self
            .webviews
            .get(&webview_id)
            .and_then(|webview| webview.pending_change_for_pipeline(pipeline_id))
            .map(|change| change.replace.is_some())
        else {
            return;
        };
        let Some(load_data) = redirected_load(&pipeline.load_data, &redirect) else {
            return;
        };
        if browsing_context_id == BrowsingContextId::from(webview_id) {
            let target_snapshot_params = pipeline.target_snapshot_params;
            return self.restart_redirected_page(
                pipeline_id,
                PipelineId::new(),
                None,
                load_data,
                target_snapshot_params,
                None,
                redirect,
            );
        }

        // The number of a frame's page is made by its parent's event loop, as for any load of a
        // frame. A load that the frame has asked for since wins, and the redirected page goes
        // at once: nothing else would end it if that load is dropped too (#1409). One that
        // history has overtaken is older than this one and is never made.
        if self
            .asked_frame_loads
            .get(&browsing_context_id)
            .is_some_and(|asked| !asked.overtaken)
        {
            return self.give_up_redirected_page(webview_id, browsing_context_id, pipeline_id);
        }
        let Some(parent_pipeline_id) = self
            .browsing_contexts
            .get(&browsing_context_id)
            .and_then(|browsing_context| browsing_context.parent_pipeline_id)
        else {
            return;
        };
        let Some(parent_loop) = self
            .pipelines
            .get(&parent_pipeline_id)
            .map(|parent| parent.event_loop.clone())
        else {
            return;
        };
        let history_handling = if replaces {
            NavigationHistoryBehavior::Replace
        } else {
            NavigationHistoryBehavior::Push
        };
        self.last_frame_request += 1;
        let request = self.last_frame_request;
        parent_loop.expect_frame_load(browsing_context_id, request);
        self.asked_frame_loads.insert(
            browsing_context_id,
            AskedFrameLoad {
                request,
                source_id: pipeline_id,
                load_data,
                history_handling: history_handling.clone(),
                overtaken: false,
                redirected: Some((pipeline_id, redirect)),
            },
        );
        let msg = ScriptThreadMessage::NavigateIframe(
            parent_pipeline_id,
            browsing_context_id,
            // The parent sends this load back, and the gate refuses one from a content
            // process that says it is the constellation's own.
            LoadData::new_for_no_page(
                ServoUrl::parse("about:blank").expect("about:blank is a valid URL"),
            ),
            history_handling,
            Some(request),
        );
        if let Err(error) = parent_loop.send(msg) {
            self.handle_send_error(parent_pipeline_id, error);
        }
    }

    /// The pending page `pipeline_id` of a frame was redirected to another site, and will not
    /// follow the redirect: the frame has asked for another load. The frame keeps the page that
    /// it shows.
    #[cfg(feature = "multiprocess")]
    fn give_up_redirected_page(
        &mut self,
        webview_id: WebViewId,
        browsing_context_id: BrowsingContextId,
        pipeline_id: PipelineId,
    ) {
        // A page that history was loading again takes its traversal with it, which would
        // otherwise wait for this page.
        let ended_pipelines = self.end_replaced_traversal(webview_id, browsing_context_id);
        self.close_ended_pipelines(webview_id, ended_pipelines);
        // Does nothing if the traversal has ended the page.
        self.handle_abort_load_url_msg(webview_id, pipeline_id);
    }

    /// Start the pending page `old_pipeline_id` again as `new_pipeline_id`, to follow
    /// `redirect`. It takes the place of the old one in the pending change, so what becomes of
    /// the history and of the window is what it would have been.
    #[cfg(feature = "multiprocess")]
    #[expect(clippy::too_many_arguments)]
    fn restart_redirected_page(
        &mut self,
        old_pipeline_id: PipelineId,
        new_pipeline_id: PipelineId,
        parent_pipeline_id: Option<PipelineId>,
        load_data: LoadData,
        target_snapshot_params: TargetSnapshotParams,
        name: Option<String>,
        redirect: PendingRedirect,
    ) {
        let Some(pipeline) = self.pipelines.get(&old_pipeline_id) else {
            return;
        };
        let (webview_id, opener) = (pipeline.webview_id, pipeline.opener);
        let Some(mut change) = self
            .webviews
            .get_mut(&webview_id)
            .and_then(|webview| webview.remove_pending_change_for_pipeline(old_pipeline_id))
        else {
            return;
        };
        let Some(is_private) = change
            .new_browsing_context_info
            .as_ref()
            .map(|info| info.is_private)
            .or_else(|| {
                self.browsing_contexts
                    .get(&change.browsing_context_id)
                    .map(|context| context.is_private)
            })
        else {
            return;
        };

        // A resize that came since the load began was sent to the old page only, and is kept
        // where `replace_first_page` finds it.
        change.viewport_details = self
            .browsing_contexts
            .get(&change.browsing_context_id)
            .map(|context| context.viewport_details)
            .or_else(|| {
                self.webviews
                    .get_mut(&webview_id)?
                    .take_pending_viewport_details(&change.browsing_context_id)
            })
            .unwrap_or(change.viewport_details);

        // An address of the same site that the person asked for, and that leads to another one:
        // the tab's ties are cut as for an address of that site.
        let top_level = BrowsingContextId::from(webview_id);
        if change.cuts_ties.is_none() &&
            change.asked_by == LoadAskedBy::Person &&
            change.browsing_context_id == top_level &&
            !load_data.reload_navigation &&
            self.browsing_contexts.get(&top_level).is_some_and(|shown| {
                self.leaves_site(webview_id, shown.pipeline_id, &load_data.url)
            })
        {
            change.cuts_ties = Some(TiesCut {
                group: Default::default(),
            });
        }

        self.new_pipeline(
            new_pipeline_id,
            change.browsing_context_id,
            webview_id,
            parent_pipeline_id,
            opener.filter(|_| change.cuts_ties.is_none()),
            change.viewport_details,
            load_data,
            is_private,
            target_snapshot_params,
            name,
            change.cuts_ties.as_ref().map(|cut| &cut.group),
            None,
            Some(redirect),
        );

        change.new_pipeline_id = new_pipeline_id;
        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            webview.pending_pipeline_replaced(old_pipeline_id, new_pipeline_id);
            webview.add_pending_change(change);
        }
        // Closed only now: with no change pending, a waiting screenshot would be taken of the
        // old page.
        self.close_pipeline(old_pipeline_id, DiscardBrowsingContext::No);
    }

    /// Tells the `<iframe>` around `frame` that no page it asked for is coming. Not while
    /// another load of the frame is asked for or on its way.
    fn settle_frame_if_no_load_is_coming(
        &mut self,
        webview_id: WebViewId,
        frame: BrowsingContextId,
    ) {
        let on_its_way = self.webviews.get(&webview_id).is_some_and(|webview| {
            webview
                .pending_changes
                .iter()
                .any(|change| change.browsing_context_id == frame)
        });
        if !on_its_way && !self.asked_frame_loads.contains_key(&frame) {
            self.settle_frame(frame, UpdatePipelineIdReason::NotLoaded);
        }
    }

    /// A load that the parent's event loop was asked a number for is not made. Its `<iframe>`
    /// waits for that number, so it is told which page the frame has. The `reason` is `NotLoaded`
    /// for a load that the frame asked for, which only settles the question, and `Reload` for a
    /// refused load of the parent's own, which also ends the hold on `load`.
    fn settle_frame(
        &mut self,
        browsing_context_id: BrowsingContextId,
        reason: UpdatePipelineIdReason,
    ) {
        let Some(browsing_context) = self.browsing_contexts.get(&browsing_context_id) else {
            return;
        };
        let Some(parent_pipeline_id) = browsing_context.parent_pipeline_id else {
            return;
        };
        let msg = ScriptThreadMessage::UpdatePipelineId(
            parent_pipeline_id,
            browsing_context_id,
            browsing_context.webview_id,
            browsing_context.pipeline_id,
            reason,
        );
        self.send_message_to_pipeline(parent_pipeline_id, msg, "Frame load dropped after closure");
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_script_new_iframe(&mut self, load_info: IFrameLoadInfoWithData) {
        let IFrameLoadInfo {
            parent_pipeline_id,
            new_pipeline_id,
            browsing_context_id,
            webview_id,
            target_snapshot_params,
            ..
        } = load_info.info;
        self.count_left_out_sandboxing_flags(
            parent_pipeline_id,
            "ScriptNewIFrame",
            target_snapshot_params.sandboxing_flags,
            self.sandboxing_flags_of(parent_pipeline_id),
        );

        if self.was_asked_to_close(parent_pipeline_id) {
            return;
        }

        let (script_sender, parent_browsing_context_id) =
            match self.pipelines.get(&parent_pipeline_id) {
                Some(pipeline) => (pipeline.event_loop.clone(), pipeline.browsing_context_id),
                None => {
                    return warn!(
                        "{}: Script loaded url in closed iframe pipeline",
                        parent_pipeline_id
                    );
                },
            };
        let (is_private, is_parent_secure, parent_upgrade_insecure_navigations_set) =
            match self.browsing_contexts.get(&parent_browsing_context_id) {
                Some(ctx) => (
                    ctx.is_private,
                    ctx.inherited_secure_context,
                    ctx.upgrade_insecure_navigations_set.clone(),
                ),
                None => {
                    return warn!(
                        "{}: New iframe {} loaded in closed parent browsing context",
                        parent_browsing_context_id, browsing_context_id,
                    );
                },
            };

        let webview_hidden = self
            .webviews
            .get(&webview_id)
            .is_none_or(|webview| webview.hidden());
        self.place_page(Some(parent_pipeline_id), new_pipeline_id, webview_id);
        third_party::note_page(
            new_pipeline_id,
            self.above_a_page_in(Some(parent_pipeline_id)),
            is_private,
        );
        let pipeline = Pipeline::new_already_spawned(
            new_pipeline_id,
            browsing_context_id,
            webview_id,
            None,
            script_sender,
            self.paint_proxy.clone(),
            webview_hidden,
            load_info.load_data,
            // An iframe that a page of the process made.
            true,
            self.a_new_page_belongs_to_its_tab(Some(parent_pipeline_id)),
            self.tab_page_of(parent_pipeline_id),
            sandbox_limits::of_nested_page(
                self.sandboxing_flags_of(parent_pipeline_id),
                target_snapshot_params.sandboxing_flags,
            ),
        );

        assert!(!self.pipelines.contains_key(&new_pipeline_id));
        self.pipelines.insert(new_pipeline_id, pipeline);

        // Per <https://html.spec.whatwg.org/multipage/#initialize-the-navigable>
        // we want to set the session history entry directly instead of adding
        // a pending operation.
        self.new_browsing_context(
            browsing_context_id,
            webview_id,
            new_pipeline_id,
            Some(parent_pipeline_id),
            load_info.viewport_details,
            is_private,
            is_parent_secure,
            parent_upgrade_insecure_navigations_set,
        );
        self.set_target_snapshot_params(browsing_context_id, target_snapshot_params);

        // The process made the frame as one that is fully active. If the page that it is in was
        // left meanwhile, the page's own update came before the constellation knew the frame, so
        // the frame has to be told here. Otherwise Back would be no change for it, and it would
        // not draw again what was not taken from it while it was out of the tab
        // (docs/design/process-broker/802-what-a-tab-shows.md).
        let activity = self.get_activity(new_pipeline_id);
        if activity != DocumentActivity::FullyActive {
            self.set_activity(new_pipeline_id, activity);
        }
    }

    /// What is above a page in a frame of `parent`, `None` for the page of a tab
    /// (`net_traits::third_party`): from the constellation's own tree, not from what a process
    /// says of its ancestors.
    fn above_a_page_in(&self, parent: Option<PipelineId>) -> Above {
        let Some(parent) = parent else {
            return Above::Nothing;
        };
        third_party::above_a_child_of(parent, self.origin_for_third_party(parent).as_ref())
    }

    /// The origin that the page `pipeline_id` counts by (`net_traits::third_party`). An `about:`
    /// page that has no origin of its own, and has not said that it is opaque, gives `None`. An
    /// opaque origin is the one that the constellation keeps for the document.
    fn origin_for_third_party(&self, pipeline_id: PipelineId) -> Option<ImmutableOrigin> {
        let pipeline = self.pipelines.get(&pipeline_id)?;
        let has_no_origin_of_its_own = pipeline.url().scheme() == "about" &&
            !matches!(pipeline.load_data.load_origin, LoadOrigin::Script(_)) &&
            !pipeline.is_sandboxed_from_its_origin();
        if has_no_origin_of_its_own {
            return None;
        }
        let origin = pipeline.origin();
        Some(if origin.is_tuple() {
            origin
        } else {
            pipeline.opaque_origin_for_third_party.clone()
        })
    }

    /// [`third_party::site_above_an_opened_blob`] for a load of a tab, by what the constellation
    /// knows of the page that asks for it and the file manager of the address.
    fn site_above_a_tab(&self, load_data: &LoadData, is_private: bool) -> Option<Site> {
        if load_data.url.scheme() != "blob" {
            return None;
        }
        let asker = load_data.creator_pipeline_id?;
        let origin = self.origin_for_third_party(asker)?;
        let id = parse_blob_url(&load_data.url).ok()?;
        let threads = if is_private {
            &self.private_resource_threads
        } else {
            &self.public_resource_threads
        };
        let (sender, receiver) = generic_channel::channel()?;
        threads
            .core_thread
            .send(CoreResourceMsg::ToFileManager(
                FileManagerThreadMsg::PartitionsOfBlob(id, load_data.url.origin(), sender),
            ))
            .ok()?;
        let open_to = receiver.recv().ok()?;
        third_party::site_above_an_opened_blob(asker, &origin, &load_data.url, &open_to)
    }

    /// Which channels of `origin` the page `pipeline_id` speaks on: `None` for those of its
    /// site. An embedded document has channels that end with the page it is embedded in, named
    /// by the page at the top above it.
    fn channel_partition(
        &self,
        pipeline_id: PipelineId,
        origin: &ImmutableOrigin,
    ) -> Option<PipelineId> {
        if !third_party::is_embedded(pipeline_id, origin) {
            return None;
        }
        let above = pages_above(pipeline_id, |page| {
            let context = self.pipelines.get(&page)?.browsing_context_id;
            self.browsing_contexts.get(&context)?.parent_pipeline_id
        });
        Some(above.last().copied().unwrap_or(pipeline_id))
    }

    /// The user's last click or key press in the web view, if it counts for the page `asker`.
    fn last_activation_reaching(
        &self,
        webview_id: WebViewId,
        asker: PipelineId,
    ) -> Option<InputEventId> {
        let (clicked, input) = self
            .webviews
            .get(&webview_id)
            .and_then(|webview| webview.last_activation)?;
        let parent_of = |page: PipelineId| {
            let context = self.pipelines.get(&page)?.browsing_context_id;
            self.browsing_contexts.get(&context)?.parent_pipeline_id
        };
        let reaches = click_reaches(clicked, asker, parent_of, || {
            match (self.pipelines.get(&clicked), self.pipelines.get(&asker)) {
                (Some(clicked), Some(asker)) => clicked.origin() == asker.origin(),
                _ => false,
            }
        });
        reaches.then_some(input)
    }

    /// What a page is told of the page `pipeline_id` above it.
    fn origin_details_of(&self, pipeline_id: PipelineId) -> Option<OriginDetails> {
        details_to_tell(
            self.pipelines
                .get(&pipeline_id)
                .map(|pipeline| pipeline.document_origin_details.as_ref()),
        )
    }

    /// Keep what a page says of its document. Its list of the origins above is kept only as far
    /// as it is one of the pages that the constellation knows to be above it (check 15).
    fn handle_set_document_origin_details(
        &mut self,
        source: PipelineId,
        origin: OriginSnapshot,
        mut ancestor_origins: Vec<ImmutableOrigin>,
    ) {
        if !ancestor_origins.is_empty() {
            let above = pages_above(source, |page| {
                let context = self.pipelines.get(&page)?.browsing_context_id;
                self.browsing_contexts.get(&context)?.parent_pipeline_id
            });
            // A part of the tree that is being closed cannot be read, and says nothing against
            // the process.
            let readable = std::iter::once(&source).chain(&above).all(|page| {
                self.pipelines.get(page).is_some_and(|page| {
                    self.browsing_contexts
                        .contains_key(&page.browsing_context_id)
                })
            });
            let recorded: Vec<_> = above
                .iter()
                .map(|page| {
                    let said = self.pipelines.get(page)?.document_origin_details.as_ref()?;
                    Some(said.0.immutable().clone())
                })
                .collect();
            if !readable {
                ancestor_origins.clear();
            } else if !list_fits(&ancestor_origins, &recorded) {
                ancestor_origins.clear();
                if let Some(pipeline) = self.pipelines.get(&source) {
                    pipeline.event_loop.refuse(
                        "SetDocumentOriginDetails",
                        "the list of the origins above is not one of the pages above".to_owned(),
                    );
                }
            }
        }
        // A page that has been closed meanwhile is gone, and has nothing below it.
        if let Some(pipeline) = self.pipelines.get_mut(&source) {
            pipeline.document_origin_details = Some((origin, ancestor_origins));
        }
    }

    /// The sandbox flags that are stored for a page: `None` for a page without a record.
    fn sandboxing_flags_of(&self, pipeline_id: PipelineId) -> Option<SandboxingFlagSet> {
        self.pipelines
            .get(&pipeline_id)
            .map(|pipeline| pipeline.sandboxing_flags)
    }

    /// Counts against the process of `page` a statement in `message` that leaves out flags of
    /// `floor`, which `page` passes on: an honest process never has fewer to state. What is
    /// left out is added where the statement is used (`sandbox_limits.rs`).
    fn count_left_out_sandboxing_flags(
        &self,
        page: PipelineId,
        message: &'static str,
        stated: SandboxingFlagSet,
        floor: Option<SandboxingFlagSet>,
    ) {
        let Some(floor) = floor.filter(|floor| !stated.contains(*floor)) else {
            return;
        };
        let reason = format!(
            "it left out sandboxing flags of its page {page} ({:?}), which were kept",
            floor.difference(stated)
        );
        #[cfg(feature = "multiprocess")]
        if let Some(record) = self
            .pipelines
            .get(&page)
            .and_then(|pipeline| pipeline.event_loop.process_record())
        {
            record.refuse(preck_broker::constellation::CHANNEL, message, reason);
            return;
        }
        warn!("{message}: {reason}");
    }

    fn set_target_snapshot_params(
        &mut self,
        browsing_context_id: BrowsingContextId,
        target_snapshot_params: TargetSnapshotParams,
    ) {
        match self.browsing_contexts.get_mut(&browsing_context_id) {
            Some(context) => context.target_snapshot_params = target_snapshot_params,
            None => warn!("{browsing_context_id}: Target snapshot params for a closed context"),
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_script_new_auxiliary(&mut self, load_info: AuxiliaryWebViewCreationRequest) {
        let AuxiliaryWebViewCreationRequest {
            mut load_data,
            opener_webview_id,
            opener_pipeline_id,
            noopener,
            name,
            response_sender,
        } = load_info;

        load_data.site_above = None;
        // A new window has no document whose place a script's result could take.
        if self.was_asked_to_close(opener_pipeline_id) || load_data.js_eval_result.is_some() {
            let _ = response_sender.send(None);
            return;
        }

        let Some(browsing_context_group) =
            self.browsing_context_group_for_webview_id(&opener_webview_id)
        else {
            warn!("Opener WebView ({opener_webview_id:?}) not found for new auxiliary WebView");
            let _ = response_sender.send(None);
            return;
        };

        // A page that has been left, or a frame of one, opens nothing: what it opened would
        // have a hold on the page that the tab shows now.
        if self.get_activity(opener_pipeline_id) != DocumentActivity::FullyActive {
            let _ = response_sender.send(None);
            return;
        }

        let Some((webview_id_sender, webview_id_receiver)) = generic_channel::channel() else {
            warn!("Failed to create channel");
            let _ = response_sender.send(None);
            return;
        };
        self.constellation_to_embedder_proxy
            .send(ConstellationToEmbedderMsg::AllowOpeningWebView(
                opener_webview_id,
                self.last_activation_reaching(opener_webview_id, opener_pipeline_id),
                self.pipelines
                    .get(&opener_pipeline_id)
                    .map(|pipeline| pipeline.origin()),
                webview_id_sender,
            ));
        let NewWebViewDetails {
            webview_id: new_webview_id,
            viewport_details,
            user_content_manager_id,
            // A page that a page opened has its opener's kind, whatever the embedder says.
            is_private: _,
            link: _,
        } = match webview_id_receiver.recv() {
            Ok(Some(new_webview_details)) => new_webview_details,
            Ok(None) | Err(_) => {
                let _ = response_sender.send(None);
                return;
            },
        };
        let new_browsing_context_id = BrowsingContextId::from(new_webview_id);

        let (script_sender, opener_browsing_context_id) =
            match self.pipelines.get(&opener_pipeline_id) {
                Some(pipeline) => (pipeline.event_loop.clone(), pipeline.browsing_context_id),
                None => {
                    return warn!(
                        "{}: Auxiliary loaded url in closed iframe pipeline",
                        opener_pipeline_id
                    );
                },
            };
        let (is_opener_private, is_opener_secure, opener_upgrade_insecure_navigations_set) =
            match self.browsing_contexts.get(&opener_browsing_context_id) {
                Some(ctx) => (
                    ctx.is_private,
                    ctx.inherited_secure_context,
                    ctx.upgrade_insecure_navigations_set.clone(),
                ),
                None => {
                    return warn!(
                        "{}: New auxiliary {} loaded in closed opener browsing context",
                        opener_browsing_context_id, new_browsing_context_id,
                    );
                },
            };
        let new_pipeline_id = PipelineId::new();
        // The page of a tab: nothing is above it. Before the opener hears of it.
        third_party::note_page(new_pipeline_id, Above::Nothing, is_opener_private);
        // The page that opened the window may copy its tab's session storage into it, once
        // (docs/design/process-broker.md, check 22); the copy is what the page asks for next.
        script_sender.allow_session_storage_copy(
            opener_webview_id,
            new_webview_id,
            new_pipeline_id,
        );
        self.count_left_out_sandboxing_flags(
            opener_pipeline_id,
            "CreateAuxiliaryWebView",
            load_data.creation_sandboxing_flag_set,
            // What the opener passes on: nothing, if its windows leave the sandbox.
            self.sandboxing_flags_of(opener_pipeline_id).map(|flags| {
                sandbox_limits::of_auxiliary_window(Some(flags), SandboxingFlagSet::empty())
            }),
        );
        // The window's popup sandboxing flag set, which it keeps whatever it loads. The
        // opener's process states it, and cannot state less than the opener passes on.
        let popup_sandboxing_flags = sandbox_limits::of_auxiliary_window(
            self.sandboxing_flags_of(opener_pipeline_id),
            load_data.creation_sandboxing_flag_set,
        );
        // The window begins blank, and its opener may `document.open()` it.
        script_sender.note_blank_page(
            new_pipeline_id,
            opener_pipeline_id,
            &load_data,
            popup_sandboxing_flags,
        );
        let blank_event_loop = Rc::downgrade(&script_sender);
        let pipeline = Pipeline::new_already_spawned(
            new_pipeline_id,
            new_browsing_context_id,
            new_webview_id,
            // Every later page of the tab gets its opener from the page before it, so what is
            // left out here is never there.
            (!noopener).then_some(opener_browsing_context_id),
            script_sender,
            self.paint_proxy.clone(),
            // New auxiliary WebViews start out as visible. The embedder can still
            // hide it with an explicit call to `WebView::hide()` in which case a
            // followup message will arrive to the Constellation to hide it.
            false, /* hidden */
            load_data,
            // A window that a page opened is the top of its own web view, and belongs to it.
            false,
            true,
            None,
            popup_sandboxing_flags,
        );
        let _ = response_sender.send(Some(AuxiliaryWebViewCreationResponse {
            new_webview_id,
            new_pipeline_id,
            user_content_manager_id,
        }));

        assert!(!self.pipelines.contains_key(&new_pipeline_id));
        self.pipelines.insert(new_pipeline_id, pipeline);

        // With `noopener` the window is in a group of its own, so that its pages share no event
        // loop with the opener's, where the two would find each other by name. The blank page
        // that it begins with is in the opener's event loop all the same.
        let browsing_context_group = if noopener {
            Default::default()
        } else {
            browsing_context_group
        };

        let mut new_webview = ConstellationWebView::new(
            new_webview_id,
            browsing_context_group,
            new_browsing_context_id,
            user_content_manager_id,
            is_opener_private,
        );

        // Kept by the window: its opener may close, and it may open windows of its own.
        new_webview.compile_share = self.compile_share_of(opener_webview_id);
        new_webview.opened_by_page = true;
        new_webview.opened_with_noopener = noopener.then_some(OpenedWithNoopener {
            blank: new_pipeline_id,
            blank_event_loop,
            name,
        });

        // Inherit the opener's theme, which is also what script does. This
        // ensures that the two states are in sync.
        let opener_theme = self
            .webviews
            .get(&opener_webview_id)
            .map_or(Theme::Light, |webview| webview.theme());
        new_webview.set_theme(opener_theme);
        // Per <https://html.spec.whatwg.org/multipage/#initialize-the-navigable>
        // we want to set the session history entry directly instead of adding
        // a pending operation.
        self.webviews.insert(new_webview_id, new_webview);
        self.note_shown_tab(new_webview_id, false);
        self.new_browsing_context(
            new_browsing_context_id,
            new_webview_id,
            new_pipeline_id,
            None,
            viewport_details,
            is_opener_private,
            is_opener_secure,
            opener_upgrade_insecure_navigations_set,
        );
        self.set_target_snapshot_params(
            new_browsing_context_id,
            TargetSnapshotParams {
                sandboxing_flags: popup_sandboxing_flags,
                ..Default::default()
            },
        );
        self.set_frame_tree_for_webview(new_webview_id);
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_refresh_cursor(&self, pipeline_id: PipelineId) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };

        if let Err(error) = pipeline
            .event_loop
            .send(ScriptThreadMessage::RefreshCursor(pipeline_id))
        {
            warn!("Could not send RefreshCursor message to pipeline: {error:?}");
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_change_running_animations_state(
        &mut self,
        pipeline_id: PipelineId,
        animation_state: AnimationState,
    ) {
        match animation_state {
            AnimationState::AnimationCallbacksPresent => {
                self.handle_change_document_animation_frame_provider_state(pipeline_id, true);
            },
            AnimationState::AnimationCallbacksAbsent => {
                self.handle_change_document_animation_frame_provider_state(pipeline_id, false);
            },
            AnimationState::AnimationsPresent | AnimationState::NoAnimationsPresent => {
                if let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) &&
                    pipeline.animation_state != animation_state
                {
                    pipeline.animation_state = animation_state;
                    self.paint_proxy
                        .send(PaintMessage::ChangeRunningAnimationsState(
                            pipeline.webview_id,
                            pipeline_id,
                            animation_state,
                        ))
                }
            },
        }
    }

    fn send_animation_frame_callbacks_state_if_changed(&mut self, pipeline_id: PipelineId) {
        let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) else {
            return;
        };

        // Paint only tracks per-pipeline callback state.
        let callbacks_active =
            pipeline.document_callbacks_active || !pipeline.worker_callbacks_active.is_empty();
        if pipeline.last_callbacks_active_sent_to_paint == callbacks_active {
            return;
        }

        pipeline.last_callbacks_active_sent_to_paint = callbacks_active;
        let animation_state = if callbacks_active {
            AnimationState::AnimationCallbacksPresent
        } else {
            AnimationState::AnimationCallbacksAbsent
        };

        self.paint_proxy
            .send(PaintMessage::ChangeRunningAnimationsState(
                pipeline.webview_id,
                pipeline_id,
                animation_state,
            ));
    }

    fn handle_change_document_animation_frame_provider_state(
        &mut self,
        pipeline_id: PipelineId,
        active: bool,
    ) {
        let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) else {
            return;
        };

        if pipeline.document_callbacks_active == active {
            return;
        }

        pipeline.document_callbacks_active = active;
        self.send_animation_frame_callbacks_state_if_changed(pipeline_id);
    }

    fn handle_register_worker_animation_frame_provider(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        worker_id: WorkerId,
        sender: GenericSender<WorkerAnimationFrameTick>,
    ) {
        if !self.pipelines.contains_key(&pipeline_id) {
            debug!(
                "Ignoring worker animation frame provider for closed pipeline: worker={worker_id:?}, pipeline={pipeline_id:?} ---->",
            );
            return;
        }

        debug!(
            "Registering worker animation frame provider: worker={worker_id:?}, pipeline={pipeline_id:?}---->",
        );
        let provider = WorkerAnimationFrameProvider {
            webview_id,
            sender,
            tick_pending: false,
        };
        if !self
            .worker_animation_frame_providers
            .register(worker_id, pipeline_id, provider)
        {
            warn!("{pipeline_id:?} registered a worker of another page: {worker_id:?}");
        }
    }

    fn handle_unregister_worker_animation_frame_provider(
        &mut self,
        pipeline_id: PipelineId,
        worker_id: WorkerId,
    ) {
        if self
            .worker_animation_frame_providers
            .unregister(worker_id, pipeline_id)
            .is_none()
        {
            return;
        }

        debug!(
            "Unregistering worker animation frame provider: worker={worker_id:?}, pipeline={pipeline_id:?}",
        );
        if let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) {
            pipeline.worker_callbacks_active.remove(&worker_id);
        }
        self.send_animation_frame_callbacks_state_if_changed(pipeline_id);
    }

    fn remove_worker_animation_frame_providers_for_pipeline(&mut self, pipeline_id: PipelineId) {
        let worker_ids = self
            .worker_animation_frame_providers
            .remove_page(pipeline_id);

        if worker_ids.is_empty() {
            return;
        }

        if let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) {
            let mut changed = false;
            for worker_id in &worker_ids {
                changed |= pipeline.worker_callbacks_active.remove(worker_id);
            }
            if changed {
                self.send_animation_frame_callbacks_state_if_changed(pipeline_id);
            }
        }
    }

    fn handle_change_worker_animation_frame_provider_state(
        &mut self,
        pipeline_id: PipelineId,
        worker_id: WorkerId,
        active: bool,
    ) {
        if self
            .worker_animation_frame_providers
            .page_of(worker_id)
            .is_some_and(|registered_by| registered_by != pipeline_id)
        {
            warn!("Worker animation frame state arrived for an unexpected pipeline --->");
            return;
        }
        let Some(provider) = self.worker_animation_frame_providers.get_mut(worker_id) else {
            return;
        };
        let provider_webview_id = provider.webview_id;
        let tick_was_pending = std::mem::take(&mut provider.tick_pending);

        if !self.pipelines.contains_key(&pipeline_id) {
            debug!(
                "Removing worker animation frame provider for closed pipeline: worker={worker_id:?}, pipeline={pipeline_id:?}",
            );
            self.worker_animation_frame_providers
                .unregister(worker_id, pipeline_id);
            return;
        }

        let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) else {
            return;
        };

        let changed = if active {
            pipeline.worker_callbacks_active.insert(worker_id)
        } else {
            pipeline.worker_callbacks_active.remove(&worker_id)
        };
        debug!(
            "Worker animation frame provider state: worker={worker_id:?}, pipeline={pipeline_id:?}, active={active}, changed={changed}",
        );
        if changed {
            self.send_animation_frame_callbacks_state_if_changed(pipeline_id);
        } else if active && tick_was_pending {
            // Worker only rAF may not produce a display list so request a frame
            // for the next refresh-driver tick.
            self.paint_proxy
                .send(PaintMessage::GenerateFrame(vec![PainterId::from(
                    provider_webview_id,
                )]));
        }
    }

    fn deliver_rendering_opportunity_to_worker(&mut self, worker_id: WorkerId) {
        let mut send_failed = false;
        {
            let Some(provider) = self.worker_animation_frame_providers.get_mut(worker_id) else {
                return;
            };
            if provider.tick_pending {
                debug!("Skipping pending rendering opportunity: worker={worker_id:?}");
                return;
            }
            if provider.sender.send(WorkerAnimationFrameTick).is_err() {
                send_failed = true;
            } else {
                debug!("Delivered rendering opportunity: worker={worker_id:?}");
                provider.tick_pending = true;
            }
        }

        if send_failed &&
            let Some(pipeline_id) = self.worker_animation_frame_providers.page_of(worker_id)
        {
            self.handle_unregister_worker_animation_frame_provider(pipeline_id, worker_id);
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#rendering-opportunity>
    #[servo_tracing::instrument(skip_all)]
    fn handle_tick_animation(&mut self, webview_ids: Vec<WebViewId>) {
        let mut animating_event_loops = HashSet::new();
        let mut animating_workers = FxHashSet::default();

        for webview_id in webview_ids.iter() {
            for browsing_context in self.fully_active_browsing_contexts_iter(*webview_id) {
                let Some(pipeline) = self.pipelines.get(&browsing_context.pipeline_id) else {
                    continue;
                };

                animating_workers.extend(pipeline.worker_callbacks_active.iter().copied());

                // Window rAF still follows the existing script-thread path.
                let event_loop = &pipeline.event_loop;
                if !animating_event_loops.contains(&event_loop.id()) {
                    // No error handling here. It's unclear what to do when this fails as the error isn't associated
                    // with a particular pipeline. In addition, the danger of not progressing animations is pretty
                    // low, so it's probably safe to ignore this error and handle the crashed ScriptThread on
                    // some other message.
                    let _ = event_loop
                        .send(ScriptThreadMessage::TickAllAnimations(webview_ids.clone()));
                    animating_event_loops.insert(event_loop.id());
                }
            }
        }

        // Step 6.1.2 runs on the worker event loop; constellation only sends
        // tick messages for workers active on this refresh tick.
        for worker_id in animating_workers {
            let Some(provider) = self.worker_animation_frame_providers.get(worker_id) else {
                error!(
                    "No animation frame provider found for active worker: worker={worker_id:?}, webviews={webview_ids:?}",
                );
                continue;
            };
            if webview_ids.contains(&provider.webview_id) {
                self.deliver_rendering_opportunity_to_worker(worker_id);
            } else {
                error!(
                    "Worker animation frame provider's WebView is not part of the current refresh tick: worker={worker_id:?}, provider_webview={:?}, webviews={webview_ids:?}",
                    provider.webview_id,
                );
            }
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_no_longer_waiting_on_asynchronous_image_updates(
        &mut self,
        pipeline_ids: Vec<PipelineId>,
    ) {
        for pipeline_id in pipeline_ids.into_iter() {
            if let Some(pipeline) = self.pipelines.get(&pipeline_id) {
                let _ = pipeline.event_loop.send(
                    ScriptThreadMessage::NoLongerWaitingOnAsychronousImageUpdates(pipeline_id),
                );
            }
        }
    }

    /// Whether a load that a content process sends may take the place of the page of `shown`. A
    /// load that is the result of a `javascript:` URL has the address that the document there
    /// has (`load_checks::is_address_of_a_page`); any other load passes.
    fn may_load_in_place_of(&self, shown: PipelineId, load_data: &LoadData) -> bool {
        if load_data.js_eval_result.is_none() {
            return true;
        }
        let Some(event_loop) = self
            .pipelines
            .get(&shown)
            .map(|pipeline| pipeline.event_loop.id())
        else {
            return false;
        };
        let may = is_address_of_a_page(
            &load_data.url,
            self.pipelines
                .values()
                .filter(|pipeline| pipeline.event_loop.id() == event_loop)
                .map(|pipeline| pipeline.url()),
        );
        if !may {
            warn!("{shown}: Dropped a script's result that is not at the document's address");
        }
        may
    }

    /// Schedule a navigation(via load_url).
    /// 1: Ask the embedder for permission.
    /// 2: Store the details of the navigation, pending approval from the embedder.
    #[servo_tracing::instrument(skip_all)]
    fn schedule_navigation(
        &mut self,
        webview_id: WebViewId,
        source_id: PipelineId,
        load_data: LoadData,
        history_handling: NavigationHistoryBehavior,
        target_snapshot_params: TargetSnapshotParams,
    ) {
        let is_initial_about_blank = is_initial_about_blank(&load_data);
        if self.stopping.contains(&source_id) && !is_initial_about_blank {
            return;
        }
        // The first reload that a page asks for after the person asked for one is the person's.
        let asked_by = if load_data.reload_navigation && self.reloads_asked_for.remove(&source_id) {
            LoadAskedBy::Person
        } else {
            LoadAskedBy::Page(load_data.creator_pipeline_id)
        };
        self.last_navigation_request.0 += 1;
        let number = self.last_navigation_request;
        let navigation = PendingApprovalNavigation {
            number,
            load_data: load_data.clone(),
            history_behaviour: history_handling,
            target_snapshot_params,
            asked_by,
        };
        // A newer request takes the place of one that the embedder has not answered yet, by the
        // same rule as for a page that is on its way (issue #1944). The answer to the older one
        // is then not taken.
        match self.pending_approval_navigations.entry(source_id) {
            Entry::Occupied(mut entry) if asked_by.may_replace(entry.get().asked_by) => {
                entry.insert(navigation);
            },
            Entry::Occupied(_) => {
                return warn!(
                    "{}: Tried to schedule a navigation while another's is pending",
                    source_id
                );
            },
            Entry::Vacant(entry) => {
                let _ = entry.insert(navigation);
            },
        };

        if is_initial_about_blank {
            // The initial about:blank is not a navigation; the embedder only
            // cares about a navigation that follows it.
            self.handle_allow_navigation_response(source_id, number, true);
        } else {
            // Whether the pipeline is the top-level document of the webview or one of the frames
            // in it: an embedder may treat what a frame asks for as the page's own matter.
            let top_level = self.pipelines.get(&source_id).is_some_and(|pipeline| {
                pipeline.browsing_context_id == BrowsingContextId::from(webview_id)
            });
            // Allow the embedder to handle the url itself
            self.constellation_to_embedder_proxy.send(
                ConstellationToEmbedderMsg::AllowNavigationRequest(
                    webview_id,
                    source_id,
                    number,
                    load_data.url,
                    top_level,
                ),
            );
        }
    }

    /// Load an address that the person asks for into a tab whose first page has not come yet, so
    /// that it has no browsing context. The new page takes the place of the pending one, with what
    /// the tab was made with.
    #[servo_tracing::instrument(skip_all)]
    fn replace_first_page(&mut self, webview_id: WebViewId, load_data: LoadData) {
        let browsing_context_id = BrowsingContextId::from(webview_id);
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return warn!("{}: LoadUrl for unknown WebView", webview_id);
        };
        let mut superseded_pending_changes =
            webview.remove_pending_changes_for_browsing_context_id(browsing_context_id);
        let Some((new_browsing_context_info, viewport_details)) = superseded_pending_changes
            .iter_mut()
            .find_map(|change| {
                let info = change.new_browsing_context_info.take()?;
                Some((info, change.viewport_details))
            })
            .or_else(|| webview.first_page_given_up.take())
        else {
            return warn!("{}: LoadUrl for unknown browsing context", webview_id);
        };
        // A resize that came while there was no browsing context is kept here.
        let viewport_details = webview
            .take_pending_viewport_details(&browsing_context_id)
            .unwrap_or(viewport_details);
        let is_private = new_browsing_context_info.is_private;

        let new_pipeline_id = PipelineId::new();
        webview.add_pending_change(SessionHistoryChange {
            webview_id,
            browsing_context_id,
            new_pipeline_id,
            replace: None,
            new_browsing_context_info: Some(new_browsing_context_info),
            viewport_details,
            history_distance: 0,
            asked_by: LoadAskedBy::Person,
            in_place_of_lost_page: false,
            cuts_ties: None,
        });
        // Report the navigation before creating the pipeline.
        self.send_webdriver_load_status(webview_id, LoadStatus::Started);
        self.new_pipeline(
            new_pipeline_id,
            browsing_context_id,
            webview_id,
            None,
            None,
            viewport_details,
            load_data,
            is_private,
            TargetSnapshotParams::default(),
            None,
            None,
            None,
            None,
        );
        for change in superseded_pending_changes {
            self.close_pipeline(change.new_pipeline_id, DiscardBrowsingContext::No);
        }
    }

    /// Perform a navigation previously requested by script, if approved by the embedder.
    /// If there is already a pending page (self.pending_changes), it will not be overridden;
    /// However, if the id is not encompassed by another change, it will be.
    fn handle_allow_navigation_response(
        &mut self,
        pipeline_id: PipelineId,
        number: NavigationRequestNumber,
        allowed: bool,
    ) {
        // A newer request of the same page may have taken the place of the one that is answered.
        // The newer one waits for its own answer.
        let pending = match self.pending_approval_navigations.entry(pipeline_id) {
            Entry::Occupied(entry) if entry.get().number == number => entry.remove(),
            Entry::Occupied(_) => {
                return debug!("{pipeline_id}: Answer to a navigation request that was replaced");
            },
            Entry::Vacant(_) => {
                return warn!("{pipeline_id}: AllowNavigationResponse for unknown request");
            },
        };

        let webview_id = match self.pipelines.get(&pipeline_id) {
            Some(pipeline) => pipeline.webview_id,
            None => return warn!("{}: Attempted to navigate after closure", pipeline_id),
        };

        if allowed {
            self.load_url(
                webview_id,
                pipeline_id,
                pending.load_data,
                pending.history_behaviour,
                pending.target_snapshot_params,
                pending.asked_by,
                // A page asked for it.
                false,
            );
            return;
        }

        self.end_navigation_not_made(webview_id, pipeline_id);
    }

    #[servo_tracing::instrument(skip_all)]
    #[expect(clippy::too_many_arguments)]
    fn load_url(
        &mut self,
        webview_id: WebViewId,
        source_id: PipelineId,
        mut load_data: LoadData,
        history_handling: NavigationHistoryBehavior,
        mut target_snapshot_params: TargetSnapshotParams,
        asked_by: LoadAskedBy,
        // The person sends the tab to another site.
        cuts_ties: bool,
    ) -> Option<PipelineId> {
        debug!(
            "{}: Loading ({}replacing): {}",
            source_id,
            match history_handling {
                NavigationHistoryBehavior::Push => "not ",
                NavigationHistoryBehavior::Replace => "",
                NavigationHistoryBehavior::Auto => "unsure if ",
            },
            load_data.url,
        );
        // If this load targets an iframe, its framing element may exist
        // in a separate script thread than the framed document that initiated
        // the new load. The framing element must be notified about the
        // requested change so it can update its internal state.
        //
        // If replace is true, the current entry is replaced instead of a new entry being added.
        // An address that the person asks for in place of a page lost to a crash.
        let from_lost_page =
            asked_by == LoadAskedBy::Person && self.lost_page(webview_id, source_id).is_some();
        let (browsing_context_id, opener) = match self.pipelines.get(&source_id) {
            Some(pipeline) => (pipeline.browsing_context_id, pipeline.opener),
            None if from_lost_page => (
                BrowsingContextId::from(webview_id),
                self.webviews
                    .get(&webview_id)
                    .and_then(|webview| webview.lost_page.as_ref())
                    .and_then(|lost| lost.opener),
            ),
            None => {
                warn!("{}: Loaded after closure", source_id);
                return None;
            },
        };
        let (
            viewport_details,
            pipeline_id,
            parent_pipeline_id,
            is_private,
            upgrade_insecure_navigations_set,
            context_sandboxing_flags,
        ) = match self.browsing_contexts.get(&browsing_context_id) {
            Some(ctx) => (
                ctx.viewport_details,
                ctx.pipeline_id,
                ctx.parent_pipeline_id,
                ctx.is_private,
                ctx.upgrade_insecure_navigations_set.clone(),
                ctx.target_snapshot_params.sandboxing_flags,
            ),
            None => {
                // This should technically never happen (since `load_url` is
                // only called on existing browsing contexts), but we prefer to
                // avoid `expect`s or `unwrap`s in `Constellation` to ward
                // against future changes that might break things.
                warn!(
                    "{}: Loaded url in closed {}",
                    source_id, browsing_context_id,
                );
                return None;
            },
        };

        // Set where the load is the constellation's own stored load of an `about:srcdoc` page.
        let mut loads_srcdoc_again = false;

        // A reload of the page shown for a crash (its button, or the embedder's) brings back the
        // page that crashed. What the crash page's own document says about it is not used.
        if load_data.reload_navigation &&
            let Some(before_crash) = self
                .pipelines
                .get(&source_id)
                .and_then(|pipeline| load_after_crash(&pipeline.load_data))
        {
            load_data = restored_after_crash(before_crash, &load_data);
            loads_srcdoc_again = load_data.url.as_str() == "about:srcdoc";
            // The window's popup flags are added below, as for every load.
            target_snapshot_params = TargetSnapshotParams::default();
        }

        // A reload of the answer to a form, asked for by the person or by a script, does not
        // send the form again either (issue #926).
        if load_data.reload_navigation &&
            load_data.crash.is_none() &&
            let Some(shown) = self.refresh_load_data(source_id) &&
            shown.crash.is_none() &&
            shown.is_unsafe_to_repeat()
        {
            load_data = shown;
            // Still a reload: the page's other entries stay with what takes its place.
            load_data.reload_navigation = true;
            load_data.turn_into_resubmission_notice();
        }

        // A reload of a `srcdoc` frame's page is made of the load that made it: the page that
        // asks has neither the text nor what says that the `srcdoc` attribute made it (issue
        // #1347). Nothing of what the asking process says about the load is used.
        if load_data.reload_navigation &&
            load_data.crash.is_none() &&
            let Some(shown) = self.refresh_load_data(source_id) &&
            shown.crash.is_none() &&
            shown.url.as_str() == "about:srcdoc"
        {
            load_data = shown;
            load_data.reload_navigation = true;
            loads_srcdoc_again = true;
        }

        load_data.inherited_upgrade_insecure_navigations_set = upgrade_insecure_navigations_set;
        // A load that the constellation kept has its answer already.
        if parent_pipeline_id.is_none() && load_data.site_above.is_none() {
            load_data.site_above = self.site_above_a_tab(&load_data, is_private);
        }

        #[cfg(feature = "devtools")]
        if let Some(ref chan) = self.devtools_sender {
            let state = NavigationState::Start(load_data.url.clone());
            let _ = chan.send(DevtoolsControlMsg::FromScript(
                ScriptToDevtoolsControlMsg::Navigate(browsing_context_id, state),
            ));
        }

        // The notice about a form is made here and nowhere else: also in a frame, it does not
        // go through the page around it (issue #926).
        match parent_pipeline_id.filter(|_| !load_data.shows_resubmission_notice()) {
            Some(parent_pipeline_id) => {
                // The page around the frame has no use for a copy of the form's bytes.
                load_data.form_post = None;
                // Find the script thread for the pipeline containing the iframe
                // and issue an iframe load through there.
                let (Some(source), Some(parent_pipeline)) = (
                    self.pipelines.get(&source_id),
                    self.pipelines.get(&parent_pipeline_id),
                ) else {
                    warn!("{}: Child loaded after closure", parent_pipeline_id);
                    return None;
                };
                let parent_loop = parent_pipeline.event_loop.clone();
                // As for a tab below: a page that the frame has left cannot take the frame back.
                // Its process may still be there, and send this late or after it was taken over.
                // Only the `srcdoc` attribute in the parent's page makes an `about:srcdoc` page.
                // So does a reload of such a page, whose load is the constellation's own.
                let never_asked_for = load_data.url.scheme() == "javascript" ||
                    (load_data.url.as_str() == "about:srcdoc" &&
                        load_data.js_eval_result.is_none() &&
                        !loads_srcdoc_again);
                let what = route_frame_load(
                    source.event_loop.id() == parent_loop.id(),
                    self.get_activity(source_id),
                    never_asked_for,
                );
                if what == FrameLoad::Drop {
                    // The page started to delay its parent's `load` event when it asked.
                    if never_asked_for {
                        self.send_message_to_pipeline(
                            source_id,
                            ScriptThreadMessage::StopDelayingLoadEventsMode(source_id),
                            "Dropped a load of a closed page",
                        );
                    }
                    return None;
                }
                // A reload loads the page that is shown again. If another is on its way into the
                // frame, the reload would take its place.
                if load_data.reload_navigation &&
                    self.webviews.get(&webview_id).is_some_and(|webview| {
                        webview
                            .pending_changes
                            .iter()
                            .any(|change| change.browsing_context_id == browsing_context_id)
                    })
                {
                    return None;
                }
                // A frame of another event loop asks for itself. The parent's event loop only
                // makes the number of the new page, and is told nothing of the load: it may be
                // the process of another site.
                let (load_data, frame_request) = if what == FrameLoad::AskParent {
                    self.last_frame_request += 1;
                    let request = self.last_frame_request;
                    parent_loop.expect_frame_load(browsing_context_id, request);
                    let _replaced = self.asked_frame_loads.insert(
                        browsing_context_id,
                        AskedFrameLoad {
                            request,
                            source_id,
                            load_data,
                            history_handling: history_handling.clone(),
                            overtaken: false,
                            #[cfg(feature = "multiprocess")]
                            redirected: None,
                        },
                    );
                    // The parent was still being asked for the number of the page that is to
                    // follow a redirect, and that answer is no longer taken (#1409).
                    #[cfg(feature = "multiprocess")]
                    if let Some((redirected_id, _)) = _replaced.and_then(|asked| asked.redirected) {
                        self.give_up_redirected_page(
                            webview_id,
                            browsing_context_id,
                            redirected_id,
                        );
                    }
                    // The parent's process sends this back in its answer, so it is a load that
                    // a content process may state (#1138).
                    let nothing = LoadData::new_for_no_page(
                        ServoUrl::parse("about:blank").expect("about:blank is a valid URL"),
                    );
                    (nothing, Some(request))
                } else {
                    (load_data, None)
                };
                // A body that the parent's event loop is sent keeps its writer. A frame that
                // asked for itself has its body kept here, and the empty load has none.
                let load_data = load_for_parent(load_data);
                match parent_loop.navigate_iframe(
                    parent_pipeline_id,
                    browsing_context_id,
                    load_data,
                    history_handling,
                    frame_request,
                ) {
                    Ok(true) => {},
                    Ok(false) => {
                        warn!("{parent_pipeline_id}: Too many bodies for iframes, the load fails");
                    },
                    Err(e) => self.handle_send_error(parent_pipeline_id, e),
                }

                None
            },
            None => {
                // A page's own load overrides a pending page only if the same page asked for
                // that one.
                if let Some(webview) = self.webviews.get(&webview_id) &&
                    webview.pending_changes.iter().any(|pending_change| {
                        pending_change.browsing_context_id == browsing_context_id &&
                            !asked_by.may_replace(pending_change.asked_by)
                    })
                {
                    // id that sent load msg is being changed already; abort
                    return None;
                }

                if !from_lost_page && self.get_activity(source_id) == DocumentActivity::Inactive {
                    // Disregard this load if the navigating pipeline is not actually
                    // active. This could be caused by a delayed navigation (eg. from
                    // a timer) or a race between multiple navigations (such as an
                    // onclick handler on an anchor element).
                    return None;
                }

                // Being here means either there are no pending changes, or none of the pending
                // changes would be overridden by changing the subframe associated with source_id.

                // A window that a sandboxed frame opened stays sandboxed, also when its page
                // does not ask for the load. (A frame's flags are taken by its parent's page.)
                load_data.creation_sandboxing_flag_set |= context_sandboxing_flags;
                target_snapshot_params.sandboxing_flags |= context_sandboxing_flags;

                // Create the new pipeline

                // The first address that the person gives a tab takes the place of the
                // `about:blank` that it began with (issue #1170). A page has said itself what its
                // navigation does: it replaces on the initial `about:blank`, and adds after one
                // that was written with `document.open()`.
                let first_address = asked_by == LoadAskedBy::Person &&
                    self.webviews
                        .get(&webview_id)
                        .is_some_and(|webview| webview.first_blank == Some(pipeline_id));
                let replace =
                    if history_handling == NavigationHistoryBehavior::Replace || first_address {
                        Some(NeedsToReload::No(pipeline_id))
                    } else {
                        None
                    };

                // The tab may have ties, or get some before the page is there, which is looked
                // at then. So the page gets an event loop that the tab's group does not know:
                // a page of the same site that the old page opens meanwhile must not share it.
                // A tab at what only frames made has no tie to any other.
                let cuts_ties = cuts_ties ||
                    (load_data.site_above.is_some() && self.has_ties(webview_id, opener));
                let cuts_ties = cuts_ties.then(|| TiesCut {
                    group: Default::default(),
                });
                // Report the navigation before creating the pipeline.
                if parent_pipeline_id.is_none() {
                    self.send_webdriver_load_status(webview_id, LoadStatus::Started);
                }

                let new_pipeline_id = PipelineId::new();
                self.note_scroll_restoration_of_reload(
                    webview_id,
                    browsing_context_id,
                    &load_data,
                    new_pipeline_id,
                );
                let history_state_id =
                    self.history_state_of_reload(browsing_context_id, &load_data);
                let history_state = history_state_id.and_then(|id| {
                    let flags = load_data.creation_sandboxing_flag_set |
                        target_snapshot_params.sandboxing_flags;
                    self.history_state_to_send(webview_id, flags, is_private, id)
                });
                self.new_pipeline(
                    new_pipeline_id,
                    browsing_context_id,
                    webview_id,
                    parent_pipeline_id,
                    opener.filter(|_| cuts_ties.is_none()),
                    viewport_details,
                    load_data,
                    is_private,
                    target_snapshot_params,
                    None,
                    cuts_ties.as_ref().map(|cut| &cut.group),
                    history_state,
                    None,
                );
                self.set_history_state_of_new_page(new_pipeline_id, history_state_id);

                // An address given while history loads the tab's page again ends that traversal:
                // the new page follows the one that is shown.
                let ended_pipelines = self.end_replaced_traversal(webview_id, browsing_context_id);

                if let Some(webview) = self.webviews.get_mut(&webview_id) {
                    let superseded_pending_changes =
                        webview.remove_pending_changes_for_browsing_context_id(browsing_context_id);
                    webview.add_pending_change(SessionHistoryChange {
                        webview_id,
                        browsing_context_id,
                        new_pipeline_id,
                        replace,
                        // `load_url` is always invoked on an existing browsing context.
                        new_browsing_context_info: None,
                        viewport_details,
                        history_distance: 0,
                        asked_by,
                        in_place_of_lost_page: false,
                        cuts_ties,
                    });
                    // Closed only now: with no change pending, a waiting screenshot would be
                    // taken of the old page.
                    for change in superseded_pending_changes {
                        self.close_pipeline(change.new_pipeline_id, DiscardBrowsingContext::No);
                    }
                    self.close_ended_pipelines(webview_id, ended_pipelines);
                } else {
                    warn!("Could not find WebView for URL load: ({webview_id:?})");
                }

                Some(new_pipeline_id)
            },
        }
    }

    /// Whether `destination`, asked for by the person, is of another site than the page
    /// `shown_id`: the one that the tab shows, or the one that a crash has just taken from it.
    fn leaves_site(
        &self,
        webview_id: WebViewId,
        shown_id: PipelineId,
        destination: &ServoUrl,
    ) -> bool {
        let judge = |url: &ServoUrl, load_data: &LoadData| {
            let shown_origin = match &load_data.load_origin {
                LoadOrigin::Script(origin) => Some(origin.immutable()),
                LoadOrigin::Constellation | LoadOrigin::WebDriver => None,
            };
            goes_to_another_site(url, shown_origin, destination)
        };
        match self.pipelines.get(&shown_id) {
            Some(shown) => judge(shown.url(), &shown.load_data),
            None => self
                .lost_page(webview_id, shown_id)
                .is_some_and(|(lost, _)| judge(&lost.url, &lost)),
        }
    }

    /// Whether a page of another tab may have a hold on this tab, or its page on another tab:
    /// a page opened it, or it shares its browsing context group, as it does with what it opened.
    fn has_ties(&self, webview_id: WebViewId, opener: Option<BrowsingContextId>) -> bool {
        opener.is_some() ||
            self.webviews
                .keys()
                .any(|other| *other != webview_id && self.tabs_share_group(webview_id, *other))
    }

    /// Whether the pages of two tabs may have handles to each other.
    fn tabs_share_group(&self, first: WebViewId, second: WebViewId) -> bool {
        match (
            self.browsing_context_group_for_webview_id(&first),
            self.browsing_context_group_for_webview_id(&second),
        ) {
            (Some(first), Some(second)) => Rc::ptr_eq(&first, &second),
            _ => false,
        }
    }

    /// The tab shows `new_pipeline_id`, a page of another site that the person asked for, and
    /// has no ties to cut. It stays in its group, which gets to know the page's event loop only
    /// now.
    fn keep_group(&mut self, webview_id: WebViewId, new_pipeline_id: PipelineId) {
        if let Some(group) = self.browsing_context_group_for_webview_id(&webview_id) &&
            let Some(pipeline) = self.pipelines.get(&new_pipeline_id)
        {
            group
                .borrow_mut()
                .add_event_loop(&pipeline.event_loop, &pipeline.load_data);
        }
    }

    /// The tab shows `new_pipeline_id`, a page of another site that the person asked for. End
    /// every tie between the tab and other tabs
    /// (<https://html.spec.whatwg.org/multipage/#browsing-context-group-switches-due-to-cross-origin-opener-policy>,
    /// which allows it for what the browser's own controls ask for).
    #[servo_tracing::instrument(skip_all)]
    fn cut_ties(&mut self, webview_id: WebViewId, new_pipeline_id: PipelineId, cut: TiesCut) {
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        let old_group = webview.set_browsing_context_group(cut.group);

        // The pages that the tab has left, and keeps for going back, were made with the ties.
        // End them; going back loads them again, in the new group and with no opener.
        let top_level = BrowsingContextId::from(webview_id);
        let left_pages: Vec<PipelineId> = self
            .browsing_contexts
            .get(&top_level)
            .map(|context| {
                context
                    .pipelines
                    .iter()
                    .copied()
                    .filter(|id| *id != new_pipeline_id)
                    .collect()
            })
            .unwrap_or_default();
        for pipeline_id in left_pages {
            let Some(load_data) = self.load_data_to_load_again(pipeline_id) else {
                continue;
            };
            if let Some(webview) = self.webviews.get_mut(&webview_id) {
                webview.session_history.replace_reloader(
                    NeedsToReload::No(pipeline_id),
                    NeedsToReload::Yes(pipeline_id, load_data),
                );
            }
            self.keep_state_of_let_go(webview_id, pipeline_id);
            self.close_pipeline(pipeline_id, DiscardBrowsingContext::No);
        }
        // Those pages, and the ones that were discarded before.
        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            webview
                .session_history
                .change_discarded_load_data(top_level, |load_data| {
                    // An empty page would be made in the event loop of the page that made it.
                    load_data.creator_pipeline_id = None;
                    // Nor is it of that page's origin any more: its new process holds no site,
                    // and would be refused whatever it asked for in that site's name.
                    if load_data.url.scheme() == "about" {
                        load_data.load_origin = LoadOrigin::Constellation;
                    }
                });
        }

        // Tell every other event loop of the old group that its handles to the tab are no use.
        let mut told = FxHashSet::default();
        for pipeline in self.pipelines.values() {
            if pipeline.webview_id == webview_id ||
                !self
                    .browsing_context_group_for_webview_id(&pipeline.webview_id)
                    .is_some_and(|group| Rc::ptr_eq(&group, &old_group)) ||
                !told.insert(pipeline.event_loop.id())
            {
                continue;
            }
            if let Err(error) = pipeline
                .event_loop
                .send(ScriptThreadMessage::SeverBrowsingContext(webview_id))
            {
                warn!("Could not tell an event loop that a tab has left it ({error}).");
            }
        }
    }

    /// `document.open()` was called on the document of `pipeline_id`, which stops a navigation
    /// of its browsing context (the HTML standard's "document open steps"): the page that was on
    /// its way would take the written document's place (issue #1946). What the person or the
    /// history asked for goes on, so that a page cannot hold on to its tab.
    fn handle_stop_navigation_for_document_open(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
    ) {
        let Some(frame) = self
            .pipelines
            .get(&pipeline_id)
            .map(|pipeline| pipeline.browsing_context_id)
        else {
            return;
        };
        // A page that the frame has left stops nothing.
        let Some(parent_pipeline_id) = self
            .browsing_contexts
            .get(&frame)
            .filter(|context| context.pipeline_id == pipeline_id)
            .map(|context| context.parent_pipeline_id)
        else {
            return;
        };

        // What the frame asked for and its parent has not answered yet.
        let asked = self
            .asked_frame_loads
            .get(&frame)
            .is_some_and(|asked| !asked.overtaken);
        // The question about a redirect of a load that no page asked for stays: its answer is
        // what goes on with that load (issue #941).
        #[cfg(feature = "multiprocess")]
        let asked = asked && {
            let redirected = self.asked_frame_loads[&frame]
                .redirected
                .as_ref()
                .map(|(pending, _)| *pending);
            !self.webviews.get(&webview_id).is_some_and(|webview| {
                webview.pending_changes.iter().any(|change| {
                    Some(change.new_pipeline_id) == redirected &&
                        !matches!(change.asked_by, LoadAskedBy::Page(_))
                })
            })
        };
        if asked {
            self.asked_frame_loads.remove(&frame);
        }

        let stopped: Vec<PipelineId> = self
            .webviews
            .get(&webview_id)
            .into_iter()
            .flat_map(|webview| &webview.pending_changes)
            .filter(|change| {
                change.browsing_context_id == frame &&
                    change.new_pipeline_id != pipeline_id &&
                    matches!(change.asked_by, LoadAskedBy::Page(_))
            })
            .map(|change| change.new_pipeline_id)
            .collect();
        for &new_pipeline_id in &stopped {
            // Before the `<iframe>` hears that the load has ended: it keeps holding back the
            // `load` of its page until the written document is there.
            if let Some(parent_pipeline_id) = parent_pipeline_id {
                let msg = ScriptThreadMessage::UpdatePipelineId(
                    parent_pipeline_id,
                    frame,
                    webview_id,
                    pipeline_id,
                    UpdatePipelineIdReason::StoppedByDocumentOpen(new_pipeline_id),
                );
                self.send_message_to_pipeline(
                    parent_pipeline_id,
                    msg,
                    "Load stopped by document.open()",
                );
            }
            self.handle_abort_load_url_msg(webview_id, new_pipeline_id);
        }
        if asked {
            self.settle_frame_if_no_load_is_coming(webview_id, frame);
        }

        // What waits for the embedder's answer is not made either: the answer finds nothing.
        if self
            .pending_approval_navigations
            .get(&pipeline_id)
            .is_some_and(|navigation| matches!(navigation.asked_by, LoadAskedBy::Page(_)))
        {
            self.pending_approval_navigations.remove(&pipeline_id);
            self.end_navigation_not_made(webview_id, pipeline_id);
        }
    }

    /// Ends the wait for a navigation of `pipeline_id` that needed approval and is not made.
    fn end_navigation_not_made(&mut self, webview_id: WebViewId, pipeline_id: PipelineId) {
        if self.is_top_level_pipeline_in_webview(webview_id, pipeline_id) {
            self.finish_webview_navigation_if_idle(webview_id, true /* aborted */);
        } else {
            // If the navigation is refused, and this concerns an iframe,
            // we need to take it out of it's "delaying-load-events-mode".
            // https://html.spec.whatwg.org/multipage/#delaying-load-events-mode
            self.send_message_to_pipeline(
                pipeline_id,
                ScriptThreadMessage::StopDelayingLoadEventsMode(pipeline_id),
                "Attempted to navigate after closure",
            );
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_abort_load_url_msg(&mut self, webview_id: WebViewId, new_pipeline_id: PipelineId) {
        let Some(mut change) = self
            .webviews
            .get_mut(&webview_id)
            .and_then(|webview| webview.remove_pending_change_for_pipeline(new_pipeline_id))
        else {
            return;
        };

        // The first page of a tab: keep what the tab was to be made with (issue #1508).
        if change.browsing_context_id == BrowsingContextId::from(webview_id) &&
            let Some(info) = change.new_browsing_context_info.take() &&
            let Some(webview) = self.webviews.get_mut(&webview_id)
        {
            webview.first_page_given_up = Some((info, change.viewport_details));
        }

        // The `<iframe>` around a frame waits for this page and hears nothing else of its end.
        // Told before the pipeline is closed, which is how the frame is found (issue #1388).
        let top_level = BrowsingContextId::from(webview_id);
        if change.browsing_context_id != top_level {
            self.handle_subframe_load_finished(new_pipeline_id, true, false);
        }

        self.close_pipeline(new_pipeline_id, DiscardBrowsingContext::No);

        let frame = change.browsing_context_id;
        if frame == top_level {
            if !self.webview_is_navigating(webview_id) {
                self.end_load_of_tab(webview_id);
            }
        } else {
            // Answered with 204 or 205: the `<iframe>` may wait for this page.
            self.settle_frame_if_no_load_is_coming(webview_id, frame);
        }

        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            webview.send_screenshot_readiness_requests_to_pipelines(
                &self.browsing_contexts,
                &self.pipelines,
            );
        };
    }

    /// A navigation of the tab is over and no other page has taken the place of the tab's page:
    /// an answer of 204 or 205 or a download (issue #1388), or a traversal that only moved
    /// frames (issue #1404). The embedder may take the tab to be loading, so it is told how far
    /// the load of the page that stays is. For WebDriver the navigation it waited for is over.
    fn end_load_of_tab(&mut self, webview_id: WebViewId) {
        self.send_webdriver_load_status(webview_id, LoadStatus::Stopped);
        // With no page shown, the tab has stopped.
        let load_status = self
            .browsing_contexts
            .get(&BrowsingContextId::from(webview_id))
            .and_then(|context| self.pipelines.get(&context.pipeline_id))
            .map_or(LoadStatus::Stopped, |pipeline| pipeline.load_status);
        self.set_embedder_load_status(webview_id, load_status);
    }

    fn is_top_level_pipeline_in_webview(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
    ) -> bool {
        self.browsing_contexts
            .get(&BrowsingContextId::from(webview_id))
            .is_some_and(|context| context.pipeline_id == pipeline_id)
    }

    /// The body of a tab's page has come. One that is put in after the load has ended does not
    /// start a load, and a page that is kept in the history says nothing of the tab.
    fn handle_top_level_head_parsed(&mut self, webview_id: WebViewId, pipeline_id: PipelineId) {
        // Stopping a page ends its parser, which puts a body in. That is not the page's own.
        if self.stopping.contains(&pipeline_id) {
            return;
        }
        match self.pipelines.get_mut(&pipeline_id) {
            Some(pipeline) if pipeline.load_status == LoadStatus::Started => {
                pipeline.load_status = LoadStatus::HeadParsed;
            },
            _ => return,
        }
        if self.is_top_level_pipeline_in_webview(webview_id, pipeline_id) {
            if self.is_crash_page(pipeline_id) {
                self.report_load_status_of_crash_page(
                    webview_id,
                    pipeline_id,
                    LoadStatus::HeadParsed,
                );
            } else {
                self.set_webview_load_status(webview_id, LoadStatus::HeadParsed);
            }
        }
    }

    #[expect(clippy::fn_params_excessive_bools)]
    #[servo_tracing::instrument(skip_all)]
    fn handle_load_finished_message(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        aborted: bool,
        initial_about_blank: bool,
        iframe_told: bool,
    ) {
        debug!("Load finished in {pipeline_id:?} aborted={aborted}");
        if let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) {
            pipeline.load_finished = true;
            // Only now is the page as long as the place that it was left at needs.
            if !aborted && let Some((x, y)) = pipeline.scroll_to_restore.take() {
                let _ = pipeline
                    .event_loop
                    .send(ScriptThreadMessage::RestoreScrollPosition(
                        pipeline_id,
                        x,
                        y,
                    ));
            }
            if !aborted {
                pipeline.completely_loaded = true;
                pipeline.load_status = LoadStatus::Complete;
            } else if pipeline.load_status != LoadStatus::Complete {
                pipeline.load_status = LoadStatus::Stopped;
            }
        }
        let is_top_level_pipeline = self.is_top_level_pipeline_in_webview(webview_id, pipeline_id);
        if is_top_level_pipeline {
            // A link ended this load, and the embedder has not said yet whether it may be
            // followed. Its answer leads to a new page or to the end of the navigation.
            if aborted && self.pending_approval_navigations.contains_key(&pipeline_id) {
                return;
            }
            if !aborted && self.is_crash_page(pipeline_id) {
                if !self.webview_is_navigating(webview_id) {
                    self.report_load_status_of_crash_page(
                        webview_id,
                        pipeline_id,
                        LoadStatus::Complete,
                    );
                }
                return;
            }
            self.finish_webview_navigation_if_idle(webview_id, aborted);
        } else if !iframe_told {
            self.handle_subframe_load_finished(pipeline_id, aborted, initial_about_blank);
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_navigated_to_fragment(
        &mut self,
        pipeline_id: PipelineId,
        new_url: ServoUrl,
        history_handling: NavigationHistoryBehavior,
        url_before: ServoUrl,
        entry_key: Option<HistoryEntryKey>,
    ) {
        if history_handling == NavigationHistoryBehavior::Replace {
            // The new entry has no state, as the document knows.
            return self.replace_current_entry(pipeline_id, None, new_url);
        }
        let ended = self.end_traversal_of_frames(pipeline_id);
        let (webview_id, old_state_id, old_key, old_url) =
            match self.pipelines.get_mut(&pipeline_id) {
                Some(pipeline) => {
                    let old_url =
                        address_before(pipeline.set_url(new_url.clone()), url_before, &new_url);
                    // The new entry has no state, as the document knows.
                    let old_state_id = pipeline.history_state_id.take();
                    let old_key = std::mem::replace(&mut pipeline.history_entry_key, entry_key);
                    (pipeline.webview_id, old_state_id, old_key, old_url)
                },
                None => {
                    return warn!("{}: Navigated to fragment after closure", pipeline_id);
                },
            };

        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return warn!("Ignoring navigation in non-existent WebView ({webview_id:?}).");
        };

        webview
            .kept_entry_scrolls
            .new_entry(pipeline_id, old_key, entry_key);

        let diff = SessionHistoryDiff::Hash {
            pipeline_reloader: NeedsToReload::No(pipeline_id),
            old_history_state_id: old_state_id,
            old_url: old_url.clone(),
            old_entry_key: old_key,
            new_history_state_id: None,
            new_url,
            new_entry_key: entry_key,
        };

        let (_, ahead) = webview.add_history_entry(diff);
        if ahead {
            self.put_back_when_shown_again(pipeline_id, old_state_id, old_key, old_url);
        }
        // A new entry may have cut the ones ahead.
        self.drop_oldest_entries(webview_id);
        self.prune_kept_history_states(webview_id);
        self.notify_history_changed(webview_id);
        if ended {
            self.continue_after_an_ended_traversal(webview_id);
        }
    }

    /// Step 4 of <https://html.spec.whatwg.org/multipage/#traverse-the-history-by-a-delta>
    ///
    /// This change appends a session history traversal to the session history traversal queue,
    /// which is stored as [`ConstellationWebView::history_traversal_request_queue`].
    ///
    /// See also: <https://html.spec.whatwg.org/multipage/#tn-session-history-traversal-queue>
    #[servo_tracing::instrument(skip_all)]
    fn handle_traverse_session_history_msg(
        &mut self,
        traversal_request: SessionHistoryTraversalRequest,
    ) {
        let webview_id = traversal_request.webview_id;
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            self.notify_embedder_of_completed_session_history_traversal_request(&traversal_request);
            return warn!("Ignoring history traversal in non-existent WebView ({webview_id:?}).");
        };

        // A page does not undo what the person asked for. What pages asked of the history and
        // still waits is dropped, and so is what they ask while the person's wish waits.
        match traversal_request.source {
            HistoryTraversalSource::Embedder => webview.drop_history_calls_of_pages(),
            HistoryTraversalSource::Script if webview.person_navigation_is_pending() => return,
            HistoryTraversalSource::Script => {},
        }
        webview
            .session_history_traversal_request_queue
            .push_back(traversal_request);
        // Report the traversal as a navigation before applying it: it may have to wait for a
        // previous traversal to finish, and nothing else reports its start.
        self.send_webdriver_load_status(webview_id, LoadStatus::Started);
        self.apply_queued_session_history_traversal_requests(webview_id);
    }

    /// Apply the given [`HistoryTraversalRequest`], triggering the session history navigation.
    /// Return the same [`HistoryTraversalRequest`] when it completes immediately, is ignored or
    /// is out of range, otherwise return `None` when it is still pending.
    fn apply_session_history_traversal_request(
        &mut self,
        traversal_request: SessionHistoryTraversalRequest,
    ) -> Option<SessionHistoryTraversalRequest> {
        let webview_id = traversal_request.webview_id;
        let delta = match traversal_request.direction {
            TraversalDirection::Forward(forward) => forward as isize,
            TraversalDirection::Back(back) => -(back as isize),
        };
        let Some(webview) = self.webviews.get(&webview_id) else {
            warn!("Ignoring history traversal in non-existent WebView ({webview_id:?}).");
            return Some(traversal_request);
        };
        if !webview.history_reaches(delta) {
            warn!("Cannot traverse that far in the history.");
            return Some(traversal_request);
        }
        // A page cannot cancel what the person asked for.
        let top_level = BrowsingContextId::from(webview_id);
        if traversal_request.source == HistoryTraversalSource::Script &&
            webview.pending_changes.iter().any(|change| {
                change.browsing_context_id == top_level && change.asked_by == LoadAskedBy::Person
            })
        {
            return Some(traversal_request);
        }
        if traversal_request.source == HistoryTraversalSource::Embedder &&
            let Some(context) = self.browsing_contexts.get(&top_level)
        {
            self.forget_reload_asked_for(context.pipeline_id);
        }

        // A traversal ends a pending load, which leaves the history on the entry of the document
        // that is shown. From there it goes to the entry that was asked for.
        let (mut distance, mut pipelines_to_close) =
            self.end_pending_load(webview_id, top_level, false, None);
        // So does a traversal that still waits for frames. Only the person's request is applied
        // while there is one, and a server that does not answer must not hold it up.
        let waiting_frame = self.webviews.get(&webview_id).and_then(|webview| {
            let ongoing = webview.ongoing_history_traversal_request.as_ref()?;
            webview
                .pending_changes
                .iter()
                .find(|change| {
                    ongoing
                        .pipelines_awaiting_activation
                        .contains(&change.new_pipeline_id)
                })
                .map(|change| change.browsing_context_id)
        });
        if let Some(frame) = waiting_frame {
            let (frame_distance, frame_pipelines) =
                self.end_pending_load(webview_id, frame, false, None);
            distance += frame_distance;
            pipelines_to_close.extend(frame_pipelines);
        }
        let distance_to_go = distance + delta;
        // Going back to the shown documents loads a page lost to a crash. The move from there
        // to another entry takes the place of that load.
        if distance_to_go != 0 &&
            let Some(webview) = self.webviews.get_mut(&webview_id)
        {
            pipelines_to_close.extend(
                webview
                    .remove_pending_changes_for_browsing_context_id(top_level)
                    .into_iter()
                    .map(|change| change.new_pipeline_id),
            );
        }
        let pipelines_awaiting_activation = if distance_to_go == 0 {
            Default::default()
        } else {
            self.move_in_history(webview_id, distance_to_go, None)
        };

        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            for change in &mut webview.pending_changes {
                if pipelines_awaiting_activation.contains(&change.new_pipeline_id) {
                    change.history_distance = distance_to_go;
                }
            }
        }

        self.notify_history_changed(webview_id);
        self.trim_history(webview_id);
        self.set_frame_tree_for_webview(webview_id);
        // Closed only now: with no change pending, a waiting screenshot would be taken of the
        // old page.
        self.close_ended_pipelines(webview_id, pipelines_to_close);

        // The traversal finishes immediately when we are traversing within the same document
        // or between already live pipelines. Note that the script event loop may still be
        // completing these navigations asynchronously.
        if pipelines_awaiting_activation.is_empty() {
            return Some(traversal_request);
        }

        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return Some(traversal_request);
        };
        webview.ongoing_history_traversal_request = Some(OngoingHistoryTraversalRequest {
            traversal_request,
            pipelines_awaiting_activation,
        });
        None
    }

    /// Move the history of a `WebView` by `delta` entries, which must be within it, and
    /// activate the documents of the entry arrived at. Returns the pipelines of those that have
    /// to be loaded again.
    fn move_in_history(
        &mut self,
        webview_id: WebViewId,
        delta: isize,
        moved_on: Option<PipelineId>,
    ) -> FxHashSet<PipelineId> {
        let mut browsing_context_changes = FxHashMap::<BrowsingContextId, NeedsToReload>::default();
        let mut pipeline_changes = FxHashMap::<
            PipelineId,
            (Option<HistoryStateId>, Option<HistoryEntryKey>, ServoUrl),
        >::default();
        let direction = if delta > 0 {
            TraversalDirection::Forward(delta.unsigned_abs())
        } else {
            TraversalDirection::Back(delta.unsigned_abs())
        };

        {
            let Some(webview) = self.webviews.get_mut(&webview_id) else {
                return Default::default();
            };

            match direction {
                TraversalDirection::Forward(forward) => {
                    let future_length = webview.session_history.future.len();
                    for diff in webview
                        .session_history
                        .future
                        .drain(future_length - forward..)
                        .rev()
                    {
                        match diff {
                            SessionHistoryDiff::BrowsingContext {
                                browsing_context_id,
                                ref new_reloader,
                                ..
                            } => {
                                browsing_context_changes
                                    .insert(browsing_context_id, new_reloader.clone());
                            },
                            SessionHistoryDiff::Pipeline {
                                ref pipeline_reloader,
                                new_history_state_id,
                                ref new_url,
                                new_entry_key,
                                ..
                            } |
                            SessionHistoryDiff::Hash {
                                ref pipeline_reloader,
                                new_history_state_id,
                                ref new_url,
                                new_entry_key,
                                ..
                            } => {
                                if let NeedsToReload::No(pipeline_id) = *pipeline_reloader {
                                    pipeline_changes.insert(
                                        pipeline_id,
                                        (new_history_state_id, new_entry_key, new_url.clone()),
                                    );
                                }
                            },
                        }
                        webview.session_history.past.push(diff);
                    }
                },
                TraversalDirection::Back(back) => {
                    let past_length = webview.session_history.past.len();
                    for diff in webview
                        .session_history
                        .past
                        .drain(past_length - back..)
                        .rev()
                    {
                        match diff {
                            SessionHistoryDiff::BrowsingContext {
                                browsing_context_id,
                                ref old_reloader,
                                ..
                            } => {
                                browsing_context_changes
                                    .insert(browsing_context_id, old_reloader.clone());
                            },
                            SessionHistoryDiff::Pipeline {
                                ref pipeline_reloader,
                                old_history_state_id,
                                ref old_url,
                                old_entry_key,
                                ..
                            } |
                            SessionHistoryDiff::Hash {
                                ref pipeline_reloader,
                                old_history_state_id,
                                ref old_url,
                                old_entry_key,
                                ..
                            } => {
                                if let NeedsToReload::No(pipeline_id) = *pipeline_reloader {
                                    pipeline_changes.insert(
                                        pipeline_id,
                                        (old_history_state_id, old_entry_key, old_url.clone()),
                                    );
                                }
                            },
                        }
                        webview.session_history.future.push(diff);
                    }
                },
            }

            // A page that is shown again may have frames that the history did not move.
            let top_level = BrowsingContextId::from(webview_id);
            if let Some(&NeedsToReload::No(page)) = browsing_context_changes.get(&top_level) &&
                webview.frames_left_ahead.remove(&page) &&
                let Some(page) = self.pipelines.get(&page)
            {
                for frame in &page.children {
                    if let Some(document) = webview.session_history.document_of(*frame) {
                        browsing_context_changes.entry(*frame).or_insert(document);
                    }
                }
            }
        }

        // A page lost to a crash, on which the tab still is, cannot move between its own entries:
        // it is loaded again, with the address of the entry arrived at.
        let top_level = BrowsingContextId::from(webview_id);
        if !browsing_context_changes.contains_key(&top_level) &&
            let Some(context) = self.browsing_contexts.get(&top_level) &&
            let Some((_, entry)) = self.lost_page(webview_id, context.pipeline_id)
        {
            browsing_context_changes.insert(top_level, entry);
        }

        let shows_the_tab_again = matches!(
            browsing_context_changes.get(&BrowsingContextId::from(webview_id)),
            Some(NeedsToReload::No(_))
        );

        // What history was still loading for a context that now goes elsewhere must not take
        // the place of what it is to show.
        let superseded: Vec<_> = match self.webviews.get_mut(&webview_id) {
            Some(webview) => webview
                .pending_changes
                .extract_if(.., |change| {
                    change.asked_by == LoadAskedBy::History &&
                        browsing_context_changes.contains_key(&change.browsing_context_id)
                })
                .map(|change| change.new_pipeline_id)
                .collect(),
            None => Vec::new(),
        };

        // The pages that are still alive go first, and then the ones that must load again. Such a
        // page may be a frame of a live one, and it is in its tab only if that one is shown when it
        // is made (docs/design/process-broker.md, check 42). The map has no order of its own.
        let (alive, to_load_again): (Vec<_>, Vec<_>) = browsing_context_changes
            .drain()
            .partition(|(_, reloader)| matches!(reloader, NeedsToReload::No(_)));
        let pipelines_awaiting_activation: FxHashSet<_> = alive
            .into_iter()
            .chain(to_load_again)
            .filter_map(|(browsing_context_id, mut pipeline_reloader)| {
                let mut history_state_id = None;
                if let NeedsToReload::Yes(pipeline_id, ref mut load_data) = pipeline_reloader {
                    // The entry arrived at may be another than the one the page was left on,
                    // also if this step passed over the page before. A page with no entries of
                    // its own has the one it was left on.
                    if let Some(webview) = self.webviews.get(&webview_id) {
                        if let Some((url, state_id)) =
                            webview.session_history.entry_of_discarded(pipeline_id)
                        {
                            history_state_id = state_id;
                            // A `srcdoc` page keeps the address that its text is parsed at.
                            if load_data.url.as_str() != "about:srcdoc" ||
                                !url.matches_about_srcdoc()
                            {
                                load_data.url = url.clone();
                            }
                        } else {
                            history_state_id = webview.kept_history_states.of_let_go(pipeline_id);
                        }
                    }
                }
                self.activate_history_entry_in_browsing_context(
                    browsing_context_id,
                    pipeline_reloader,
                    history_state_id,
                )
            })
            .collect();

        for (pipeline_id, (history_state_id, entry_key, url)) in pipeline_changes.drain() {
            if moved_on != Some(pipeline_id) {
                self.update_pipeline_history_state(pipeline_id, history_state_id, entry_key, url);
            } else if let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) {
                pipeline.move_to_entry(history_state_id, entry_key, url);
            }
        }
        if shows_the_tab_again {
            self.put_back_the_documents_shown(webview_id);
        }

        // Closed only now, as in `apply_session_history_traversal_request`.
        self.close_ended_pipelines(webview_id, superseded);

        pipelines_awaiting_activation
    }

    /// A new load is about to take the place of what is pending for `browsing_context_id`. If
    /// that is a document that history loads again, the traversal ends and the history moves back
    /// to the entry it was on before, so that the new document follows the ones shown there.
    /// Returns the pipelines of the ended loads, which the caller closes.
    ///
    /// A frame of the traversal that has already arrived is taken back with the others, because
    /// one place in the history covers all frames: it leaves the page from history and shows the
    /// earlier one again, loading it if it was not kept. The same goes for a frame whose document
    /// was still alive, and for an entry that the page pushed, which gets a second `popstate`.
    ///
    /// A new address for a frame does not end a traversal that also loads the tab's own page: a
    /// page cannot cancel the person's way back. Only the load of the frame is replaced then.
    fn end_replaced_traversal(
        &mut self,
        webview_id: WebViewId,
        browsing_context_id: BrowsingContextId,
    ) -> Vec<PipelineId> {
        let replaces_traversal = self.webviews.get(&webview_id).is_some_and(|webview| {
            let top_level = BrowsingContextId::from(webview_id);
            let is_loaded_again = |context: BrowsingContextId| {
                webview.pending_changes.iter().any(|change| {
                    change.browsing_context_id == context && change.history_distance != 0
                })
            };
            is_loaded_again(browsing_context_id) &&
                (browsing_context_id == top_level || !is_loaded_again(top_level))
        });
        if !replaces_traversal {
            return Default::default();
        }
        let (_, pipelines_to_close) =
            self.end_pending_load(webview_id, browsing_context_id, false, None);
        // What is queued behind the ended traversal follows the frame's new page. The caller
        // has yet to add the load of that page.
        if browsing_context_id != BrowsingContextId::from(webview_id) &&
            let Some(webview) = self.webviews.get_mut(&webview_id) &&
            !webview.session_history_traversal_request_queue.is_empty()
        {
            webview.traversals_wait_for_frame = Some(browsing_context_id);
        }
        self.notify_history_changed(webview_id);
        self.set_frame_tree_for_webview(webview_id);
        // The load of a frame says nothing of the tab, so nothing else ends the navigation
        // that WebDriver waits for (issue #2673). The tab's page replaces it with a load of
        // its own, which does.
        if browsing_context_id != BrowsingContextId::from(webview_id) {
            self.finish_webview_traversal_if_idle(webview_id);
        }
        pipelines_to_close
    }

    /// End the load of a browsing context that is still pending, if there is one, and move the
    /// history back to the entry of the documents that are shown. Returns how far it was from
    /// there, and the pipelines of the ended loads, which the caller closes. A tab whose first
    /// page has not come has no document to go back to, and is left alone.
    ///
    /// With `frames_too`, the pending loads of the frames that show a document in the page that
    /// the tab shows end with it.
    /// The document of `moved_on` is not sent the state of the entry arrived at.
    fn end_pending_load(
        &mut self,
        webview_id: WebViewId,
        browsing_context_id: BrowsingContextId,
        frames_too: bool,
        moved_on: Option<PipelineId>,
    ) -> (isize, Vec<PipelineId>) {
        let top_level = BrowsingContextId::from(webview_id);
        if !self.browsing_contexts.contains_key(&top_level) {
            return Default::default();
        }
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return Default::default();
        };
        let mut changes = webview.remove_pending_changes_that_can_end(browsing_context_id);
        if frames_too {
            // Only of frames that show a document: that one stays. A frame of a page that is
            // not shown goes on: the history has already moved past its load, so dropping it
            // would leave the frame on the document of another entry.
            let frames: Vec<_> = webview
                .pending_changes
                .iter()
                .map(|change| change.browsing_context_id)
                .filter(|id| {
                    self.browsing_contexts.contains_key(id) &&
                        is_in_shown_page(&self.pipelines, &self.browsing_contexts, *id)
                })
                .collect();
            for frame in frames {
                changes.extend(webview.remove_pending_changes_that_can_end(frame));
            }
        }
        let distance = changes
            .iter()
            .map(|change| change.history_distance)
            .find(|distance| *distance != 0)
            .unwrap_or(0);
        let mut pipelines_to_close: Vec<_> = changes
            .into_iter()
            .map(|change| change.new_pipeline_id)
            .collect();

        // A traversal that waited for one of them is over, with its frames.
        let ended_traversal = webview
            .ongoing_history_traversal_request
            .take_if(|ongoing| {
                pipelines_to_close
                    .iter()
                    .any(|id| ongoing.pipelines_awaiting_activation.contains(id))
            });
        if let Some(ongoing) = ended_traversal {
            for pipeline_id in ongoing.pipelines_awaiting_activation {
                if webview
                    .remove_pending_change_for_pipeline(pipeline_id)
                    .is_some()
                {
                    pipelines_to_close.push(pipeline_id);
                }
            }
            self.notify_embedder_of_completed_session_history_traversal_request(
                &ongoing.traversal_request,
            );
        }

        // Entries can go meanwhile, as those of a removed frame do: never move past the end.
        let way_back = self
            .webviews
            .get(&webview_id)
            .is_some_and(|webview| webview.history_reaches(-distance));
        if distance == 0 || !way_back {
            return (0, pipelines_to_close);
        }
        self.move_in_history(webview_id, -distance, moved_on);
        (distance, pipelines_to_close)
    }

    fn close_ended_pipelines(&mut self, webview_id: WebViewId, pipelines: Vec<PipelineId>) {
        if pipelines.is_empty() {
            return;
        }
        for pipeline_id in pipelines {
            self.close_pipeline(pipeline_id, DiscardBrowsingContext::No);
        }
        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            webview.send_screenshot_readiness_requests_to_pipelines(
                &self.browsing_contexts,
                &self.pipelines,
            );
        }
    }

    /// Finish any completed ongoing history traversal request from any active
    /// [`ConstellationWebView`] and trigger (and possibly finish) any other queued history
    /// traversals on that same `WebView` until there are no remaining completed ongoing history
    /// traversal requests.
    fn finish_completed_session_history_traversal_requests(&mut self) {
        self.stop_waiting_for_hidden_frames();
        while let Some(traversal_request) = self
            .webviews
            .values_mut()
            .find_map(|webview| webview.maybe_finish_ongoing_session_history_traversal_request())
        {
            let webview_id = traversal_request.webview_id;
            self.notify_embedder_of_completed_session_history_traversal_request(&traversal_request);

            // Apply any queued traversal first, so that a traversal started here is still
            // considered below.
            self.apply_queued_session_history_traversal_requests(webview_id);

            // 1. A traversal started above (implies a pipeline is created which has load)
            // 2. A document that is still loading will clear the outstanding status itself.
            // Otherwise do it manually.
            self.finish_webview_traversal_if_idle(webview_id);
        }

        let waited: Vec<_> = self
            .webviews
            .iter_mut()
            .filter_map(|(webview_id, webview)| {
                webview
                    .take_ended_wait_of_traversals(&self.browsing_contexts)
                    .then_some(*webview_id)
            })
            .collect();
        for webview_id in waited {
            self.apply_queued_session_history_traversal_requests(webview_id);
        }
    }

    /// The person asked for something newer than what still waits in the history of a tab: none
    /// of it is applied. The embedder is told that its traversals are over. Returns whether
    /// there was one.
    fn drop_queued_history_traversals(&mut self, webview_id: WebViewId) -> bool {
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return false;
        };
        webview.traversals_wait_for_frame = None;
        let dropped: Vec<_> = webview
            .session_history_traversal_request_queue
            .drain(..)
            .collect();
        for request in &dropped {
            self.notify_embedder_of_completed_session_history_traversal_request(request);
        }
        !dropped.is_empty()
    }

    /// A traversal waits only for documents of the page that the tab shows. A frame of a page
    /// that was left, or that the traversal leaves, still takes its document when that comes,
    /// but holds up nothing.
    fn stop_waiting_for_hidden_frames(&mut self) {
        for webview in self.webviews.values_mut() {
            let Some(ongoing) = &mut webview.ongoing_history_traversal_request else {
                continue;
            };
            for change in &mut webview.pending_changes {
                if ongoing
                    .pipelines_awaiting_activation
                    .contains(&change.new_pipeline_id) &&
                    !is_in_shown_page(
                        &self.pipelines,
                        &self.browsing_contexts,
                        change.browsing_context_id,
                    )
                {
                    ongoing
                        .pipelines_awaiting_activation
                        .remove(&change.new_pipeline_id);
                    change.history_distance = 0;
                }
            }
        }
    }

    /// Whether this webview will report the end of a navigation itself.
    /// See [`ConstellationWebView::is_navigating`].
    fn webview_is_navigating(&self, webview_id: WebViewId) -> bool {
        let Some(webview) = self.webviews.get(&webview_id) else {
            return false;
        };
        let top_level_pipeline = self
            .browsing_contexts
            .get(&BrowsingContextId::from(webview_id))
            .and_then(|context| self.pipelines.get(&context.pipeline_id));
        webview.is_navigating(top_level_pipeline)
    }

    /// Notify the embedder that the given [`HistoryTraversalRequest`] is complete, if it was
    /// triggered by the embedder.
    fn notify_embedder_of_completed_session_history_traversal_request(
        &self,
        traversal_request: &SessionHistoryTraversalRequest,
    ) {
        if traversal_request.source == HistoryTraversalSource::Embedder {
            self.constellation_to_embedder_proxy.send(
                ConstellationToEmbedderMsg::HistoryTraversalComplete(
                    traversal_request.webview_id,
                    traversal_request.id.clone(),
                ),
            );
        }
    }

    /// If the [`ConstellationWebView`] with the given [`WebViewId`] does not have any
    /// ongoing traversal history request, apply the next queued request, if one exists.
    fn apply_next_queued_session_history_traversal_request(
        &mut self,
        webview_id: WebViewId,
    ) -> Option<SessionHistoryTraversalRequest> {
        let webview = self.webviews.get_mut(&webview_id)?;
        let person_is_next = webview
            .session_history_traversal_request_queue
            .front()
            .is_some_and(|request| request.source == HistoryTraversalSource::Embedder);
        if webview.ongoing_history_traversal_request.is_some() && !person_is_next {
            return None;
        }

        let traversal_request = webview
            .session_history_traversal_request_queue
            .pop_front()?;
        self.apply_session_history_traversal_request(traversal_request)
    }

    /// If the [`ConstellationWebView`] with the given [`WebViewId`] does not have any ongoing
    /// traversal history request, apply the next queued request and potentially finish it
    /// until there is either an ongoing history request or no more queued requests.
    fn apply_queued_session_history_traversal_requests(&mut self, webview_id: WebViewId) {
        let mut completed_any = false;
        while let Some(traversal_request) =
            self.apply_next_queued_session_history_traversal_request(webview_id)
        {
            completed_any = true;
            self.notify_embedder_of_completed_session_history_traversal_request(&traversal_request);
        }
        if completed_any {
            self.finish_webview_traversal_if_idle(webview_id);
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#activate-history-entry>
    ///
    /// Activate the history entry indicated by the given [`NeedsToReload`]. Returns the
    /// [`PipelineId`] of the pipeline if the constellation is waiting for it to reload
    /// and `None` otherwise.
    #[servo_tracing::instrument(skip_all)]
    fn activate_history_entry_in_browsing_context(
        &mut self,
        browsing_context_id: BrowsingContextId,
        new_reloader: NeedsToReload,
        // For a page that must load again: the state of the entry arrived at.
        history_state_id: Option<HistoryStateId>,
    ) -> Option<PipelineId> {
        // A crash page that is still on its way would take the place of the entry gone to.
        let crash_pages = self
            .browsing_contexts
            .get(&browsing_context_id)
            .and_then(|context| self.webviews.get_mut(&context.webview_id))
            .map(|webview| webview.remove_pending_crash_pages(browsing_context_id))
            .unwrap_or_default();
        for change in crash_pages {
            self.close_pipeline(change.new_pipeline_id, DiscardBrowsingContext::No);
        }

        let new_pipeline_id = match new_reloader {
            NeedsToReload::No(pipeline_id) => pipeline_id,
            NeedsToReload::Yes(pipeline_id, mut load_data) => {
                debug!(
                    "{}: Reloading document {}",
                    browsing_context_id, pipeline_id,
                );

                // <https://html.spec.whatwg.org/multipage/#process-a-navigate-fetch>
                // Step 7. If entry's document state's reload pending is true, then set request's reload-navigation flag.
                // Step 8. Otherwise, if entry's document state's ever populated is true, then set request's history-navigation flag.
                load_data.history_navigation = true;
                load_data.reload_navigation = false;
                if let Some(asked) = self.asked_frame_loads.get_mut(&browsing_context_id) {
                    asked.overtaken = true;
                }

                let (
                    webview_id,
                    old_pipeline_id,
                    parent_pipeline_id,
                    viewport_details,
                    is_private,
                    target_snapshot_params,
                ) = match self.browsing_contexts.get(&browsing_context_id) {
                    Some(ctx) => (
                        ctx.webview_id,
                        ctx.pipeline_id,
                        ctx.parent_pipeline_id,
                        ctx.viewport_details,
                        ctx.is_private,
                        ctx.target_snapshot_params,
                    ),
                    None => {
                        warn!("No browsing context to traverse!");
                        return None;
                    },
                };
                // The document gets what the frame or window that holds it has now, as at a
                // first load, also in the choice of its event loop. The page shown for a crash
                // keeps the flags it was made with: they are its own, not the holder's.
                if load_data.crash.is_none() {
                    load_data.creation_sandboxing_flag_set =
                        target_snapshot_params.sandboxing_flags;
                }
                // Loading the answer to a form once more would send the form once more, and
                // nobody asked for that: the person is told, and decides (issue #926).
                if load_data.crash.is_none() && load_data.is_unsafe_to_repeat() {
                    load_data.turn_into_resubmission_notice();
                }
                let opener = match self.pipelines.get(&old_pipeline_id) {
                    Some(pipeline) => pipeline.opener,
                    None => None,
                };

                // Report the navigation before creating the pipeline.
                if parent_pipeline_id.is_none() {
                    self.send_webdriver_load_status(webview_id, LoadStatus::Started);
                }

                let new_pipeline_id = PipelineId::new();
                let flags = load_data.creation_sandboxing_flag_set |
                    target_snapshot_params.sandboxing_flags;
                let history_state = history_state_id
                    .and_then(|id| self.history_state_to_send(webview_id, flags, is_private, id));
                self.note_scroll_restoration_for(webview_id, pipeline_id, new_pipeline_id);
                self.new_pipeline(
                    new_pipeline_id,
                    browsing_context_id,
                    webview_id,
                    parent_pipeline_id,
                    opener,
                    viewport_details,
                    load_data.clone(),
                    is_private,
                    target_snapshot_params,
                    None,
                    None,
                    history_state,
                    None,
                );

                let webview = self
                    .webviews
                    .get_mut(&webview_id)
                    .expect("WebView for history traversal should always exist at this point");
                // The state stays kept for the old page: a load that is ended before the new
                // one arrives leaves the history naming the pipeline that was let go.
                if let Some(pipeline) = self.pipelines.get_mut(&new_pipeline_id) {
                    pipeline.scroll_to_restore =
                        webview.left_scroll_positions.get(&pipeline_id).copied();
                    pipeline.history_state_id = history_state_id;
                    pipeline.inherited_history_states =
                        webview.session_history.states_of(pipeline_id);
                    pipeline.inherited_history_states.extend(history_state_id);
                }
                webview.add_pending_change(SessionHistoryChange {
                    webview_id,
                    browsing_context_id,
                    new_pipeline_id,
                    replace: Some(NeedsToReload::Yes(pipeline_id, load_data)),
                    // Browsing context must exist at this point.
                    new_browsing_context_info: None,
                    viewport_details,
                    history_distance: 0,
                    asked_by: LoadAskedBy::History,
                    in_place_of_lost_page: false,
                    cuts_ties: None,
                });
                return Some(new_pipeline_id);
            },
        };

        // Coming back to the document that is shown, as from a traversal that had not arrived:
        // it was never left.
        if self
            .browsing_contexts
            .get(&browsing_context_id)
            .is_some_and(|context| context.pipeline_id == new_pipeline_id)
        {
            return None;
        }

        let (old_pipeline_id, parent_pipeline_id, webview_id) =
            match self.browsing_contexts.get_mut(&browsing_context_id) {
                Some(browsing_context) => {
                    let old_pipeline_id = browsing_context.pipeline_id;
                    browsing_context.update_current_entry(new_pipeline_id);
                    (
                        old_pipeline_id,
                        browsing_context.parent_pipeline_id,
                        browsing_context.webview_id,
                    )
                },
                None => {
                    warn!("{browsing_context_id}: Closed during traversal");
                    return None;
                },
            };

        // It is there as it was left, so there is nothing to put back.
        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            webview.left_scroll_positions.remove(&new_pipeline_id);
            webview.unrestored_scroll.remove(&new_pipeline_id);
        }

        self.unload_document(old_pipeline_id);

        // The first process hears that the page has its tab again before the page wakes up.
        self.tell_processes_what_the_tab_shows(webview_id);

        if let Some(new_pipeline) = self.pipelines.get_mut(&new_pipeline_id) {
            #[cfg(feature = "devtools")]
            if let Some(ref chan) = self.devtools_sender {
                let state = NavigationState::Start(new_pipeline.url().clone());
                let _ = chan.send(DevtoolsControlMsg::FromScript(
                    ScriptToDevtoolsControlMsg::Navigate(browsing_context_id, state),
                ));
                let page_info = DevtoolsPageInfo {
                    title: new_pipeline.title.clone(),
                    url: new_pipeline.url().clone(),
                    is_top_level_global: webview_id == browsing_context_id,
                    is_service_worker: false,
                };
                let state = NavigationState::Stop(new_pipeline.id, page_info);
                let _ = chan.send(DevtoolsControlMsg::FromScript(
                    ScriptToDevtoolsControlMsg::Navigate(browsing_context_id, state),
                ));
            }

            new_pipeline.set_has_active_document(true);

            // When navigating away from a Pipeline it is throttled, so if the WebView
            // is not hidden we must now unthrottle it.
            let webview_hidden = self
                .webviews
                .get(&webview_id)
                .is_none_or(|webview| webview.hidden());
            new_pipeline.send_throttle_messages(webview_hidden);

            self.notify_focus_state(new_pipeline_id);
        }

        self.update_activity(old_pipeline_id);
        self.update_activity(new_pipeline_id);

        // A frame can be on a page that was kept because a form was sent to it. The page that it
        // had until now is let go of all the same.
        self.let_go_of_frame_document(browsing_context_id, old_pipeline_id);

        if let Some(parent_pipeline_id) = parent_pipeline_id {
            let msg = ScriptThreadMessage::UpdatePipelineId(
                parent_pipeline_id,
                browsing_context_id,
                webview_id,
                new_pipeline_id,
                UpdatePipelineIdReason::Traversal,
            );
            self.send_message_to_pipeline(parent_pipeline_id, msg, "Child traversed after closure");
        }

        None
    }

    #[servo_tracing::instrument(skip_all)]
    fn update_pipeline_history_state(
        &mut self,
        pipeline_id: PipelineId,
        history_state_id: Option<HistoryStateId>,
        entry_key: Option<HistoryEntryKey>,
        url: ServoUrl,
    ) {
        if let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) &&
            !pipeline.move_to_entry(history_state_id, entry_key, url.clone())
        {
            return;
        }
        let state = history_state_id.and_then(|id| {
            let pipeline = self.pipelines.get(&pipeline_id)?;
            if !pipeline.inherited_history_states.contains(&id) {
                return None;
            }
            self.history_state_to_send(
                pipeline.webview_id,
                pipeline.sandboxing_flags,
                pipeline.event_loop.is_private(),
                id,
            )
        });
        let msg = ScriptThreadMessage::UpdateHistoryState(
            pipeline_id,
            history_state_id,
            entry_key,
            url,
            state,
        );
        self.send_message_to_pipeline(pipeline_id, msg, "History state updated after closure");
    }

    /// The history state of the entry shown in `browsing_context_id`, if `load_data` reloads
    /// it. The page shown for a crash carries the one of the page that crashed.
    fn history_state_of_reload(
        &self,
        browsing_context_id: BrowsingContextId,
        load_data: &LoadData,
    ) -> Option<HistoryStateId> {
        if !load_data.reload_navigation ||
            load_data.crash.is_some() ||
            load_data.shows_resubmission_notice()
        {
            return None;
        }
        let shown = self
            .browsing_contexts
            .get(&browsing_context_id)?
            .pipeline_id;
        self.pipelines.get(&shown)?.history_state_id
    }

    /// The new page `pipeline_id` is for an entry with the state `history_state_id`.
    fn set_history_state_of_new_page(
        &mut self,
        pipeline_id: PipelineId,
        history_state_id: Option<HistoryStateId>,
    ) {
        if let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) {
            pipeline.history_state_id = history_state_id;
            pipeline.inherited_history_states.extend(history_state_id);
        }
    }

    /// The history state of the page `pipeline_id` and the origin that stored it, to be kept
    /// through a crash of the page: no entry names it once the page is lost.
    fn history_state_to_keep_through_crash(
        &self,
        pipeline_id: PipelineId,
    ) -> Option<(HistoryStateId, ImmutableOrigin)> {
        let pipeline = self.pipelines.get(&pipeline_id)?;
        let id = pipeline.history_state_id?;
        let origin = self
            .webviews
            .get(&pipeline.webview_id)?
            .kept_history_states
            .origin_to_send(id, SandboxingFlagSet::empty())?;
        Some((id, origin.clone()))
    }

    /// The page `pipeline_id` stands for one that crashed, and keeps its history state.
    fn keep_history_state_of_lost_page(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        state: Option<(HistoryStateId, ImmutableOrigin)>,
    ) {
        let Some((id, origin)) = state else {
            return;
        };
        let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) else {
            return;
        };
        pipeline.history_state_id = Some(id);
        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            webview
                .kept_history_states
                .stored(id, pipeline.browsing_context_id, Some(origin));
        }
    }

    /// The history state `id`, for a page with the sandbox flags `flags` that may not read it
    /// itself. `None` if no such page is to have it.
    fn history_state_to_send(
        &self,
        webview_id: WebViewId,
        flags: SandboxingFlagSet,
        is_private: bool,
        id: HistoryStateId,
    ) -> Option<RestoredHistoryState> {
        let origin = self
            .webviews
            .get(&webview_id)?
            .kept_history_states
            .origin_to_send(id, flags)?
            .clone();
        let data = self.history_state_data(is_private, id)?;
        Some(RestoredHistoryState { id, data, origin })
    }

    /// The stored data of a history state.
    fn history_state_data(&self, is_private: bool, id: HistoryStateId) -> Option<Vec<u8>> {
        let resource_threads = if is_private {
            &self.private_resource_threads
        } else {
            &self.public_resource_threads
        };
        let (sender, receiver) = generic_channel::channel()?;
        generic_channel::GenericSend::send(
            resource_threads,
            CoreResourceMsg::GetHistoryState(id, sender),
        )
        .ok()?;
        receiver.recv().ok()?
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_joint_session_history_length(
        &self,
        webview_id: WebViewId,
        response_sender: GenericSender<u32>,
    ) {
        let length = self
            .webviews
            .get(&webview_id)
            .map(|webview| webview.session_history.history_length())
            .unwrap_or(1);
        let _ = response_sender.send(length as u32);
    }

    /// The document of `pipeline_id` says what to keep of one of its entries.
    fn handle_keep_entry_scroll(&mut self, pipeline_id: PipelineId, mut kept: KeptEntryScroll) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };
        let Some(webview) = self.webviews.get_mut(&pipeline.webview_id) else {
            return;
        };
        // No more is kept than the history has entries, whatever the process says.
        if let Some(entry_key) = kept.entry_key &&
            pipeline.history_entry_key != kept.entry_key &&
            !webview
                .session_history
                .entry_keys_of(pipeline_id)
                .contains(&entry_key)
        {
            return;
        }
        // Left before it was put back where the one before it was: the top that it says it is
        // at is not where the person left it.
        if webview.unrestored_scroll.contains(&pipeline_id) && kept.place == Some((0., 0.)) {
            kept.place = None;
        }
        webview.kept_entry_scrolls.keep(pipeline_id, kept);
    }

    /// The page `new_pipeline_id`, which is not made yet, is for the entry of `replaced` that
    /// the history is at: note whether that one restores its scroll position itself.
    fn note_scroll_restoration_for(
        &mut self,
        webview_id: WebViewId,
        replaced: PipelineId,
        new_pipeline_id: PipelineId,
    ) {
        let of_pipeline = self
            .pipelines
            .get(&replaced)
            .map(|pipeline| pipeline.history_entry_key);
        let manual = self.webviews.get(&webview_id).is_some_and(|webview| {
            let entry_key = webview
                .session_history
                .entry_key_of(replaced)
                .unwrap_or_else(|| webview.kept_entry_scrolls.left_on(replaced, of_pipeline));
            webview.kept_entry_scrolls.is_manual(replaced, entry_key)
        });
        self.new_page_with_manual_scroll = manual.then_some(new_pipeline_id);
    }

    /// [`Self::note_scroll_restoration_for`] the page that a reload makes.
    fn note_scroll_restoration_of_reload(
        &mut self,
        webview_id: WebViewId,
        browsing_context_id: BrowsingContextId,
        load_data: &LoadData,
        new_pipeline_id: PipelineId,
    ) {
        if !load_data.reload_navigation || load_data.crash.is_some() {
            return;
        }
        if let Some(shown) = self
            .browsing_contexts
            .get(&browsing_context_id)
            .map(|context| context.pipeline_id)
        {
            self.note_scroll_restoration_for(webview_id, shown, new_pipeline_id);
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_push_history_state_msg(
        &mut self,
        pipeline_id: PipelineId,
        history_state_id: HistoryStateId,
        url: ServoUrl,
        url_before: ServoUrl,
        entry_key: HistoryEntryKey,
    ) {
        if self.page_is_gone(pipeline_id) {
            self.delete_state_of_a_gone_page(history_state_id);
            return warn!(
                "{}: Push history state {} for closed page",
                pipeline_id, history_state_id,
            );
        }
        let ended = self.end_traversal_of_frames(pipeline_id);
        // After it: ending a traversal can close pages, and so prune what is kept of states
        // that no entry names.
        self.note_history_state(pipeline_id, history_state_id);
        let (webview_id, old_state_id, old_key, old_url) =
            match self.pipelines.get_mut(&pipeline_id) {
                Some(pipeline) => {
                    let old_history_state_id = pipeline.history_state_id;
                    let old_url = address_before(pipeline.set_url(url.clone()), url_before, &url);
                    pipeline.history_state_id = Some(history_state_id);
                    let old_key = pipeline.history_entry_key.replace(entry_key);
                    (pipeline.webview_id, old_history_state_id, old_key, old_url)
                },
                None => {
                    return warn!(
                        "{}: Push history state {} for closed pipeline",
                        pipeline_id, history_state_id,
                    );
                },
            };

        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return warn!("Ignoring history change in non-existent WebView ({webview_id:?}).");
        };

        webview
            .kept_entry_scrolls
            .new_entry(pipeline_id, old_key, Some(entry_key));

        let diff = SessionHistoryDiff::Pipeline {
            pipeline_reloader: NeedsToReload::No(pipeline_id),
            new_history_state_id: Some(history_state_id),
            new_url: url,
            new_entry_key: Some(entry_key),
            old_history_state_id: old_state_id,
            old_url: old_url.clone(),
            old_entry_key: old_key,
        };
        let (_, ahead) = webview.add_history_entry(diff);
        if ahead {
            self.put_back_when_shown_again(pipeline_id, old_state_id, old_key, old_url);
        }
        // A new entry may have cut the ones ahead.
        self.drop_oldest_entries(webview_id);
        self.prune_kept_history_states(webview_id);
        self.notify_history_changed(webview_id);
        if ended {
            self.continue_after_an_ended_traversal(webview_id);
        }
    }

    /// The history is before the entry that `pipeline_id` has just added, so its document
    /// belongs to the state it had before. It is not told now: a page that adds an entry from
    /// `popstate` or `hashchange` would be told again and again. It is told when the history
    /// comes to its page again.
    fn put_back_when_shown_again(
        &mut self,
        pipeline_id: PipelineId,
        history_state_id: Option<HistoryStateId>,
        entry_key: Option<HistoryEntryKey>,
        url: ServoUrl,
    ) {
        let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) else {
            return;
        };
        pipeline.history_state_id = history_state_id;
        pipeline.history_entry_key = entry_key;
        pipeline.set_url(url);
        if let Some(webview) = self.webviews.get_mut(&pipeline.webview_id) {
            webview.not_put_back.insert(pipeline_id);
        }
    }

    /// Tell the documents of the page shown that were not put back yet where they are.
    fn put_back_the_documents_shown(&mut self, webview_id: WebViewId) {
        let shown: Vec<_> = self
            .fully_active_descendant_browsing_contexts_iter(BrowsingContextId::from(webview_id))
            .map(|context| context.pipeline_id)
            .collect();
        for pipeline_id in shown {
            let waits = self
                .webviews
                .get_mut(&webview_id)
                .is_some_and(|webview| webview.not_put_back.remove(&pipeline_id));
            if waits && let Some(pipeline) = self.pipelines.get(&pipeline_id) {
                let (history_state_id, entry_key, url) = (
                    pipeline.history_state_id,
                    pipeline.history_entry_key,
                    pipeline.url().clone(),
                );
                self.update_pipeline_history_state(pipeline_id, history_state_id, entry_key, url);
            }
        }
    }

    /// An entry that a page added has ended a traversal: what waits behind it is applied now.
    fn continue_after_an_ended_traversal(&mut self, webview_id: WebViewId) {
        self.apply_queued_session_history_traversal_requests(webview_id);
        self.finish_webview_traversal_if_idle(webview_id);
    }

    /// The document of `pipeline_id` added an entry to the history while history loads only
    /// frames again, from before the documents shown. That ends the traversal, as a new address
    /// for one of the frames does, and the history moves back to the entry of these documents.
    /// Returns whether it ended one. The document of `pipeline_id` has moved on already, so it
    /// is not sent the state of that entry.
    fn end_traversal_of_frames(&mut self, pipeline_id: PipelineId) -> bool {
        let Some(webview_id) = self
            .pipelines
            .get(&pipeline_id)
            .map(|pipeline| pipeline.webview_id)
        else {
            return false;
        };
        let top_level = BrowsingContextId::from(webview_id);
        let Some(webview) = self.webviews.get(&webview_id) else {
            return false;
        };
        let loads_the_tab = webview
            .pending_changes
            .iter()
            .any(|change| change.browsing_context_id == top_level && change.history_distance != 0);
        let Some(frame) = webview
            .pending_changes
            .iter()
            .find(|change| change.history_distance < 0)
            .map(|change| change.browsing_context_id)
        else {
            return false;
        };
        if loads_the_tab {
            return false;
        }
        let (_, pipelines_to_close) =
            self.end_pending_load(webview_id, frame, false, Some(pipeline_id));
        self.set_frame_tree_for_webview(webview_id);
        self.close_ended_pipelines(webview_id, pipelines_to_close);
        true
    }

    /// The person asked for something newer than a Reload of the page of `pipeline_id`: what the
    /// page sends for that Reload, or has already sent, counts as the page's own.
    fn forget_reload_asked_for(&mut self, pipeline_id: PipelineId) {
        self.reloads_asked_for.remove(&pipeline_id);
        if let Some(navigation) = self.pending_approval_navigations.get_mut(&pipeline_id) &&
            navigation.asked_by == LoadAskedBy::Person
        {
            // Kept, so that the embedder's answer still finds it. It replaces nothing.
            navigation.asked_by = LoadAskedBy::Page(None);
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_replace_history_state_msg(
        &mut self,
        pipeline_id: PipelineId,
        history_state_id: HistoryStateId,
        url: ServoUrl,
    ) {
        if self.page_is_gone(pipeline_id) {
            self.delete_state_of_a_gone_page(history_state_id);
            return warn!("{}: Replaced an entry of a closed page", pipeline_id);
        }
        self.note_history_state(pipeline_id, history_state_id);
        if !self.replace_entry_left(pipeline_id, history_state_id, &url) {
            self.replace_current_entry(pipeline_id, Some(history_state_id), url);
        }
    }

    /// Whether no tab or frame shows the document of `pipeline_id` or will show it again. It
    /// may still run its last handlers: those of a tab run after its web view is gone.
    fn page_is_gone(&self, pipeline_id: PipelineId) -> bool {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return true;
        };
        let Some(webview) = self.webviews.get(&pipeline.webview_id) else {
            return true;
        };
        // A page that is still loading may have no browsing context yet.
        !self
            .browsing_contexts
            .contains_key(&pipeline.browsing_context_id) &&
            !webview
                .pending_changes
                .iter()
                .any(|change| change.new_pipeline_id == pipeline_id)
    }

    /// The history can have left an entry before its document heard of it: a `replaceState`
    /// that names the state of another of the document's entries is for that one. Its state is
    /// stored by now, so only its address changes here. Returns whether this was such a one.
    fn replace_entry_left(
        &mut self,
        pipeline_id: PipelineId,
        history_state_id: HistoryStateId,
        url: &ServoUrl,
    ) -> bool {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return false;
        };
        if pipeline.history_state_id == Some(history_state_id) {
            return false;
        }
        let webview_id = pipeline.webview_id;
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return false;
        };
        // A document that is held is on the entry that it added: `replace_current_entry`.
        if webview.not_put_back.contains(&pipeline_id) ||
            !webview
                .session_history
                .states_of(pipeline_id)
                .contains(&history_state_id)
        {
            return false;
        }
        webview
            .session_history
            .set_address_of_state(pipeline_id, history_state_id, url);
        self.notify_history_changed(webview_id);
        true
    }

    /// Note the origin of the document that stores the state `id`: only a document of that
    /// origin is sent it.
    fn note_history_state(&mut self, pipeline_id: PipelineId, id: HistoryStateId) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };
        let origin = origin_to_keep(
            pipeline.sandboxing_flags,
            pipeline
                .document_origin_details
                .as_ref()
                .map(|(origin, _)| origin.immutable()),
        );
        if let Some(webview) = self.webviews.get_mut(&pipeline.webview_id) {
            webview
                .kept_history_states
                .stored(id, pipeline.browsing_context_id, origin);
        }
    }

    /// Drop what is kept of history states that nothing can lead to any more.
    fn prune_kept_history_states(&mut self, webview_id: WebViewId) {
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        let pages = self
            .browsing_contexts
            .values()
            .filter(|context| context.webview_id == webview_id)
            .flat_map(|context| context.pipelines.iter().copied())
            .chain(
                webview
                    .pending_changes
                    .iter()
                    .map(|change| change.new_pipeline_id),
            );
        let mut shown: Vec<_> = pages
            .filter_map(|id| self.pipelines.get(&id)?.history_state_id)
            .collect();
        // A page lost to a crash, on which the tab still is, has no pipeline to show it.
        let lost = webview.lost_page.as_ref().filter(|lost| {
            self.browsing_contexts
                .get(&BrowsingContextId::from(webview_id))
                .is_some_and(|context| context.pipeline_id == lost.pipeline_id)
        });
        shown.extend(lost.and_then(|lost| lost.history_state.as_ref().map(|(id, _)| *id)));
        let gone = webview
            .kept_history_states
            .retain(&webview.session_history, shown);
        // The reply of a page that is closed already still counts: its entry names it.
        let (named, _) = webview.session_history.names();
        let is_there = |pipeline_id: &PipelineId| {
            named.contains(pipeline_id) || self.pipelines.contains_key(pipeline_id)
        };
        webview
            .left_scroll_positions
            .retain(|pipeline_id, _| is_there(pipeline_id));
        webview.unrestored_scroll.retain(is_there);
        let history = &webview.session_history;
        webview.kept_entry_scrolls.retain(|page| {
            is_there(&page).then(|| {
                let mut keys = history.entry_keys_of(page);
                keys.extend(
                    self.pipelines
                        .get(&page)
                        .and_then(|pipeline| pipeline.history_entry_key),
                );
                keys
            })
        });
        let is_private = webview.is_private;
        self.delete_history_states(is_private, gone);
    }

    /// Delete the stored data of history states that nothing can lead to any more.
    fn delete_history_states(&self, is_private: bool, states: Vec<HistoryStateId>) {
        if states.is_empty() {
            return;
        }
        let resource_threads = if is_private {
            &self.private_resource_threads
        } else {
            &self.public_resource_threads
        };
        if let Err(error) = generic_channel::GenericSend::send(
            resource_threads,
            CoreResourceMsg::RemoveHistoryStates(states),
        ) {
            warn!("Could not delete history states: {error}");
        }
    }

    /// The page that stored the state `id` was gone when the constellation heard of it. If no
    /// web view knows the state, from an earlier entry of that page, nothing leads to it.
    fn delete_state_of_a_gone_page(&self, id: HistoryStateId) {
        if self
            .webviews
            .values()
            .any(|webview| webview.kept_history_states.has(id))
        {
            return;
        }
        self.delete_history_states(false, vec![id]);
        self.delete_history_states(true, vec![id]);
    }

    /// The document of `pipeline_id` replaced the entry it is on, by `replaceState` or by a
    /// navigation to a fragment.
    fn replace_current_entry(
        &mut self,
        pipeline_id: PipelineId,
        history_state_id: Option<HistoryStateId>,
        url: ServoUrl,
    ) {
        let webview_id = match self.pipelines.get_mut(&pipeline_id) {
            Some(pipeline) => {
                // A document that added an entry while the history waited before it is held
                // at the state it had before. What it replaces now is the added entry.
                let held = self
                    .webviews
                    .get(&pipeline.webview_id)
                    .is_some_and(|webview| webview.not_put_back.contains(&pipeline_id));
                if !held {
                    pipeline.set_url(url.clone());
                    pipeline.history_state_id = history_state_id;
                }
                pipeline.webview_id
            },
            None => {
                return warn!("{}: Replaced an entry after closure", pipeline_id);
            },
        };

        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return warn!("Ignoring history change in non-existent WebView ({webview_id:?}).");
        };

        webview.replace_history_entry(pipeline_id, history_state_id, url);
        self.prune_kept_history_states(webview_id);
        self.notify_history_changed(webview_id);
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_reload_msg(&mut self, webview_id: WebViewId) {
        let browsing_context_id = BrowsingContextId::from(webview_id);
        let pipeline_id = match self.browsing_contexts.get(&browsing_context_id) {
            Some(browsing_context) => browsing_context.pipeline_id,
            None => {
                return warn!("{}: Got reload event after closure", browsing_context_id);
            },
        };

        // What is pending ends, and the page that is shown is loaded again. What waits in the
        // history does not follow the reload, which reports the end of the navigation itself.
        self.drop_queued_history_traversals(webview_id);
        let (_, pipelines_to_close) =
            self.end_pending_load(webview_id, BrowsingContextId::from(webview_id), false, None);
        if !pipelines_to_close.is_empty() {
            self.notify_history_changed(webview_id);
            self.set_frame_tree_for_webview(webview_id);
            self.close_ended_pipelines(webview_id, pipelines_to_close);
        }
        // A page lost to a crash cannot be told to load again.
        if let Some((load_data, entry)) = self.lost_page(webview_id, pipeline_id) {
            return self.load_lost_page_again(webview_id, load_data, entry);
        }
        self.reloads_asked_for.insert(pipeline_id);

        self.set_webview_load_status(webview_id, LoadStatus::Started);
        if !self.send_message_to_pipeline(
            pipeline_id,
            ScriptThreadMessage::Reload(pipeline_id),
            "Got reload event after closure",
        ) {
            self.set_webview_load_status(webview_id, LoadStatus::Stopped);
        }
    }

    /// What loads the page of `pipeline_id` again once it is gone, on every way back to it:
    /// after a crash, and when the history did not keep it. See [`LoadData::for_loading_again`].
    fn load_data_to_load_again(&self, pipeline_id: PipelineId) -> Option<LoadData> {
        self.refresh_load_data(pipeline_id)
            .map(LoadData::for_loading_again)
    }

    /// What loads `pipeline_id` again, and what stands for it in the history, if it is the page
    /// of the web view that a crash took.
    fn lost_page(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
    ) -> Option<(LoadData, NeedsToReload)> {
        let lost = self.webviews.get(&webview_id)?.lost_page.as_ref()?;
        // Where the page shown for a crash was lost too, the page itself is asked for.
        (lost.pipeline_id == pipeline_id).then(|| {
            let load_data = LoadData {
                crash: None,
                ..lost
                    .load_data
                    .before_crash
                    .as_deref()
                    .unwrap_or(&lost.load_data)
                    .clone()
            };
            (load_data, lost.entry.clone())
        })
    }

    /// Reload, asked for while the page that is lost to a crash is still the current one.
    fn load_lost_page_again(
        &mut self,
        webview_id: WebViewId,
        load_data: LoadData,
        entry: NeedsToReload,
    ) {
        let mut load_data = load_data.for_reload_after_crash();
        let browsing_context_id = BrowsingContextId::from(webview_id);
        let Some(browsing_context) = self.browsing_contexts.get(&browsing_context_id) else {
            return warn!("{browsing_context_id}: Reload of a lost page after closure");
        };
        let viewport_details = browsing_context.viewport_details;
        let is_private = browsing_context.is_private;
        // The document gets what its window has now, as on a traversal: a window that a
        // sandboxed frame opened stays sandboxed.
        let target_snapshot_params = browsing_context.target_snapshot_params;
        load_data.creation_sandboxing_flag_set = target_snapshot_params.sandboxing_flags;
        // The notice about a form is not the site's page: it keeps its own limits (issue #926).
        if load_data.shows_resubmission_notice() {
            load_data.turn_into_resubmission_notice();
        }

        let new_pipeline_id = PipelineId::new();
        let state = self
            .webviews
            .get(&webview_id)
            .and_then(|webview| webview.lost_page.as_ref())
            .and_then(|lost| lost.history_state.clone())
            .filter(|_| !load_data.shows_resubmission_notice());
        // Kept before it is sent: nothing may have kept it since the crash.
        self.keep_history_state_of_lost_page(webview_id, new_pipeline_id, state.clone());
        let history_state = state.as_ref().and_then(|(id, _)| {
            let flags =
                load_data.creation_sandboxing_flag_set | target_snapshot_params.sandboxing_flags;
            self.history_state_to_send(webview_id, flags, is_private, *id)
        });
        self.set_webview_load_status(webview_id, LoadStatus::Started);
        self.new_pipeline(
            new_pipeline_id,
            browsing_context_id,
            webview_id,
            None,
            None,
            viewport_details,
            load_data,
            is_private,
            target_snapshot_params,
            None,
            None,
            history_state,
            None,
        );
        self.keep_history_state_of_lost_page(webview_id, new_pipeline_id, state);
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return warn!("Reload of a lost page in unknown WebView: {webview_id:?}");
        };
        let superseded =
            webview.remove_pending_changes_for_browsing_context_id(browsing_context_id);
        webview.add_pending_change(SessionHistoryChange {
            webview_id,
            browsing_context_id,
            new_pipeline_id,
            replace: Some(entry),
            new_browsing_context_info: None,
            viewport_details,
            history_distance: 0,
            asked_by: LoadAskedBy::Person,
            in_place_of_lost_page: false,
            cuts_ties: None,
        });
        for change in superseded {
            self.close_pipeline(change.new_pipeline_id, DiscardBrowsingContext::No);
        }
    }

    /// The person asked to stop what the tab is loading: a page that has not come yet ends, and
    /// the page that is shown, with its frames, stops loading.
    /// <https://html.spec.whatwg.org/multipage/#nav-stop>
    #[servo_tracing::instrument(skip_all)]
    fn handle_stop_message(&mut self, webview_id: WebViewId) {
        // `WebView::stop` has said so to the embedder already. Without this the start of the
        // next document could be taken for one that the embedder knows of.
        self.set_webview_load_status(webview_id, LoadStatus::Stopped);

        let top_level = BrowsingContextId::from(webview_id);
        let Some(pipeline_id) = self
            .browsing_contexts
            .get(&top_level)
            .map(|context| context.pipeline_id)
        else {
            // The first page of the tab has not come: there is no document to stay on, so the
            // tab gets the empty one.
            let is_pending = self
                .webviews
                .get(&webview_id)
                .is_some_and(|webview| !webview.pending_changes.is_empty());
            if is_pending && let Ok(blank) = ServoUrl::parse("about:blank") {
                self.replace_first_page(webview_id, LoadData::new_for_new_unrelated_webview(blank));
            }
            return;
        };

        // What waits for the embedder's answer, or for a page told to reload, is not loaded.
        self.forget_reload_asked_for(pipeline_id);
        let pipelines = &self.pipelines;
        self.pending_approval_navigations.retain(|source, _| {
            pipelines
                .get(source)
                .is_none_or(|pipeline| pipeline.webview_id != webview_id)
        });

        // Nor is what a frame asked for and its parent has not answered yet.
        let asked: Vec<BrowsingContextId> = self
            .asked_frame_loads
            .keys()
            .filter(|id| {
                self.browsing_contexts
                    .get(id)
                    .is_some_and(|context| context.webview_id == webview_id)
            })
            .copied()
            .collect();
        for frame in asked {
            self.asked_frame_loads.remove(&frame);
            self.settle_frame(frame, UpdatePipelineIdReason::NotLoaded);
        }

        // A parent that has answered waits for its page until it is told otherwise.
        let loading: Vec<BrowsingContextId> = self
            .webviews
            .get(&webview_id)
            .into_iter()
            .flat_map(|webview| &webview.pending_changes)
            .map(|change| change.browsing_context_id)
            .filter(|id| *id != top_level)
            .collect();

        // A traversal that waits for the one that is ended here would go on after it.
        self.drop_queued_history_traversals(webview_id);

        let (_, pipelines_to_close) =
            self.end_pending_load(webview_id, BrowsingContextId::from(webview_id), true, None);
        if !pipelines_to_close.is_empty() {
            self.notify_history_changed(webview_id);
            self.set_frame_tree_for_webview(webview_id);
            self.close_ended_pipelines(webview_id, pipelines_to_close);
        }
        for frame in loading {
            self.settle_frame(frame, UpdatePipelineIdReason::NotLoaded);
        }

        if self.send_message_to_pipeline(
            pipeline_id,
            ScriptThreadMessage::Stop(pipeline_id),
            "Got stop event after closure",
        ) {
            self.stopping.insert(pipeline_id);
        }

        // A page does not reach a frame of another origin, so each frame is told as well.
        let frames: Vec<PipelineId> = self
            .fully_active_browsing_contexts_iter(webview_id)
            .map(|context| context.pipeline_id)
            .filter(|frame| *frame != pipeline_id)
            .collect();
        for frame in frames {
            if self.send_message_to_pipeline(
                frame,
                ScriptThreadMessage::Stop(frame),
                "Got stop event for a frame after closure",
            ) {
                self.stopping.insert(frame);
            }
        }
    }

    /// Tells the embedder of each `WebView` whose pending top-level page changed.
    fn report_pending_loads(&mut self) {
        for (webview_id, webview) in &mut self.webviews {
            let top_level = BrowsingContextId::from(*webview_id);
            let url = webview
                .pending_changes
                .iter()
                .rev()
                .find(|change| change.browsing_context_id == top_level)
                .and_then(|change| self.pipelines.get(&change.new_pipeline_id))
                .map(|pipeline| pipeline.url().clone());
            if url != webview.reported_pending_load {
                webview.reported_pending_load.clone_from(&url);
                self.constellation_to_embedder_proxy.send(
                    ConstellationToEmbedderMsg::PendingLoadChanged(*webview_id, url),
                );
            }
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#window-post-message-steps>
    #[servo_tracing::instrument(skip_all)]
    fn handle_post_message_msg(
        &mut self,
        browsing_context_id: BrowsingContextId,
        source_pipeline: PipelineId,
        origin: Option<ImmutableOrigin>,
        source_origin: ImmutableOrigin,
        data: StructuredSerializedData,
    ) {
        let pipeline_id = match self.browsing_contexts.get(&browsing_context_id) {
            None => {
                return warn!(
                    "{}: PostMessage to closed browsing context",
                    browsing_context_id
                );
            },
            Some(browsing_context) => browsing_context.pipeline_id,
        };
        let source_webview = match self.pipelines.get(&source_pipeline) {
            Some(pipeline) => pipeline.webview_id,
            None => return warn!("{}: PostMessage from closed pipeline", source_pipeline),
        };
        // A message that was sent with a handle from before the person sent the tab to another
        // site may still be on its way.
        if !self
            .browsing_contexts
            .get(&browsing_context_id)
            .is_some_and(|target| self.tabs_share_group(source_webview, target.webview_id))
        {
            return warn!("{source_pipeline}: PostMessage to another browsing context group");
        }

        let browsing_context_for_pipeline = |pipeline_id| {
            self.pipelines
                .get(&pipeline_id)
                .and_then(|pipeline| self.browsing_contexts.get(&pipeline.browsing_context_id))
        };
        let mut maybe_browsing_context = browsing_context_for_pipeline(source_pipeline);
        if maybe_browsing_context.is_none() {
            return warn!("{source_pipeline}: PostMessage from pipeline with closed parent");
        }

        // Step 8.3: Let source be the WindowProxy object corresponding to
        // incumbentSettings's global object (a Window object).
        // Note: done here to prevent a round-trip to the constellation later,
        // and to prevent panic as part of that round-trip
        // in the case that the source would already have been closed.
        let mut source_with_ancestry = vec![];
        while let Some(browsing_context) = maybe_browsing_context {
            source_with_ancestry.push(browsing_context.id);
            maybe_browsing_context = browsing_context
                .parent_pipeline_id
                .and_then(browsing_context_for_pipeline);
        }
        let msg = ScriptThreadMessage::PostMessage {
            target: pipeline_id,
            source_webview,
            source_with_ancestry,
            target_origin: origin,
            source_origin,
            data: Box::new(data),
        };
        // The receiving process holds the ports that the message carries (check 65).
        #[cfg(feature = "multiprocess")]
        if let ScriptThreadMessage::PostMessage { data, .. } = &msg &&
            let Some(pipeline) = self.pipelines.get(&pipeline_id) &&
            let Some(record) = pipeline.event_loop.process_record()
        {
            data.for_each_port(&mut |port| hand_port_to(&self.message_ports, record, port));
        }
        self.send_message_to_pipeline(pipeline_id, msg, "PostMessage to closed pipeline");
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_focus_ancestor_browsing_contexts_for_focusing_steps(
        &mut self,
        pipeline_id: PipelineId,
        focused_child_browsing_context_id: Option<BrowsingContextId>,
        sequence: FocusSequenceNumber,
    ) {
        let browsing_context_id = match self.pipelines.get_mut(&pipeline_id) {
            Some(pipeline) => {
                pipeline.focus_sequence = sequence;
                pipeline.browsing_context_id
            },
            None => return warn!("{}: Focus parent after closure", pipeline_id),
        };

        // Ignore if the pipeline isn't fully active.
        if self.get_activity(pipeline_id) != DocumentActivity::FullyActive {
            debug!(
                "Ignoring the focus request because pipeline {} is not \
                fully active",
                pipeline_id
            );
            return;
        }

        // If a container with a non-null nested browsing context is focused,
        // the nested browsing context's active document becomes the focused
        // area of the top-level browsing context instead.
        let focused_browsing_context_id =
            focused_child_browsing_context_id.unwrap_or(browsing_context_id);

        let context = self.browsing_contexts.get(&focused_browsing_context_id);
        let not_its_frame = focused_child_browsing_context_id.is_some() &&
            context.is_some_and(|context| {
                !keyboard_focus::is_frame_of(pipeline_id, context.parent_pipeline_id)
            });
        let target = context.map(|context| context.pipeline_id);
        if not_its_frame ||
            target.is_some_and(|target| !self.may_move_keyboard(pipeline_id, target))
        {
            self.restore_focus_state(pipeline_id);
            return;
        }

        // Send focus messages to the affected pipelines, except
        // `pipeline_id`, which has already its local focus state
        // updated.
        self.focus_browsing_context(Some(pipeline_id), focused_browsing_context_id);
    }

    fn handle_focus_remote_browsing_context(
        &mut self,
        target: BrowsingContextId,
        operation: RemoteFocusOperation,
    ) {
        let Some(browsing_context) = self.browsing_contexts.get(&target) else {
            return warn!("{target:?} not found for focus message");
        };
        let pipeline_id = browsing_context.pipeline_id;
        self.hand_over_keyboard(pipeline_id);
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return warn!("{pipeline_id:?} not found for focus message");
        };
        if let Err(error) = pipeline
            .event_loop
            .send(ScriptThreadMessage::FocusDocument(pipeline_id, operation))
        {
            self.handle_send_error(pipeline_id, error);
        }
    }

    /// The page `pipeline_id` is about to run its focusing steps and ask for the keyboard in
    /// its own name. One that could not take it by itself has it handed over here, unless it is
    /// not shown: a kept handle to such a frame must not send the keys to a page out of view.
    fn hand_over_keyboard(&mut self, pipeline_id: PipelineId) {
        if self.get_activity(pipeline_id) != DocumentActivity::FullyActive ||
            self.may_move_keyboard(pipeline_id, pipeline_id)
        {
            return;
        }
        if let Some(pipeline) = self.pipelines.get(&pipeline_id) {
            self.focus_browsing_context(None, pipeline.browsing_context_id);
        }
    }

    /// Perform [the focusing steps][1] for the active document of
    /// `focused_browsing_context_id`.
    ///
    /// If `initiator_pipeline_id` is specified, this method avoids sending
    /// a message to `initiator_pipeline_id`, assuming its local focus state has
    /// already been updated. This is necessary for performing the focusing
    /// steps for an object that is not the document itself but something that
    /// belongs to the document.
    ///
    /// [1]: https://html.spec.whatwg.org/multipage/#focusing-steps
    #[servo_tracing::instrument(skip_all)]
    fn focus_browsing_context(
        &mut self,
        initiator_pipeline_id: Option<PipelineId>,
        focused_browsing_context_id: BrowsingContextId,
    ) {
        let webview_id = match self.browsing_contexts.get(&focused_browsing_context_id) {
            Some(browsing_context) => browsing_context.webview_id,
            None => return warn!("Browsing context {} not found", focused_browsing_context_id),
        };

        // Update the webview’s focused browsing context.
        let old_focused_browsing_context_id = match self.webviews.get_mut(&webview_id) {
            Some(browser) => replace(
                &mut browser.focused_browsing_context_id,
                focused_browsing_context_id,
            ),
            None => {
                return warn!(
                    "{}: Browsing context for focus msg does not exist",
                    webview_id
                );
            },
        };

        // The following part is similar to [the focus update steps][1] except
        // that only `Document`s in the given focus chains are considered. It's
        // ultimately up to the script threads to fire focus events at the
        // affected objects.
        //
        // [1]: https://html.spec.whatwg.org/multipage/#focus-update-steps
        let mut old_focus_chain_pipelines: Vec<&Pipeline> = self
            .ancestor_or_self_pipelines_of_browsing_context_iter(old_focused_browsing_context_id)
            .collect();
        let mut new_focus_chain_pipelines: Vec<&Pipeline> = self
            .ancestor_or_self_pipelines_of_browsing_context_iter(focused_browsing_context_id)
            .collect();

        debug!(
            "old_focus_chain_pipelines = {:?}",
            old_focus_chain_pipelines
                .iter()
                .map(|p| p.id.to_string())
                .collect::<Vec<_>>()
        );
        debug!(
            "new_focus_chain_pipelines = {:?}",
            new_focus_chain_pipelines
                .iter()
                .map(|p| p.id.to_string())
                .collect::<Vec<_>>()
        );

        // At least the last entries should match. Otherwise something is wrong,
        // and we don't want to proceed and crash the top-level pipeline by
        // sending an impossible `Unfocus` message to it.
        match (
            &old_focus_chain_pipelines[..],
            &new_focus_chain_pipelines[..],
        ) {
            ([.., p1], [.., p2]) if p1.id == p2.id => {},
            _ => {
                warn!("Aborting the focus operation - focus chain sanity check failed");
                return;
            },
        }

        // > If the last entry in `old chain` and the last entry in `new chain`
        // > are the same, pop the last entry from `old chain` and the last
        // > entry from `new chain` and redo this step.
        let mut first_common_pipeline_in_chain = None;
        while let ([.., p1], [.., p2]) = (
            &old_focus_chain_pipelines[..],
            &new_focus_chain_pipelines[..],
        ) {
            if p1.id != p2.id {
                break;
            }
            old_focus_chain_pipelines.pop();
            first_common_pipeline_in_chain = new_focus_chain_pipelines.pop();
        }

        let mut send_errors = Vec::new();

        // > For each entry `entry` in `old chain`, in order, run these
        // > substeps: [...]
        for &pipeline in old_focus_chain_pipelines.iter() {
            if Some(pipeline.id) != initiator_pipeline_id {
                let msg = ScriptThreadMessage::UnfocusDocumentAsPartOfFocusingSteps(
                    pipeline.id,
                    pipeline.focus_sequence,
                );
                trace!("Sending {:?} to {}", msg, pipeline.id);
                if let Err(e) = pipeline.event_loop.send(msg) {
                    send_errors.push((pipeline.id, e));
                }
            } else {
                trace!(
                    "Not notifying {} - it's the initiator of this focus operation",
                    pipeline.id
                );
            }
        }

        // > For each entry entry in `new chain`, in reverse order, run these
        // > substeps: [...]
        let mut child_browsing_context_id = None;
        for &pipeline in new_focus_chain_pipelines.iter().rev() {
            // Don't send a message to the browsing context that initiated this
            // focus operation. It already knows that it has gotten focus.
            if Some(pipeline.id) != initiator_pipeline_id &&
                let Err(error) = pipeline.event_loop.send(
                    ScriptThreadMessage::FocusDocumentAsPartOfFocusingSteps(
                        pipeline.id,
                        pipeline.focus_sequence,
                        child_browsing_context_id,
                    ),
                )
            {
                send_errors.push((pipeline.id, error));
            }
            child_browsing_context_id = Some(pipeline.browsing_context_id);
        }

        if let Some(pipeline) = first_common_pipeline_in_chain &&
            Some(pipeline.id) != initiator_pipeline_id &&
            let Err(error) = pipeline.event_loop.send(
                ScriptThreadMessage::FocusDocumentAsPartOfFocusingSteps(
                    pipeline.id,
                    pipeline.focus_sequence,
                    child_browsing_context_id,
                ),
            )
        {
            send_errors.push((pipeline.id, error));
        }

        for (pipeline_id, error) in send_errors {
            self.handle_send_error(pipeline_id, error);
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_create_canvas_paint_thread_msg(
        &mut self,
        size: UntypedSize2D<u64>,
        response_sender: GenericSender<Option<(GenericSender<CanvasMsg>, CanvasId)>>,
    ) {
        let (canvas_data_sender, canvas_data_receiver) = unbounded();
        // A thread that could not be started is tried again at the next request.
        if self.canvas.get().is_none() &&
            let Some(canvas) = self.create_canvas_paint_thread()
        {
            let _ = self.canvas.set(canvas);
        }
        let Some((canvas_sender, canvas_ipc_sender)) = self.canvas.get() else {
            if let Err(e) = response_sender.send(None) {
                warn!("Create canvas paint thread response failed ({})", e);
            }
            return;
        };

        let response = if let Err(e) = canvas_sender.send(ConstellationCanvasMsg::Create {
            sender: canvas_data_sender,
            size,
        }) {
            warn!("Create canvas paint thread failed ({})", e);
            None
        } else {
            match canvas_data_receiver.recv() {
                Ok(Some(canvas_id)) => Some((canvas_ipc_sender.clone(), canvas_id)),
                Ok(None) => None,
                Err(e) => {
                    warn!("Create canvas paint thread id response failed ({})", e);
                    None
                },
            }
        };
        if let Err(e) = response_sender.send(response) {
            warn!("Create canvas paint thread response failed ({})", e);
        }
    }

    /// Report a navigation status to the WebDriver server for `webview_id`, if registered.
    fn send_webdriver_load_status(&mut self, webview_id: WebViewId, status: LoadStatus) {
        match status {
            LoadStatus::Started => {
                self.webdriver_navigating_webviews.insert(webview_id);
            },
            LoadStatus::Stopped | LoadStatus::Complete => {
                self.webdriver_navigating_webviews.remove(&webview_id);
            },
            LoadStatus::HeadParsed => return,
        }

        let Some(sender) = self.webdriver_load_status_senders.get(&webview_id) else {
            return;
        };
        let _ = sender.send(WebDriverLoadStatusMessage { webview_id, status });
    }

    /// Dispatch a script command to the current pipeline of the browsing context.
    fn dispatch_webdriver_script_command(
        &mut self,
        browsing_context_id: BrowsingContextId,
        cmd: WebDriverScriptCommand,
    ) {
        let pipeline_id = self
            .browsing_contexts
            .get(&browsing_context_id)
            .map(|browsing_context| browsing_context.pipeline_id)
            .filter(|pipeline_id| self.pipelines.contains_key(pipeline_id));
        let Some(pipeline_id) = pipeline_id else {
            // The embedder may hold a clone of the sender, so dropping the command does not
            // close the channel: a script has to be answered. This happens between the loss of
            // a page's process and the crash page.
            if let WebDriverScriptCommand::ExecuteScriptWithCallback(_, sender) = cmd {
                let _ = sender.send(Err(JavaScriptEvaluationError::InternalError));
            }
            return warn!("{}: Browsing context is not ready", browsing_context_id);
        };
        // The files that the session names, by the first process's own record, before the page's
        // process hears of them (docs/design/process-broker.md, check 25).
        if let WebDriverScriptCommand::WillSendKeys(_, ref text, ..) = cmd &&
            let Some(pipeline) = self.pipelines.get(&pipeline_id)
        {
            pipeline.event_loop.name_files(
                pipeline_id,
                files_of_send_keys(text).map(Into::into).collect(),
            );
        }
        let control_msg = ScriptThreadMessage::WebDriverScriptCommand(pipeline_id, cmd);
        self.send_message_to_pipeline(pipeline_id, control_msg, "ScriptCommand after closure");
    }

    /// Run a WebDriver cookie command for the current pipeline of the browsing context, in the
    /// constellation itself. The constellation holds the real channels to the network, not the
    /// ones of a content process, which the first process checks and which refuse WebDriver's
    /// way of reading and setting `HttpOnly` cookies and of deleting a cookie by name (checks 1
    /// and 6 of `docs/design/process-broker.md`). The address is the one that the constellation
    /// holds for the pipeline.
    fn run_webdriver_cookie_command(
        &self,
        browsing_context_id: BrowsingContextId,
        cmd: WebDriverCookieCommand,
    ) {
        let pipeline = self
            .browsing_contexts
            .get(&browsing_context_id)
            .and_then(|browsing_context| self.pipelines.get(&browsing_context.pipeline_id));
        let resource_threads = match pipeline {
            Some(pipeline) if pipeline.event_loop.is_private() => &self.private_resource_threads,
            _ => &self.public_resource_threads,
        };
        webdriver_cookies::run(
            resource_threads,
            pipeline.map(|pipeline| pipeline.url().clone()),
            cmd,
        );
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_webdriver_msg(&mut self, msg: WebDriverCommandMsg) {
        // Find the script channel for the given parent pipeline,
        // and pass the event to that script thread.
        match msg {
            WebDriverCommandMsg::IsBrowsingContextOpen(browsing_context_id, response_sender) => {
                let is_open = self.browsing_contexts.contains_key(&browsing_context_id);
                let _ = response_sender.send(is_open);
            },
            WebDriverCommandMsg::FocusBrowsingContext(browsing_context_id) => {
                self.handle_focus_remote_browsing_context(
                    browsing_context_id,
                    RemoteFocusOperation::Viewport,
                );
            },
            WebDriverCommandMsg::AddLoadStatusSender(webview_id, sender) => {
                self.webdriver_load_status_senders
                    .insert(webview_id, sender);
            },
            WebDriverCommandMsg::RemoveLoadStatusSender(webview_id) => {
                self.webdriver_load_status_senders.remove(&webview_id);
            },
            WebDriverCommandMsg::IsNavigationInProgress(webview_id, response_sender) => {
                let in_progress = self.webdriver_navigating_webviews.contains(&webview_id);
                let _ = response_sender.send(in_progress);
            },
            // TODO: This should use the ScriptThreadMessage::EvaluateJavaScript command
            WebDriverCommandMsg::ScriptCommand(browsing_context_id, cmd) => {
                self.dispatch_webdriver_script_command(browsing_context_id, cmd);
            },
            WebDriverCommandMsg::CookieCommand(browsing_context_id, cmd) => {
                self.run_webdriver_cookie_command(browsing_context_id, cmd);
            },
            WebDriverCommandMsg::CloseWebView(..) |
            WebDriverCommandMsg::NewWindow(..) |
            WebDriverCommandMsg::SelectWebViewForInteraction(..) |
            WebDriverCommandMsg::IsWebViewOpen(..) |
            WebDriverCommandMsg::GetWindowRect(..) |
            WebDriverCommandMsg::GetViewportSize(..) |
            WebDriverCommandMsg::SetWindowRect(..) |
            WebDriverCommandMsg::MaximizeWebView(..) |
            WebDriverCommandMsg::LoadUrl(..) |
            WebDriverCommandMsg::Refresh(..) |
            WebDriverCommandMsg::InputEvent(..) |
            WebDriverCommandMsg::TakeScreenshot(..) => {
                unreachable!("This command should be send directly to the embedder.");
            },
            _ => {
                // The command is not written: some name an address.
                warn!("Unhandled WebDriver command");
            },
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn set_webview_hidden(&mut self, webview_id: WebViewId, hidden: bool) {
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        if !webview.set_hidden(hidden) {
            return;
        }
        // The release of a press that a hidden tab holds goes to the tab that is shown.
        if hidden {
            self.cancel_held_press(webview_id);
        }
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        if !hidden {
            let has_focus = webview.has_system_focus();
            self.note_shown_tab(webview_id, has_focus);
        }

        let mut pipeline_ids = Vec::new();
        for pipeline in self.pipelines.values() {
            if pipeline.webview_id == webview_id {
                pipeline.send_throttle_messages(hidden);
                pipeline.send_webview_hidden(hidden);
                pipeline_ids.push(pipeline.id);
            }
        }

        // The pages release their locks themselves. A page that is busy does so late, and
        // must not keep the screen on until then.
        if hidden {
            for pipeline_id in pipeline_ids {
                self.release_screen_wake_lock(pipeline_id);
            }
        }
    }

    /// <https://w3c.github.io/screen-wake-lock/#dfn-acquire-a-wake-lock>
    fn acquire_screen_wake_lock(&mut self, pipeline_id: PipelineId) {
        // A request that comes late from a page whose web view is hidden, or no longer shows it,
        // gets nothing.
        if self.belongs_to_its_tab(pipeline_id) &&
            self.pipelines.get(&pipeline_id).is_some_and(|pipeline| {
                self.webviews
                    .get(&pipeline.webview_id)
                    .is_some_and(|webview| !webview.hidden())
            }) &&
            self.screen_wake_lock_holders.insert(pipeline_id) &&
            self.screen_wake_lock_holders.len() == 1 &&
            let Err(e) = self.wake_lock_provider.acquire(WakeLockType::Screen)
        {
            warn!("Failed to acquire screen wake lock: {e}");
        }
    }

    /// <https://w3c.github.io/screen-wake-lock/#dfn-release-a-wake-lock>
    fn release_screen_wake_lock(&mut self, pipeline_id: PipelineId) {
        if self.screen_wake_lock_holders.remove(&pipeline_id) &&
            self.screen_wake_lock_holders.is_empty() &&
            let Err(e) = self.wake_lock_provider.release(WakeLockType::Screen)
        {
            warn!("Failed to release screen wake lock: {e}");
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn notify_history_changed(&self, webview_id: WebViewId) {
        // Send a flat projection of the history to embedder.
        // The final vector is a concatenation of the URLs of the past
        // entries, the current entry and the future entries.
        // URLs of inner frames are ignored and replaced with the URL
        // of the parent.

        let session_history = match self.webviews.get(&webview_id) {
            Some(webview) => &webview.session_history,
            None => {
                return warn!(
                    "{}: Session history does not exist for browsing context",
                    webview_id
                );
            },
        };

        let browsing_context_id = BrowsingContextId::from(webview_id);
        let Some(browsing_context) = self.browsing_contexts.get(&browsing_context_id) else {
            return warn!("notify_history_changed error after top-level browsing context closed.");
        };

        let current_url = match self.pipelines.get(&browsing_context.pipeline_id) {
            Some(pipeline) => pipeline.url().clone(),
            None => {
                return warn!("{}: Refresh after closure", browsing_context.pipeline_id);
            },
        };

        // If URL was ignored, use the URL of the previous SessionHistoryEntry, which
        // is the URL of the parent browsing context.
        let resolve_url_future =
            |previous_url: &mut ServoUrl, diff: &SessionHistoryDiff| match *diff {
                SessionHistoryDiff::BrowsingContext {
                    browsing_context_id,
                    ref new_reloader,
                    ..
                } => {
                    if browsing_context_id == webview_id {
                        let url = match *new_reloader {
                            NeedsToReload::No(pipeline_id) => {
                                match self.pipelines.get(&pipeline_id) {
                                    Some(pipeline) => pipeline.url().clone(),
                                    None => previous_url.clone(),
                                }
                            },
                            NeedsToReload::Yes(_, ref load_data) => load_data.url.clone(),
                        };
                        *previous_url = url.clone();
                        Some(url)
                    } else {
                        Some(previous_url.clone())
                    }
                },
                SessionHistoryDiff::Hash { ref new_url, .. } => {
                    *previous_url = new_url.clone();
                    Some(new_url.clone())
                },
                _ => Some(previous_url.clone()),
            };

        let resolve_url_past = |previous_url: &mut ServoUrl, diff: &SessionHistoryDiff| match *diff
        {
            SessionHistoryDiff::BrowsingContext {
                browsing_context_id,
                ref old_reloader,
                ..
            } => {
                if browsing_context_id == webview_id {
                    let url = match *old_reloader {
                        NeedsToReload::No(pipeline_id) => match self.pipelines.get(&pipeline_id) {
                            Some(pipeline) => pipeline.url().clone(),
                            None => previous_url.clone(),
                        },
                        NeedsToReload::Yes(_, ref load_data) => load_data.url.clone(),
                    };
                    *previous_url = url.clone();
                    Some(url)
                } else {
                    Some(previous_url.clone())
                }
            },
            SessionHistoryDiff::Hash { ref old_url, .. } => {
                *previous_url = old_url.clone();
                Some(old_url.clone())
            },
            _ => Some(previous_url.clone()),
        };

        let mut entries: Vec<ServoUrl> = session_history
            .past
            .iter()
            .rev()
            .scan(current_url.clone(), &resolve_url_past)
            .collect();

        entries.reverse();

        let current_index = entries.len();

        entries.push(current_url.clone());

        entries.extend(
            session_history
                .future
                .iter()
                .rev()
                .scan(current_url, &resolve_url_future),
        );
        self.constellation_to_embedder_proxy
            .send(ConstellationToEmbedderMsg::HistoryChanged(
                webview_id,
                entries,
                current_index,
            ));
    }

    #[servo_tracing::instrument(skip_all)]
    fn change_session_history(&mut self, change: SessionHistoryChange) {
        debug!(
            "{}: Setting to {}",
            change.browsing_context_id, change.new_pipeline_id
        );

        // If the currently focused browsing context is a child of the browsing
        // context in which the page is being loaded, then update the focused
        // browsing context to be the one where the page is being loaded.
        if self.focused_browsing_context_is_descendant_of(&change) &&
            let Some(webview) = self.webviews.get_mut(&change.webview_id)
        {
            webview.focused_browsing_context_id = change.browsing_context_id;
        }

        let (old_pipeline_id, webview_id) =
            match self.browsing_contexts.get_mut(&change.browsing_context_id) {
                Some(browsing_context) => {
                    debug!("Adding pipeline to existing browsing context.");
                    let old_pipeline_id = browsing_context.pipeline_id;
                    browsing_context.pipelines.insert(change.new_pipeline_id);
                    browsing_context.update_current_entry(change.new_pipeline_id);
                    (Some(old_pipeline_id), Some(browsing_context.webview_id))
                },
                None => {
                    debug!("Adding pipeline to new browsing context.");
                    (None, None)
                },
            };

        // Looked at before the history changes: whether the tab has ties now. A page that a
        // crash took is gone, and what opened the tab is still in its group.
        let tied = change.cuts_ties.is_some() &&
            old_pipeline_id.is_some_and(|id| {
                let opener = self.pipelines.get(&id).and_then(|old| old.opener);
                self.has_ties(change.webview_id, opener)
            });

        if let Some(old_pipeline_id) = old_pipeline_id {
            // A window shows another page than its first one: nothing may be copied into its
            // session storage on the strength of the first (docs/design/process-broker.md,
            // check 22).
            if change.browsing_context_id == BrowsingContextId::from(change.webview_id) &&
                let Some(old_pipeline) = self.pipelines.get(&old_pipeline_id)
            {
                old_pipeline
                    .event_loop
                    .end_session_storage_copy_into(change.webview_id);
            }
            self.unload_document(old_pipeline_id);
        }

        let left_behind = change.replace.as_ref().and_then(|replaced| {
            self.load_data_for_entries_left_behind(replaced, change.new_pipeline_id)
        });

        // A reload, or a page loaded once more that is still the same one.
        let same_page = left_behind.is_none();

        let Some(webview) = self.webviews.get_mut(&change.webview_id) else {
            return warn!("Ignoring history change in non-existent WebView ({webview_id:?}).");
        };

        match old_pipeline_id {
            None => {
                let Some(new_context_info) = change.new_browsing_context_info else {
                    return warn!(
                        "{}: No NewBrowsingContextInfo for browsing context",
                        change.browsing_context_id,
                    );
                };
                self.new_browsing_context(
                    change.browsing_context_id,
                    change.webview_id,
                    change.new_pipeline_id,
                    new_context_info.parent_pipeline_id,
                    change.viewport_details,
                    new_context_info.is_private,
                    new_context_info.inherited_secure_context,
                    new_context_info.upgrade_insecure_navigations_set,
                );
                self.tell_processes_what_the_tab_shows(change.webview_id);
                self.update_activity(change.new_pipeline_id);
            },
            Some(old_pipeline_id) => {
                // Deactivate the old pipeline, and activate the new one.
                let mut frames_left_ahead = None;
                let pipelines_to_close = if let Some(replace_reloader) = change.replace {
                    if let Some(load_data) = left_behind {
                        let neighbour_states = webview.session_history.leave_other_entries(
                            change.browsing_context_id,
                            &replace_reloader,
                            &load_data,
                            (PipelineId::new(), PipelineId::new()),
                        );
                        for (page, state) in neighbour_states {
                            webview.kept_history_states.let_go(page, state);
                        }
                    }
                    webview.session_history.replace_reloader(
                        replace_reloader.clone(),
                        NeedsToReload::No(change.new_pipeline_id),
                    );
                    let names = webview
                        .session_history
                        .name_entries_of_new_document(change.new_pipeline_id);

                    // What is kept of the entries goes to the new document of the same page,
                    // and to no other.
                    if same_page {
                        let (NeedsToReload::No(replaced) | NeedsToReload::Yes(replaced, _)) =
                            replace_reloader;
                        let kept = &mut webview.kept_entry_scrolls;
                        let of_pipeline = self
                            .pipelines
                            .get(&replaced)
                            .map(|pipeline| pipeline.history_entry_key);
                        let left_on = kept.left_on(replaced, of_pipeline);
                        kept.move_to_new_document(replaced, change.new_pipeline_id, names, left_on);
                        if let Some(pipeline) = self.pipelines.get_mut(&change.new_pipeline_id) {
                            // A page that history loads again may be for another entry than
                            // the one that the page before was left at. Only the tab's page
                            // says where it was when it was left; a frame's place may be old.
                            if matches!(replace_reloader, NeedsToReload::Yes(..)) &&
                                change.browsing_context_id ==
                                    BrowsingContextId::from(change.webview_id) &&
                                let Some(place) = kept.place(change.new_pipeline_id, None)
                            {
                                pipeline.scroll_to_restore = Some(place);
                            }
                            let others = kept.of_other_entries(change.new_pipeline_id);
                            if !others.is_empty() {
                                let _ = pipeline.event_loop.send(
                                    ScriptThreadMessage::RestoreEntryScrolls(pipeline.id, others),
                                );
                            }
                        }
                    }

                    // A reload: the entries name the states of the documents before this
                    // one, which has stored none of them.
                    if same_page && let NeedsToReload::No(replaced) = replace_reloader {
                        let mut states = webview.session_history.states_of(change.new_pipeline_id);
                        if let Some(replaced) = self.pipelines.get(&replaced) {
                            states.extend(&replaced.inherited_history_states);
                        }
                        if let Some(pipeline) = self.pipelines.get_mut(&change.new_pipeline_id) {
                            // The entry shown may have no other that names its state.
                            states.extend(pipeline.history_state_id);
                            pipeline.inherited_history_states = states;
                        }
                    }

                    match replace_reloader {
                        NeedsToReload::No(pipeline_id) => Some(vec![pipeline_id]),
                        // The page shown until now stays if the history holds it.
                        NeedsToReload::Yes(..) => (!webview.session_history.holds(old_pipeline_id))
                            .then(|| vec![old_pipeline_id]),
                    }
                } else {
                    // A page lost to a crash has to be loaded again if it is gone back to.
                    let old_reloader = match &webview.lost_page {
                        Some(lost) if lost.pipeline_id == old_pipeline_id => lost.entry.clone(),
                        _ => NeedsToReload::No(old_pipeline_id),
                    };
                    let diff = SessionHistoryDiff::BrowsingContext {
                        browsing_context_id: change.browsing_context_id,
                        new_reloader: NeedsToReload::No(change.new_pipeline_id),
                        old_reloader,
                    };

                    let mut pipelines_to_close = vec![];

                    let (diffs_to_close, ahead) = webview.add_history_entry(diff);
                    let top_level = BrowsingContextId::from(change.webview_id);
                    if ahead && change.browsing_context_id != top_level {
                        frames_left_ahead = self
                            .browsing_contexts
                            .get(&top_level)
                            .map(|context| context.pipeline_id);
                    }
                    for diff in diffs_to_close {
                        match diff {
                            SessionHistoryDiff::BrowsingContext { new_reloader, .. } => {
                                // A traversal that has to load a document again moves the
                                // history before that document is there. A navigation elsewhere
                                // in that time finds the page still shown among the future
                                // entries. It is closed when the one from history takes its
                                // place. The one that this load replaces is held by the new past
                                // entry, so it stays too.
                                if let Some(pipeline_id) = new_reloader.alive_pipeline_id() &&
                                    pipeline_id != old_pipeline_id &&
                                    !is_shown(
                                        &self.pipelines,
                                        &self.browsing_contexts,
                                        pipeline_id,
                                    )
                                {
                                    pipelines_to_close.push(pipeline_id);
                                }
                            },
                            // Their states go when nothing names them: `trim_history`.
                            SessionHistoryDiff::Pipeline { .. } |
                            SessionHistoryDiff::Hash { .. } => {},
                        }
                    }

                    Some(pipelines_to_close)
                };

                if let Some(page) = frames_left_ahead {
                    webview.frames_left_ahead.insert(page);
                }
                self.tell_processes_what_the_tab_shows(change.webview_id);
                self.update_activity(old_pipeline_id);
                self.update_activity(change.new_pipeline_id);

                if let Some(pipelines_to_close) = pipelines_to_close {
                    for pipeline_id in pipelines_to_close {
                        self.close_pipeline(pipeline_id, DiscardBrowsingContext::No);
                    }
                }

                self.let_go_of_frame_document(change.browsing_context_id, old_pipeline_id);

                if let Some(cut) = change.cuts_ties {
                    if tied {
                        self.cut_ties(change.webview_id, change.new_pipeline_id, cut);
                    } else {
                        self.keep_group(change.webview_id, change.new_pipeline_id);
                    }
                }
            },
        }

        if let Some(webview_id) = webview_id {
            self.trim_history(webview_id);
        }

        self.notify_focus_state(change.new_pipeline_id);

        self.notify_history_changed(change.webview_id);
        self.set_frame_tree_for_webview(change.webview_id);
    }

    /// Closes the document that a frame showed before, if history still names it, so that a
    /// traversal to it loads it again, as in other browsers. The HTML standard lets a browser
    /// destroy a document that is not fully active. A page that is left as a whole keeps the
    /// documents that its frames show.
    ///
    /// A document that a form was sent to is kept: loading it again would send the form again.
    #[servo_tracing::instrument(skip_all)]
    fn let_go_of_frame_document(
        &mut self,
        browsing_context_id: BrowsingContextId,
        pipeline_id: PipelineId,
    ) {
        let Some(context) = self.browsing_contexts.get(&browsing_context_id) else {
            return;
        };
        if context.parent_pipeline_id.is_none() ||
            context.pipeline_id == pipeline_id ||
            !context.pipelines.contains(&pipeline_id)
        {
            return;
        }
        let webview_id = context.webview_id;
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };
        if pipeline.load_data.method.as_str() != "GET" {
            return;
        }
        // The frame shows another document, so this one is not shown again.
        self.handle_discard_document(webview_id, pipeline_id, false);
    }

    /// Update the focus state of the specified pipeline that recently became
    /// active (thus doesn't have a focused container element) and may have
    /// out-dated information.
    fn notify_focus_state(&mut self, pipeline_id: PipelineId) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return warn!("Pipeline {pipeline_id} is closed");
        };

        let is_focused = match self.webviews.get(&pipeline.webview_id) {
            Some(webview) => webview.focused_browsing_context_id == pipeline.browsing_context_id,
            None => {
                return warn!(
                    "Pipeline {pipeline_id}'s top-level browsing context {} is closed",
                    pipeline.webview_id
                );
            },
        };

        // If the browsing context is focused, focus the document
        let msg = if is_focused {
            ScriptThreadMessage::FocusDocumentAsPartOfFocusingSteps(
                pipeline_id,
                pipeline.focus_sequence,
                None,
            )
        } else {
            ScriptThreadMessage::UnfocusDocumentAsPartOfFocusingSteps(
                pipeline_id,
                pipeline.focus_sequence,
            )
        };
        if let Err(e) = pipeline.event_loop.send(msg) {
            self.handle_send_error(pipeline_id, e);
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn focused_browsing_context_is_descendant_of(&self, change: &SessionHistoryChange) -> bool {
        let focused_browsing_context_id = self
            .webviews
            .get(&change.webview_id)
            .map(|webview| webview.focused_browsing_context_id);
        focused_browsing_context_id.is_some_and(|focused_browsing_context_id| {
            focused_browsing_context_id == change.browsing_context_id ||
                self.fully_active_descendant_browsing_contexts_iter(change.browsing_context_id)
                    .any(|nested_ctx| nested_ctx.id == focused_browsing_context_id)
        })
    }

    #[servo_tracing::instrument(skip_all)]
    fn trim_history(&mut self, webview_id: WebViewId) {
        self.drop_oldest_entries(webview_id);
        let pipelines_to_evict = {
            let Some(webview) = self.webviews.get_mut(&webview_id) else {
                return warn!("Not trimming history for non-existent WebView ({webview_id:}");
            };
            let history_length = pref!(session_history_max_length) as usize;

            // The past is stored with older entries at the front.
            // We reverse the iter so that newer entries are at the front and then
            // skip _n_ entries and evict the remaining entries.
            let past_trim = webview
                .session_history
                .past
                .iter()
                .rev()
                .map(|diff| diff.alive_old_pipeline())
                .skip(history_length)
                .flatten();

            // The future is stored with oldest entries front, so we must
            // reverse the iterator like we do for the `past`.
            let future_trim = webview
                .session_history
                .future
                .iter()
                .rev()
                .map(|diff| diff.alive_new_pipeline())
                .skip(history_length)
                .flatten();

            past_trim.chain(future_trim).collect::<Vec<_>>()
        };

        for evicted_id in pipelines_to_evict {
            // A traversal that has to load a document again moves the history before that
            // document is there. Until then the frame goes on showing the page it had, which
            // counts as a future or past entry already. It is trimmed when the new one activates.
            if is_shown(&self.pipelines, &self.browsing_contexts, evicted_id) {
                continue;
            }
            self.let_go_of_left_page(webview_id, evicted_id);
        }

        // Every navigation ends here, also one that cut the entries ahead.
        self.prune_kept_history_states(webview_id);
        self.trim_kept_pages();
    }

    /// Forgets the entries beyond `session_history_max_entries` (issue #2638). A document that
    /// no other entry holds and no frame shows is closed: nothing leads back to it.
    fn drop_oldest_entries(&mut self, webview_id: WebViewId) {
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        let most = pref!(session_history_max_entries) as usize;
        let dropped = webview.session_history.drop_oldest(most);
        let forgotten: Vec<_> = dropped
            .iter()
            .filter_map(|diff| diff.alive_old_pipeline())
            .filter(|pipeline_id| {
                !webview.session_history.holds(*pipeline_id) &&
                    !is_shown(&self.pipelines, &self.browsing_contexts, *pipeline_id)
            })
            .collect();
        for pipeline_id in forgotten {
            self.close_pipeline(pipeline_id, DiscardBrowsingContext::No);
        }
    }

    /// Lets go of the left pages that the histories of all tabs keep alive, beyond
    /// `session_history_max_kept_pages`: the ones that were left longest ago go first
    /// (issue #1170). Their processes end with them, if no other page is in them.
    #[servo_tracing::instrument(skip_all)]
    fn trim_kept_pages(&mut self) {
        let most = pref!(session_history_max_kept_pages) as usize;
        let mut kept: Vec<_> = self
            .pipelines
            .values()
            .filter_map(|pipeline| {
                let left_at = pipeline.left_at?;
                let webview = self.webviews.get(&pipeline.webview_id)?;
                (pipeline.browsing_context_id == BrowsingContextId::from(pipeline.webview_id) &&
                    !is_shown(&self.pipelines, &self.browsing_contexts, pipeline.id) &&
                    webview.session_history.holds(pipeline.id))
                .then_some((left_at, pipeline.webview_id, pipeline.id))
            })
            .collect();
        if kept.len() <= most {
            return;
        }
        kept.sort_unstable_by_key(|(left_at, ..)| *left_at);
        let excess = kept.len() - most;
        for (_, webview_id, pipeline_id) in kept.into_iter().take(excess) {
            self.let_go_of_left_page(webview_id, pipeline_id);
            self.prune_kept_history_states(webview_id);
        }
    }

    /// Closes a document that history keeps alive and no frame or tab shows, so that a
    /// traversal to it loads it again.
    fn let_go_of_left_page(&mut self, webview_id: WebViewId, pipeline_id: PipelineId) {
        let Some(load_data) = self.load_data_to_load_again(pipeline_id) else {
            return;
        };

        // Before it is closed: closing its frames drops what no entry names.
        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            webview.session_history.replace_reloader(
                NeedsToReload::No(pipeline_id),
                NeedsToReload::Yes(pipeline_id, load_data),
            );
        }
        self.keep_state_of_let_go(webview_id, pipeline_id);
        self.close_pipeline(pipeline_id, DiscardBrowsingContext::No);
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_activate_document_msg(&mut self, webview_id: WebViewId, pipeline_id: PipelineId) {
        debug!("{}: Document ready to activate", pipeline_id);

        // Find the pending change whose new pipeline id is pipeline_id. If it is found, remove
        // it from the pending changes, and make it the active document of its frame.
        let Some(change) = self
            .webviews
            .get_mut(&webview_id)
            .and_then(|webview| webview.remove_pending_change_for_pipeline(pipeline_id))
        else {
            return;
        };

        // Notify the parent (if there is one).
        let parent_pipeline_id = match change.new_browsing_context_info {
            // This will be a new browsing context.
            Some(ref info) => info.parent_pipeline_id,
            // This is an existing browsing context.
            None => match self.browsing_contexts.get(&change.browsing_context_id) {
                Some(ctx) => ctx.parent_pipeline_id,
                None => {
                    return warn!(
                        "{}: Activated document after closure of {}",
                        change.new_pipeline_id, change.browsing_context_id,
                    );
                },
            },
        };
        if let Some(parent_pipeline_id) = parent_pipeline_id &&
            let Some(parent_pipeline) = self.pipelines.get(&parent_pipeline_id)
        {
            // A document that history loads again was asked for by no `<iframe>`, so none waits for
            // it: told as a navigation, the parent would drop it and keep the old document's id.
            // The same holds for the notice about a form, which a reload gets (issue #926).
            let is_notice = self
                .pipelines
                .get(&pipeline_id)
                .is_some_and(|pipeline| pipeline.load_data.shows_resubmission_notice());
            let reason = match change.replace {
                Some(NeedsToReload::Yes(..)) => UpdatePipelineIdReason::Reload,
                _ if is_notice => UpdatePipelineIdReason::Reload,
                _ => UpdatePipelineIdReason::Navigation,
            };
            let msg = ScriptThreadMessage::UpdatePipelineId(
                parent_pipeline_id,
                change.browsing_context_id,
                webview_id,
                pipeline_id,
                reason,
            );
            let _ = parent_pipeline.event_loop.send(msg);
        }

        // For the embedder a load starts when its document takes the place of the one shown,
        // not when it is asked for: until then the old page stays, and a download or a stop
        // leaves it there (`PendingLoadChanged` tells of the wait). Said before the new
        // address is, so that this is not taken for loaded (issue #1112).
        if change.browsing_context_id == BrowsingContextId::from(webview_id) {
            // The start of the page shown for a crash may not end a reload either (issue #1538).
            let is_crash_page = self.is_crash_page(pipeline_id);
            self.send_embedder_load_status(webview_id, LoadStatus::Started, is_crash_page);
        }

        self.change_session_history(change);
        self.ask_for_doubted_title(webview_id);

        // After the new address, which an embedder takes for the end of an earlier crash.
        if let Some((_, reason, backtrace)) =
            self.webviews.get_mut(&webview_id).and_then(|webview| {
                webview
                    .crash_to_report
                    .take_if(|(page, ..)| *page == pipeline_id)
            })
        {
            self.tell_embedder_of_crash(webview_id, reason, backtrace);
        }

        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            webview.send_screenshot_readiness_requests_to_pipelines(
                &self.browsing_contexts,
                &self.pipelines,
            );
        }
    }

    fn set_webview_load_status(&mut self, webview_id: WebViewId, load_status: LoadStatus) {
        self.send_webdriver_load_status(webview_id, load_status);
        self.set_embedder_load_status(webview_id, load_status);
    }

    fn is_crash_page(&self, pipeline_id: PipelineId) -> bool {
        self.pipelines
            .get(&pipeline_id)
            .is_some_and(|pipeline| pipeline.load_data.crash.is_some())
    }

    /// Tells how far the load of the page shown for a crash is. It is not what a reload asked
    /// for: once something has been asked for in its place it says nothing more, and what it
    /// has said before may not end a reload that the embedder asked for meanwhile (issue #1538).
    fn report_load_status_of_crash_page(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        load_status: LoadStatus,
    ) {
        let top_level = BrowsingContextId::from(webview_id);
        let is_being_left = self.reloads_asked_for.contains(&pipeline_id) ||
            self.pending_approval_navigations.contains_key(&pipeline_id) ||
            self.webviews.get(&webview_id).is_some_and(|webview| {
                webview
                    .pending_changes
                    .iter()
                    .any(|change| change.browsing_context_id == top_level)
            });
        if is_being_left {
            return;
        }
        self.send_webdriver_load_status(webview_id, load_status);
        self.send_embedder_load_status(webview_id, load_status, true /* may_be_outdated */);
    }

    fn set_embedder_load_status(&mut self, webview_id: WebViewId, load_status: LoadStatus) {
        self.send_embedder_load_status(webview_id, load_status, false /* may_be_outdated */);
    }

    fn send_embedder_load_status(
        &mut self,
        webview_id: WebViewId,
        load_status: LoadStatus,
        may_be_outdated: bool,
    ) {
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };

        // Do not stop a WebView in the embedder that is already complete or stopped and do
        // not send duplicate message to the embedder in general.
        let current_load_status = webview.load_status();
        if load_status == current_load_status ||
            (load_status == LoadStatus::Stopped && current_load_status == LoadStatus::Complete)
        {
            return;
        }

        webview.set_load_status(load_status);
        self.embedder_proxy
            .send(EmbedderMsg::NotifyLoadStatusChanged(
                webview_id,
                load_status,
                may_be_outdated,
            ));
    }

    /// Tells the embedder how far the load of the page is that has become the tab's page. For a
    /// page that was kept in the history nothing else says it (issue #1245). WebDriver waits for
    /// the end of the traversal, which it is told of by itself.
    fn report_load_status_of_page_shown(&mut self, webview_id: WebViewId, pipeline_id: PipelineId) {
        let Some(load_status) = self
            .pipelines
            .get(&pipeline_id)
            .map(|pipeline| pipeline.load_status)
        else {
            return;
        };
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        if webview.load_status() == load_status {
            return;
        }
        webview.set_load_status(load_status);
        self.embedder_proxy
            .send(EmbedderMsg::NotifyLoadStatusChanged(
                webview_id,
                load_status,
                true, /* may_be_outdated */
            ));
    }

    fn finish_webview_navigation_if_idle(&mut self, webview_id: WebViewId, aborted: bool) {
        if self.webview_is_navigating(webview_id) {
            return;
        }
        if aborted {
            self.set_webview_load_status(webview_id, LoadStatus::Stopped);
        } else {
            self.set_webview_load_status(webview_id, LoadStatus::Complete);
        }
    }

    /// A traversal is over. One that only moved frames has left the tab's page in place, which
    /// may have finished loading meanwhile (issue #1404).
    fn finish_webview_traversal_if_idle(&mut self, webview_id: WebViewId) {
        if !self.webview_is_navigating(webview_id) {
            self.end_load_of_tab(webview_id);
        }
    }

    /// Called when the window is resized.
    #[servo_tracing::instrument(skip_all)]
    fn handle_change_viewport_details_msg(
        &mut self,
        webview_id: WebViewId,
        new_viewport_details: ViewportDetails,
        size_type: WindowSizeType,
    ) {
        debug!(
            "handle_change_viewport_details_msg: {:?}",
            new_viewport_details
        );

        let browsing_context_id = BrowsingContextId::from(webview_id);
        self.resize_browsing_context(
            webview_id,
            new_viewport_details,
            size_type,
            browsing_context_id,
        );
    }

    /// Called when the window exits from fullscreen mode
    #[servo_tracing::instrument(skip_all)]
    fn handle_exit_fullscreen_msg(&mut self, webview_id: WebViewId) {
        let browsing_context_id = BrowsingContextId::from(webview_id);
        self.switch_fullscreen_mode(browsing_context_id);
    }

    /// Get the current activity of a pipeline.
    #[servo_tracing::instrument(skip_all)]
    fn get_activity(&self, pipeline_id: PipelineId) -> DocumentActivity {
        let mut ancestor_id = pipeline_id;
        loop {
            if let Some(ancestor) = self.pipelines.get(&ancestor_id) &&
                let Some(browsing_context) =
                    self.browsing_contexts.get(&ancestor.browsing_context_id) &&
                browsing_context.pipeline_id == ancestor_id
            {
                if let Some(parent_pipeline_id) = browsing_context.parent_pipeline_id {
                    ancestor_id = parent_pipeline_id;
                    continue;
                } else {
                    return DocumentActivity::FullyActive;
                }
            }
            if pipeline_id == ancestor_id {
                return DocumentActivity::Inactive;
            } else {
                return DocumentActivity::Active;
            }
        }
    }

    /// Set the current activity of a pipeline.
    #[servo_tracing::instrument(skip_all)]
    fn set_activity(&self, pipeline_id: PipelineId, activity: DocumentActivity) {
        debug!("{}: Setting activity to {:?}", pipeline_id, activity);
        if let Some(pipeline) = self.pipelines.get(&pipeline_id) {
            pipeline.set_activity(activity);
            let child_activity = if activity == DocumentActivity::Inactive {
                DocumentActivity::Active
            } else {
                activity
            };
            for child_id in &pipeline.children {
                if let Some(child) = self.browsing_contexts.get(child_id) {
                    self.set_activity(child.pipeline_id, child_activity);
                }
            }
        }
    }

    /// Update the current activity of a pipeline.
    #[servo_tracing::instrument(skip_all)]
    fn update_activity(&self, pipeline_id: PipelineId) {
        self.set_activity(pipeline_id, self.get_activity(pipeline_id));
    }

    /// Handle updating the size of a browsing context.
    /// This notifies every pipeline in the context of the new size.
    #[servo_tracing::instrument(skip_all)]
    fn resize_browsing_context(
        &mut self,
        webview_id: WebViewId,
        new_viewport_details: ViewportDetails,
        size_type: WindowSizeType,
        browsing_context_id: BrowsingContextId,
    ) {
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            warn!("Resizing browsing context for unkown WebView: {webview_id:?}");
            return;
        };

        if let Some(browsing_context) = self.browsing_contexts.get_mut(&browsing_context_id) {
            browsing_context.viewport_details = new_viewport_details;
            // Send Resize (or ResizeInactive) messages to each pipeline in the frame tree.
            let pipeline_id = browsing_context.pipeline_id;
            let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
                return warn!("{}: Resized after closing", pipeline_id);
            };
            let _ = pipeline.event_loop.send(ScriptThreadMessage::Resize(
                pipeline.id,
                new_viewport_details,
                size_type,
            ));
            let pipeline_ids = browsing_context
                .pipelines
                .iter()
                .filter(|pipeline_id| **pipeline_id != pipeline.id);
            for id in pipeline_ids {
                if let Some(pipeline) = self.pipelines.get(id) {
                    let _ = pipeline
                        .event_loop
                        .send(ScriptThreadMessage::ResizeInactive(
                            pipeline.id,
                            new_viewport_details,
                        ));
                }
            }
        } else {
            webview.add_viewport_details(browsing_context_id, new_viewport_details);
        }

        // Send resize message to any pending pipelines that aren't loaded yet.
        for change in &webview.pending_changes {
            let pipeline_id = change.new_pipeline_id;
            let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
                warn!("Pending pipeline is closed: {pipeline_id}");
                continue;
            };
            if pipeline.browsing_context_id == browsing_context_id {
                let _ = pipeline.event_loop.send(ScriptThreadMessage::Resize(
                    pipeline.id,
                    new_viewport_details,
                    size_type,
                ));
            }
        }
    }

    /// Handle theme change events from the embedder and forward them to all appropriate `ScriptThread`s.
    #[servo_tracing::instrument(skip_all)]
    fn handle_theme_change(&mut self, webview_id: WebViewId, theme: Theme) {
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            warn!("Received theme change request for unknown WebViewId: {webview_id:?}");
            return;
        };
        if !webview.set_theme(theme) {
            return;
        }
        let state = webview.state();
        for event_loop in self.event_loops() {
            if let Err(error) =
                event_loop.send(ScriptThreadMessage::UpdateWebViewState(state.clone()))
            {
                warn!(
                    "Sending to closed event loop ({:?}): {error}",
                    event_loop.id()
                );
            }
        }
    }

    // Handle switching from fullscreen mode
    #[servo_tracing::instrument(skip_all)]
    fn switch_fullscreen_mode(&mut self, browsing_context_id: BrowsingContextId) {
        if let Some(browsing_context) = self.browsing_contexts.get(&browsing_context_id) {
            let pipeline_id = browsing_context.pipeline_id;
            let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
                return warn!("{pipeline_id}: Switched from fullscreen mode after closing",);
            };
            let _ = pipeline
                .event_loop
                .send(ScriptThreadMessage::ExitFullScreen(pipeline.id));
        }
    }

    // Close and return the browsing context with the given id (and its children), if it exists.
    #[servo_tracing::instrument(skip_all)]
    fn close_browsing_context(
        &mut self,
        webview_id: WebViewId,
        browsing_context_id: BrowsingContextId,
    ) -> Option<BrowsingContext> {
        debug!("{}: Closing", browsing_context_id);

        self.close_browsing_context_children(
            webview_id,
            browsing_context_id,
            DiscardBrowsingContext::Yes,
        );

        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            warn!("Closing BrowsingContext in unknown WebView: {webview_id:?}");
            return self.browsing_contexts.remove(&browsing_context_id);
        };

        webview.close_browsing_context(browsing_context_id);
        self.asked_frame_loads.remove(&browsing_context_id);
        // The states of the tab itself go when its web view is removed.
        if browsing_context_id != BrowsingContextId::from(webview_id) {
            let is_private = webview.is_private;
            let gone = webview.kept_history_states.drop_frame(browsing_context_id);
            self.delete_history_states(is_private, gone);
        }

        let Some(browsing_context) = self.browsing_contexts.remove(&browsing_context_id) else {
            warn!("fn close_browsing_context: {browsing_context_id}: Closing twice");
            return None;
        };
        self.prune_kept_history_states(webview_id);
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return Some(browsing_context);
        };

        if let Some(parent_pipeline_id) = browsing_context.parent_pipeline_id {
            match self.pipelines.get_mut(&parent_pipeline_id) {
                None => {
                    warn!("{parent_pipeline_id}: Child closed after parent");
                },
                Some(parent_pipeline) => {
                    parent_pipeline.remove_child(browsing_context_id);

                    // If `browsing_context_id` has focus, focus the parent browsing context
                    if webview.focused_browsing_context_id == browsing_context_id {
                        trace!(
                            "About-to-be-closed browsing context {} is currently focused, so \
                                focusing its parent {}",
                            browsing_context_id, parent_pipeline.browsing_context_id
                        );
                        webview.focused_browsing_context_id = parent_pipeline.browsing_context_id;
                    }

                    // A pointer that was over it is over its parent now, which is told when
                    // the pointer leaves the window.
                    if webview.hovered_browsing_context_id == Some(browsing_context_id) {
                        webview.hovered_browsing_context_id =
                            Some(parent_pipeline.browsing_context_id);
                    }
                },
            };
        }

        self.tell_group_that_a_context_is_closed(webview_id, browsing_context_id);

        debug!("{}: Closed", browsing_context_id);
        Some(browsing_context)
    }

    /// Tell every event loop of the tab's browsing context group that its handles to
    /// `browsing_context_id` are no use. Without this a `WindowProxy` for a frame of another
    /// thread would stay after its frame. For a tab that was opened with `noopener`, the event
    /// loop of its blank page is told too: the opener's, which is not in the tab's group.
    fn tell_group_that_a_context_is_closed(
        &self,
        webview_id: WebViewId,
        browsing_context_id: BrowsingContextId,
    ) {
        // Every event loop ends now.
        if self.shutting_down {
            return;
        }
        let blank_event_loop = self
            .webviews
            .get(&webview_id)
            .and_then(|webview| webview.opened_with_noopener.as_ref())
            .and_then(|opened| opened.blank_event_loop.upgrade());
        let of_the_group = self
            .pipelines
            .values()
            .filter(|pipeline| self.tabs_share_group(webview_id, pipeline.webview_id))
            .map(|pipeline| &pipeline.event_loop);
        let mut told = FxHashSet::default();
        for event_loop in of_the_group.chain(&blank_event_loop) {
            if !told.insert(event_loop.id()) {
                continue;
            }
            if let Err(error) = event_loop.send(ScriptThreadMessage::BrowsingContextClosed(
                webview_id,
                browsing_context_id,
            )) {
                debug!("Could not tell an event loop that a frame or tab is closed ({error}).");
            }
        }
    }

    // Close the children of a browsing context
    #[servo_tracing::instrument(skip_all)]
    fn close_browsing_context_children(
        &mut self,
        webview_id: WebViewId,
        browsing_context_id: BrowsingContextId,
        dbc: DiscardBrowsingContext,
    ) {
        debug!("{}: Closing browsing context children", browsing_context_id);

        // Store information about the pipelines to be closed. Then close the
        // pipelines, before removing ourself from the browsing_contexts hash map. This
        // ordering is vital - so that if close_pipeline() ends up closing
        // any child browsing contexts, they can be removed from the parent browsing context correctly.
        let mut pipelines_to_close: Vec<_> = {
            let Some(webview) = self.webviews.get(&webview_id) else {
                return warn!(
                    "Couldnot find WebView for closing browsing context id: {webview_id:?}"
                );
            };
            webview
                .pending_changes
                .iter()
                .filter(|change| change.browsing_context_id == browsing_context_id)
                .map(|change| change.new_pipeline_id)
                .collect()
        };

        if let Some(browsing_context) = self.browsing_contexts.get(&browsing_context_id) {
            pipelines_to_close.extend(&browsing_context.pipelines)
        }

        for pipeline_id in pipelines_to_close {
            self.close_pipeline(pipeline_id, dbc);
        }

        debug!("{}: Closed browsing context children", browsing_context_id);
    }

    /// A new document takes the place of `replaced` on the entry that is shown. If it is
    /// another document, and not the same one loaded again, the other entries of the old one
    /// stay with it: returns what loads it again for them.
    fn load_data_for_entries_left_behind(
        &self,
        replaced: &NeedsToReload,
        new_pipeline_id: PipelineId,
    ) -> Option<LoadData> {
        let new_pipeline = self.pipelines.get(&new_pipeline_id)?;
        // History, and the page shown for a crash, load a page that is gone. Reload does so
        // with one that is there.
        let (load_data, loaded_again) = match *replaced {
            NeedsToReload::No(pipeline_id) => {
                let load_data = self.refresh_load_data(pipeline_id)?;
                // The answer to a form, sent with the button of the notice, is that answer again.
                let sent_again = load_data.shows_resubmission_notice() &&
                    new_pipeline.load_data.form_post.is_some();
                let reloaded = new_pipeline.load_data.reload_navigation;
                (load_data, reloaded || sent_again)
            },
            NeedsToReload::Yes(_, ref load_data) => (load_data.clone(), true),
        };
        // Also a page that is loaded again is another one, if a redirect led elsewhere.
        if loaded_again && load_data.url.can_be_rewritten_to(new_pipeline.url()) {
            return None;
        }
        // Nothing is sent a second time without the person.
        Some(load_data.for_loading_again())
    }

    /// Returns the [LoadData] associated with the given pipeline if it exists,
    /// containing the most recent URL associated with the given pipeline. A `srcdoc` frame's
    /// page keeps the address it was made at when only a fragment was added to it: at any
    /// other address than `about:srcdoc` itself, its text is not parsed.
    fn refresh_load_data(&self, pipeline_id: PipelineId) -> Option<LoadData> {
        self.pipelines.get(&pipeline_id).map(|pipeline| {
            let mut load_data = pipeline.load_data.clone();
            if load_data.url.as_str() != "about:srcdoc" || !pipeline.url().matches_about_srcdoc() {
                load_data.url = pipeline.url().clone();
            }
            load_data
        })
    }

    /// Send the form of the page that says it has to be sent again, because the person pressed
    /// its button. The answer takes the place of that page in the history.
    #[servo_tracing::instrument(skip_all)]
    fn handle_resend_form(&mut self, webview_id: WebViewId, pipeline_id: PipelineId) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return warn!("{pipeline_id}: Form sent again after closure");
        };
        let browsing_context_id = pipeline.browsing_context_id;
        let Some(context) = self.browsing_contexts.get(&browsing_context_id) else {
            return warn!("{pipeline_id}: Form sent again in a closed frame");
        };
        // Only the notice that is shown may ask, and only the one of a tab: the page around a
        // frame decides what of it is seen, and could get the press by a trick.
        if context.pipeline_id != pipeline_id ||
            context.parent_pipeline_id.is_some() ||
            !pipeline.load_data.resubmission_notice
        {
            return warn!("{pipeline_id}: Asked to send a form that no notice stands for");
        }
        // One press sends the form once: not again while the answer is on the way.
        let asked_by = LoadAskedBy::Page(Some(pipeline_id));
        if self.webviews.get(&webview_id).is_some_and(|webview| {
            webview.pending_changes.iter().any(|change| {
                change.browsing_context_id == browsing_context_id && change.asked_by == asked_by
            })
        }) {
            return;
        }
        let target_snapshot_params = context.target_snapshot_params;
        let mut load_data = pipeline.load_data.clone();
        let Some(form_post) = load_data.form_post.clone() else {
            return;
        };
        load_data.url = form_post.url;
        load_data.resubmission_notice = false;
        load_data.history_navigation = false;
        load_data.reload_navigation = false;
        load_data.has_transient_activation = true;
        load_data.creator_pipeline_id = Some(pipeline_id);
        // `load_url` adds what the window that holds the page has now.
        load_data.creation_sandboxing_flag_set = SandboxingFlagSet::empty();
        // As any load that a page asks for: the embedder is asked, one at a time.
        self.schedule_navigation(
            webview_id,
            pipeline_id,
            load_data,
            NavigationHistoryBehavior::Replace,
            target_snapshot_params,
        );
    }

    /// History may load the page `pipeline_id`, which is let go, again: with the state that
    /// it has now, and on the entry that it is on now.
    fn keep_state_of_let_go(&mut self, webview_id: WebViewId, pipeline_id: PipelineId) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        webview
            .kept_entry_scrolls
            .let_go(pipeline_id, pipeline.history_entry_key);
        if let Some(state) = pipeline.history_state_id {
            webview.kept_history_states.let_go(pipeline_id, state);
        }
    }

    // Discard the pipeline for a given document, udpdate the joint session history.
    #[servo_tracing::instrument(skip_all)]
    fn handle_discard_document(
        &mut self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        // The page says so because it was told to unload, not because it is destroyed.
        left: bool,
    ) {
        let Some(load_data) = self.load_data_to_load_again(pipeline_id) else {
            return warn!("{}: Discarding closed pipeline", pipeline_id);
        };
        match self.webviews.get_mut(&webview_id) {
            Some(webview) => {
                webview.session_history.replace_reloader(
                    NeedsToReload::No(pipeline_id),
                    NeedsToReload::Yes(pipeline_id, load_data),
                );
            },
            None => {
                return warn!("{pipeline_id}: Discarding after closure of {webview_id}",);
            },
        };
        self.keep_state_of_let_go(webview_id, pipeline_id);
        // A page that was left and says so only now may be shown again: the history went back
        // to it in the meantime. It is loaded again (issue #1619). It is not closed here, so
        // that the tab does not stand on a closed page until the answer comes: the page that
        // takes its place has it told to unload again, and it is closed then.
        if left && let Some(browsing_context_id) = self.shown_in(pipeline_id) {
            self.load_again_unless_on_its_way(webview_id, browsing_context_id, pipeline_id);
            return;
        }
        // A page that closes itself asks for this before it asks for its tab to be closed.
        // Frames that were told before are not told again.
        self.hide_frames(pipeline_id);
        self.close_pipeline(pipeline_id, DiscardBrowsingContext::No);
    }

    /// The browsing context that shows the page `pipeline_id`, if one does.
    fn shown_in(&self, pipeline_id: PipelineId) -> Option<BrowsingContextId> {
        let browsing_context_id = self.pipelines.get(&pipeline_id)?.browsing_context_id;
        (self
            .browsing_contexts
            .get(&browsing_context_id)?
            .pipeline_id ==
            pipeline_id)
            .then_some(browsing_context_id)
    }

    /// Loads the shown page `pipeline_id` again, as if it were gone back to now. Not where
    /// another page is already on its way there: that one takes its place.
    fn load_again_unless_on_its_way(
        &mut self,
        webview_id: WebViewId,
        browsing_context_id: BrowsingContextId,
        pipeline_id: PipelineId,
    ) {
        let another_on_its_way = self.webviews.get(&webview_id).is_none_or(|webview| {
            webview
                .pending_changes
                .iter()
                .any(|change| change.browsing_context_id == browsing_context_id)
        });
        if another_on_its_way {
            return;
        }
        if let Some(load_data) = self.load_data_to_load_again(pipeline_id) {
            let history_state_id = self
                .pipelines
                .get(&pipeline_id)
                .and_then(|pipeline| pipeline.history_state_id);
            self.activate_history_entry_in_browsing_context(
                browsing_context_id,
                NeedsToReload::Yes(pipeline_id, load_data),
                history_state_id,
            );
        }
    }

    /// Discards the top-level page above the frame `pipeline_id`, as `handle_discard_document`
    /// does, if `left_page_to_discard` allows it.
    #[servo_tracing::instrument(skip_all)]
    fn handle_discard_left_page(&mut self, webview_id: WebViewId, pipeline_id: PipelineId) {
        let Some(webview) = self.webviews.get(&webview_id) else {
            return warn!("{pipeline_id}: Discarding after closure of {webview_id}");
        };
        let context_of = |id: PipelineId| {
            self.pipelines
                .get(&id)
                .and_then(|pipeline| self.browsing_contexts.get(&pipeline.browsing_context_id))
        };
        let top = left_page_to_discard(
            pipeline_id,
            webview_id,
            |id| self.pipelines.get(&id).map(|pipeline| pipeline.webview_id),
            |id| context_of(id)?.parent_pipeline_id,
            |id| context_of(id).map(|context| context.pipeline_id),
            webview
                .pending_changes
                .iter()
                .map(|change| change.new_pipeline_id),
            |id| {
                self.pipelines
                    .get(&id)
                    .is_some_and(|pipeline| pipeline.load_data.method.as_str() == "GET")
            },
        );
        if let Some(top) = top {
            // The page is away, so it is not shown again.
            self.handle_discard_document(webview_id, top, false);
        }
    }

    /// Tells the frames of a page that is left or closed, on every level, the innermost first.
    /// Nothing is waited for: a frame whose process does not answer holds nothing up. Between
    /// processes there is therefore no order.
    #[servo_tracing::instrument(skip_all)]
    fn hide_frames(&self, pipeline_id: PipelineId) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };
        let left = LeftPage {
            browsing_context_id: pipeline.browsing_context_id,
            pipeline_id,
        };
        self.hide_frames_of(pipeline, left);
    }

    /// Tells the script threads that hold pages of a web view that the embedder closes, before
    /// any of those pages hears of it: their synchronous requests are bounded from now on.
    fn tell_event_loops_of_closed_tab(&self, webview_id: WebViewId) {
        let mut told = FxHashSet::default();
        for pipeline in self.pipelines.values() {
            if pipeline.webview_id == webview_id && told.insert(pipeline.event_loop.id()) {
                let _ = pipeline
                    .event_loop
                    .send(ScriptThreadMessage::CloseTab(webview_id));
            }
        }
    }

    /// Fires `beforeunload` in the page of a web view that the embedder closes, and then in its
    /// frames. Nothing waits for an answer.
    fn fire_beforeunload_in_closed_page(&self, webview_id: WebViewId) {
        let Some(page) = self
            .browsing_contexts
            .get(&BrowsingContextId::from(webview_id))
            .and_then(|context| self.pipelines.get(&context.pipeline_id))
        else {
            return;
        };
        let _ = page
            .event_loop
            .send(ScriptThreadMessage::FireBeforeUnload(page.id));
        self.fire_beforeunload_below(page, None);
    }

    /// Fires `beforeunload` in the frames of `pipeline_id` that its script thread has not
    /// already told, which are those of other threads and all the frames below them.
    fn fire_beforeunload_in_frames(&self, pipeline_id: PipelineId) {
        // The message comes from a content process. A page in the history is frozen, and
        // neither it nor another process may make its frames run script.
        if self.get_activity(pipeline_id) != DocumentActivity::FullyActive {
            return;
        }
        if let Some(pipeline) = self.pipelines.get(&pipeline_id) {
            self.fire_beforeunload_below(pipeline, Some(pipeline.event_loop.id()));
        }
    }

    /// The frames of `pipeline` in tree order. Those reached through frames of the thread
    /// `told` alone have had the event.
    fn fire_beforeunload_below(&self, pipeline: &Pipeline, told: Option<ScriptEventLoopId>) {
        for browsing_context_id in &pipeline.children {
            let Some(frame) = self
                .browsing_contexts
                .get(browsing_context_id)
                .and_then(|context| self.pipelines.get(&context.pipeline_id))
            else {
                continue;
            };
            if told == Some(frame.event_loop.id()) {
                self.fire_beforeunload_below(frame, told);
            } else {
                let _ = frame
                    .event_loop
                    .send(ScriptThreadMessage::FireBeforeUnload(frame.id));
                self.fire_beforeunload_below(frame, None);
            }
        }
    }

    /// [`Self::hide_frames`] for the frames of `pipeline`, which is `left` or one of its frames.
    fn hide_frames_of(&self, pipeline: &Pipeline, left: LeftPage) {
        for browsing_context_id in &pipeline.children {
            let Some(context) = self.browsing_contexts.get(browsing_context_id) else {
                continue;
            };
            let Some(frame) = self.pipelines.get(&context.pipeline_id) else {
                continue;
            };
            self.hide_frames_of(frame, left);
            let _ = frame
                .event_loop
                .send(ScriptThreadMessage::HidePage(frame.id, left));
        }
    }

    /// Send a message to script requesting the document associated with this pipeline runs the 'unload' algorithm.
    #[servo_tracing::instrument(skip_all)]
    fn unload_document(&mut self, pipeline_id: PipelineId) {
        self.hide_frames(pipeline_id);
        self.pages_left += 1;
        if let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) {
            pipeline.left_at = Some(self.pages_left);
            // Left before it was put back where the one before it was: that place stays.
            if let Some(place) = pipeline.scroll_to_restore &&
                let Some(webview) = self.webviews.get_mut(&pipeline.webview_id)
            {
                webview.left_scroll_positions.insert(pipeline_id, place);
                webview.unrestored_scroll.insert(pipeline_id);
            }
            pipeline.set_has_active_document(false);
            let _ = pipeline
                .event_loop
                .send(ScriptThreadMessage::UnloadDocument(pipeline_id));
        }
    }

    // Close all pipelines at and beneath a given browsing context
    #[servo_tracing::instrument(skip_all)]
    fn close_pipeline(&mut self, pipeline_id: PipelineId, dbc: DiscardBrowsingContext) {
        debug!("{}: Closing", pipeline_id);
        self.reloads_asked_for.remove(&pipeline_id);
        self.stopping.remove(&pipeline_id);

        // Sever connection to browsing context
        let Some((webview_id, browsing_context_id)) = self
            .pipelines
            .get(&pipeline_id)
            .map(|pipeline| (pipeline.webview_id, pipeline.browsing_context_id))
        else {
            return warn!("Tried closing unknown pipeline: {pipeline_id:?}");
        };

        if let Some(browsing_context) = self.browsing_contexts.get_mut(&browsing_context_id) {
            browsing_context.pipelines.remove(&pipeline_id);
        }

        // Store information about the browsing contexts to be closed. Then close the
        // browsing contexts, before removing ourself from the pipelines hash map. This
        // ordering is vital - so that if close_browsing_context() ends up closing
        // any child pipelines, they can be removed from the parent pipeline correctly.
        let browsing_contexts_to_close = {
            let mut browsing_contexts_to_close = vec![];

            if let Some(pipeline) = self.pipelines.get(&pipeline_id) {
                browsing_contexts_to_close.extend_from_slice(&pipeline.children);
            }

            browsing_contexts_to_close
        };

        // Remove any child browsing contexts
        for child_browsing_context in &browsing_contexts_to_close {
            self.close_browsing_context(webview_id, *child_browsing_context);
        }

        // The page holds no lock from now on, also if it is busy and releases late.
        self.release_screen_wake_lock(pipeline_id);

        // Storage hears of this at once: what is asked next may need the site's room.
        if let Some(pipeline) = self.pipelines.get_mut(&pipeline_id) {
            pipeline.left_its_tab = true;
            let is_private = pipeline.event_loop.is_private();
            self.tell_storage_of_tabs(is_private);
        }

        // Note, we don't remove the pipeline now, we wait for the message to come back from
        // the pipeline.
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return warn!("fn close_pipeline: {pipeline_id}: Closing twice");
        };
        third_party::page_is_gone(pipeline_id);

        // The page has left its tab, also if its process never says that it has exited.
        self.tell_processes_that_a_page_left_its_tab(pipeline);
        // A process that never says so, and has no other page, is ended after a while.
        pipeline.event_loop.closing_pipeline(pipeline_id);

        // Inform script and paint that this pipeline has exited.
        if !pipeline.send_exit_message_to_script(dbc) {
            // The pipeline is now unreachable, so we should consider it gone. We should
            // not try to send any subsequent messages to this pipeline. all() here ensures
            // that `Paint` cleans up the pipeline display immediately without waiting for
            // confirmation from the event loop.
            self.handle_pipeline_exited(pipeline_id, PipelineExitSource::all());
        }

        // Remove this pipeline from pending changes if it hasn't loaded yet.
        if let Some(webview) = self.webviews.get_mut(&webview_id) {
            webview.remove_pending_change_for_pipeline(pipeline_id);
            webview.send_screenshot_readiness_requests_to_pipelines(
                &self.browsing_contexts,
                &self.pipelines,
            );
            webview.handle_screenshot_readiness_response(
                pipeline_id,
                ScreenshotReadinessResponse::NoLongerActive,
                &self.paint_proxy,
            );
        }

        debug!("{}: Closed", pipeline_id);
    }

    // Randomly close a pipeline -if --random-pipeline-closure-probability is set
    fn maybe_close_random_pipeline(&mut self) {
        match self.random_pipeline_closure {
            Some((ref mut rng, probability)) => {
                if probability <= rng.random::<f32>() {
                    return;
                }
            },
            _ => return,
        };
        // In order to get repeatability, we sort the pipeline ids.
        let mut pipeline_ids: Vec<&PipelineId> = self.pipelines.keys().collect();
        pipeline_ids.sort_unstable();
        if let Some((ref mut rng, probability)) = self.random_pipeline_closure &&
            let Some(pipeline_id) = pipeline_ids.choose(rng) &&
            let Some(pipeline) = self.pipelines.get(pipeline_id)
        {
            if self
                .webviews
                .values()
                .any(|webview| webview.pipeline_is_pending(pipeline.id)) &&
                probability <= rng.random::<f32>()
            {
                // We tend not to close pending pipelines, as that almost always
                // results in pipelines being closed early in their lifecycle,
                // and not stressing the constellation as much.
                // https://github.com/servo/servo/issues/18852
                info!("{}: Not closing pending pipeline", pipeline_id);
            } else {
                // Note that we deliberately do not do any of the tidying up
                // associated with closing a pipeline. The constellation should cope!
                warn!("{}: Randomly closing pipeline", pipeline_id);
                pipeline.send_exit_message_to_script(DiscardBrowsingContext::No);
            }
        }
    }

    /// Convert a browsing context to a tree of active pipeline ids, for sending to `Paint`.
    #[servo_tracing::instrument(skip_all)]
    fn browsing_context_to_sendable(
        &self,
        browsing_context_id: BrowsingContextId,
    ) -> Option<SendableFrameTree> {
        self.browsing_contexts
            .get(&browsing_context_id)
            .and_then(|browsing_context| {
                self.pipelines
                    .get(&browsing_context.pipeline_id)
                    .map(|pipeline| {
                        let mut frame_tree = SendableFrameTree {
                            pipeline: pipeline.to_sendable(),
                            children: vec![],
                        };

                        for child_browsing_context_id in &pipeline.children {
                            if let Some(child) =
                                self.browsing_context_to_sendable(*child_browsing_context_id)
                            {
                                frame_tree.children.push(child);
                            }
                        }

                        frame_tree
                    })
            })
    }

    /// Where `pipeline_id` is in its web view, for [`belongs_to_its_tab`].
    fn place_in_tab(&self, pipeline_id: PipelineId) -> Option<Place> {
        let pipeline = self.pipelines.get(&pipeline_id)?;
        let browsing_context = self.browsing_contexts.get(&pipeline.browsing_context_id);
        // `close_pipeline` takes a page out of `pipelines`, and the browsing context may go on
        // naming it as its current one until another page is there (after a crash, for example).
        if let Some(browsing_context) = browsing_context &&
            browsing_context.pipeline_id == pipeline_id &&
            browsing_context.pipelines.contains(&pipeline_id)
        {
            return Some(Place {
                standing: Standing::Current,
                parent: browsing_context.parent_pipeline_id,
            });
        }
        let pending_change = self
            .webviews
            .get(&pipeline.webview_id)
            .and_then(|webview| webview.pending_change_for_pipeline(pipeline_id));
        let Some(change) = pending_change else {
            return Some(Place {
                standing: Standing::Past,
                parent: None,
            });
        };
        let parent = match &change.new_browsing_context_info {
            Some(info) => info.parent_pipeline_id,
            None => browsing_context?.parent_pipeline_id,
        };
        Some(Place {
            standing: Standing::Pending,
            parent,
        })
    }

    /// The address of the tab that `pipeline_id` is in (check 45).
    pub(crate) fn tab_page_of(&self, pipeline_id: PipelineId) -> Option<TabPage> {
        self.pipelines.get(&pipeline_id)?.tab_page.clone()
    }

    /// Whether `pipeline_id`, of a process of its own, was asked to close: it makes no new
    /// pages, or its process could keep itself after it was told to end (check 50).
    fn was_asked_to_close(&self, pipeline_id: PipelineId) -> bool {
        self.pipelines
            .get(&pipeline_id)
            .is_some_and(|pipeline| pipeline.event_loop.is_closing_pipeline(pipeline_id))
    }

    /// Whether `pipeline_id` gives its process its web view (docs/design/process-broker.md, check
    /// 42).
    fn belongs_to_its_tab(&self, pipeline_id: PipelineId) -> bool {
        belongs_to_its_tab(pipeline_id, |page| self.place_in_tab(page))
    }

    /// The process of each page of `webview_id`, and the shared worker managers that the page
    /// connected to, hear whether the page belongs to what the web view shows. The requests of a
    /// process are for a web view only while it has such a page (docs/design/process-broker.md,
    /// check 42): a page that stays in the session history does not keep the web view, nor do its
    /// frames, whether they are there or still loading.
    ///
    /// Call it before a page is told that it is active again, so that what the page asks for then
    /// is for its web view.
    ///
    /// A page that the web view no longer shows also loses its screen wake lock here: it is told to
    /// release it, but may be busy, or not do it.
    fn tell_processes_what_the_tab_shows(&mut self, webview_id: WebViewId) {
        for (pipeline_id, pipeline) in &self.pipelines {
            if pipeline.webview_id != webview_id {
                continue;
            }
            if self.belongs_to_its_tab(*pipeline_id) {
                pipeline.event_loop.enter_tab(*pipeline_id);
                #[cfg(feature = "multiprocess")]
                for channels in self.shared_worker_channels.values() {
                    channels.admitted.record.enter_tab(*pipeline_id);
                }
            } else {
                self.tell_processes_that_a_page_left_its_tab(pipeline);
            }
        }

        let left: Vec<PipelineId> = self
            .screen_wake_lock_holders
            .iter()
            .copied()
            .filter(|pipeline_id| !self.belongs_to_its_tab(*pipeline_id))
            .collect();
        for pipeline_id in left {
            self.release_screen_wake_lock(pipeline_id);
        }
    }

    /// `pipeline` is no longer part of what its web view shows: it was left, or closed. Its process
    /// need not confirm it (check 42).
    fn tell_processes_that_a_page_left_its_tab(&self, pipeline: &Pipeline) {
        pipeline.event_loop.leave_tab(pipeline.id);
        #[cfg(feature = "multiprocess")]
        for channels in self.shared_worker_channels.values() {
            channels.admitted.record.leave_tab(pipeline.id);
        }
    }

    /// Whether a page that is made in the page `parent_pipeline_id`, or at the top of its web view,
    /// gives its process the web view (check 42). Ask before the page's process is told of the
    /// page: its first request may be there right after.
    fn a_new_page_belongs_to_its_tab(&self, parent_pipeline_id: Option<PipelineId>) -> bool {
        a_page_made_in_belongs_to_its_tab(parent_pipeline_id, |page| self.place_in_tab(page))
    }

    /// Send the frame tree for the given webview to `Paint`.
    #[servo_tracing::instrument(skip_all)]
    fn set_frame_tree_for_webview(&mut self, webview_id: WebViewId) {
        // Note that this function can panic, due to ipc-channel creation failure.
        // avoiding this panic would require a mechanism for dealing
        // with low-resource scenarios.
        let browsing_context_id = BrowsingContextId::from(webview_id);
        let Some(frame_tree) = self.browsing_context_to_sendable(browsing_context_id) else {
            return;
        };

        let new_pipeline_id = frame_tree.pipeline.id;

        debug!("{}: Sending frame tree", browsing_context_id);
        self.paint_proxy
            .send(PaintMessage::SetFrameTreeForWebView(webview_id, frame_tree));

        self.tell_processes_what_the_tab_shows(webview_id);
        let Some(webview) = self.webviews.get_mut(&webview_id) else {
            return;
        };
        if webview.active_top_level_pipeline_id == Some(new_pipeline_id) {
            return;
        }

        let old_pipeline_id = webview.active_top_level_pipeline_id;
        let old_epoch = webview.active_top_level_pipeline_epoch;
        let new_epoch = old_epoch.next();

        let accessibility_active = webview.accessibility_active;

        webview.active_top_level_pipeline_id = Some(new_pipeline_id);
        webview.active_top_level_pipeline_epoch = new_epoch;

        // Apart from the load status, which can be the same for the new document as for the one
        // before: the embedder hears of each document of the tab here, and once.
        self.embedder_proxy
            .send(EmbedderMsg::NotifyNewDocument(webview_id, new_pipeline_id));

        // The first process hears of the change before the script thread does: the page that
        // is the web view's now may set its title and icon and send the updates of
        // its accessibility tree (with this epoch); the one that was may not
        // (docs/design/process-broker.md, check 26).
        if let Some(old_pipeline) = old_pipeline_id.and_then(|id| self.pipelines.get(&id)) {
            old_pipeline.event_loop.top_level_left(old_pipeline.id);
        }
        if let Some(new_pipeline) = self.pipelines.get(&new_pipeline_id) {
            new_pipeline
                .event_loop
                .top_level_activated(new_pipeline_id, new_epoch);
        }
        self.report_load_status_of_page_shown(webview_id, new_pipeline_id);
        // Deactivate accessibility in the now-inactive top-level document in the WebView.
        // This ensures that the document stops sending tree updates, since they will be
        // discarded in libservo anyway, and also ensures that when accessibility is
        // reactivated, the document sends the whole accessibility tree from scratch.
        if let Some(old_pipeline_id) = old_pipeline_id {
            self.send_message_to_pipeline(
                old_pipeline_id,
                ScriptThreadMessage::SetAccessibilityActive(old_pipeline_id, false, old_epoch),
                "Set accessibility active after closure",
            );
        }

        // Forward activation to layout for the active top-level document in the WebView.
        // There are two sites like this; this is the navigation (or bfcache traversal) site.
        self.send_message_to_pipeline(
            new_pipeline_id,
            ScriptThreadMessage::SetAccessibilityActive(
                new_pipeline_id,
                accessibility_active,
                new_epoch,
            ),
            "Set accessibility active after closure",
        );
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_media_session_action_msg(&mut self, action: MediaSessionActionType) {
        if let Some(media_session_pipeline_id) = self.active_media_session {
            self.send_message_to_pipeline(
                media_session_pipeline_id,
                ScriptThreadMessage::MediaSessionAction(media_session_pipeline_id, action),
                "Got media session action request after closure",
            );
        } else {
            error!("Got a media session action but no active media session is registered");
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_set_scroll_states(&self, pipeline_id: PipelineId, scroll_states: ScrollStateUpdate) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            warn!("Discarding scroll offset update for unknown pipeline");
            return;
        };
        if let Err(error) = pipeline
            .event_loop
            .send(ScriptThreadMessage::SetScrollStates(
                pipeline_id,
                scroll_states,
            ))
        {
            warn!("Could not send scroll offsets to pipeline: {pipeline_id:?}: {error:?}");
        }
    }

    fn handle_set_scroll_bar_held(&self, pipeline_id: PipelineId, held: bool) {
        // A pipeline that has gone has no lists to build.
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };
        if let Err(error) = pipeline
            .event_loop
            .send(ScriptThreadMessage::SetScrollBarHeld(pipeline_id, held))
        {
            warn!("Could not tell {pipeline_id:?} of its scroll bar: {error:?}");
        }
    }

    #[servo_tracing::instrument(skip_all)]
    fn handle_paint_metric(&mut self, pipeline_id: PipelineId, event: PaintMetricEvent) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            warn!("Discarding paint metric event for unknown pipeline");
            return;
        };
        if let Err(error) = pipeline
            .event_loop
            .send(ScriptThreadMessage::PaintMetric(pipeline_id, event))
        {
            warn!("Could not send paint metric event to pipeline: {pipeline_id:?}: {error:?}");
        }
    }

    fn create_canvas_paint_thread(
        &self,
    ) -> Option<(Sender<ConstellationCanvasMsg>, GenericSender<CanvasMsg>)> {
        CanvasPaintThread::start(
            self.paint_proxy.cross_process_paint_api.clone(),
            self.mem_profiler_chan.clone(),
        )
    }

    fn handle_embedder_control_response(
        &mut self,
        id: EmbedderControlId,
        response: EmbedderControlResponse,
        input: Option<InputEventId>,
    ) {
        let pipeline_id = id.pipeline_id;
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            warn!("Not sending embedder control response for unknown pipeline {pipeline_id:?}");
            return;
        };

        // A choice that the user made in a list of the window is an act of theirs on the page
        // that holds the list, like a click on it.
        if let Some(input) = input &&
            let Some(webview) = self.webviews.get_mut(&pipeline.webview_id)
        {
            webview.last_activation = Some((pipeline_id, input));
            self.note_use_by_person(pipeline_id);
        }
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            return;
        };

        // A choice that the user made in a menu of the window may write to the clipboard (copy
        // the address of a link, or a picture): the first process counts it as an act of the user.
        pipeline.event_loop.note_menu_choice(pipeline_id, &response);

        if let Err(error) = pipeline
            .event_loop
            .send(ScriptThreadMessage::EmbedderControlResponse(id, response))
        {
            warn!(
                "Could not send embedder control response to pipeline {pipeline_id:?}: {error:?}"
            );
        }
    }

    fn handle_update_pinch_zoom_infos(
        &self,
        pipeline_id: PipelineId,
        pinch_zoom_infos: PinchZoomInfos,
    ) {
        let Some(pipeline) = self.pipelines.get(&pipeline_id) else {
            warn!("Discarding pinch zoom update for unknown pipeline");
            return;
        };
        if let Err(error) = pipeline
            .event_loop
            .send(ScriptThreadMessage::UpdatePinchZoomInfos(
                pipeline_id,
                pinch_zoom_infos,
            ))
        {
            warn!("Could not send pinch zoom update to pipeline: {pipeline_id:?}: {error:?}");
        }
    }

    #[cfg(feature = "devtools")]
    pub(crate) fn script_to_devtools_callback(
        &self,
    ) -> Option<GenericCallback<ScriptToDevtoolsControlMsg>> {
        self.script_to_devtools_callback
            .get_or_init(|| {
                let forward = self.forward_to_devtools()?;
                GenericCallback::new(forward)
                    .inspect_err(|error| {
                        error!("Could not create Devtools communication channel: {error}")
                    })
                    .ok()
            })
            .clone()
    }

    /// As [`script_to_devtools_callback`](Self::script_to_devtools_callback), for a content
    /// process: a channel of its own, in the group of the router that is its own (#1450).
    #[cfg(all(feature = "devtools", feature = "multiprocess"))]
    pub(crate) fn process_to_devtools_callback(
        &self,
        record: &Arc<preck_broker::ProcessRecord>,
    ) -> Option<GenericCallback<ScriptToDevtoolsControlMsg>> {
        let forward = self.forward_to_devtools()?;
        preck_broker::admit_callback(record, forward)
            .inspect_err(|error| error!("Could not create Devtools communication channel: {error}"))
            .ok()
    }

    /// What the router does with a message to the developer tools, if there are any.
    #[cfg(feature = "devtools")]
    fn forward_to_devtools(
        &self,
    ) -> Option<
        impl FnMut(Result<ScriptToDevtoolsControlMsg, SendError>) + Send + 'static + use<STF, SWF>,
    > {
        let devtools_sender = self.devtools_sender.clone()?;
        Some(move |message| match message {
            Err(error) => error!("Cast to ScriptToDevtoolsControlMsg failed ({error})."),
            Ok(message) => {
                if let Err(error) = devtools_sender.send(DevtoolsControlMsg::FromScript(message)) {
                    warn!("Sending to devtools failed ({error:?})")
                }
            },
        })
    }

    /// Tells every process that runs scripts. Nothing says what is kept there, and nothing comes back.
    fn handle_forget_read_scripts(&self) {
        for event_loop in self.event_loops() {
            if let Err(error) = event_loop.send(ScriptThreadMessage::ForgetReadScripts) {
                warn!("Could not tell an event loop to forget the scripts it read: {error}");
            }
        }
        for manager in self.shared_worker_managers.values() {
            if let Err(error) = manager
                .sender
                .send(SharedWorkerManagerMessage::ForgetReadScripts)
            {
                warn!("Could not tell shared workers to forget the scripts they read: {error}");
            }
        }
        for manager in self.sw_managers.values() {
            if let Err(error) = manager.sender.send(ServiceWorkerMsg::ForgetReadScripts) {
                warn!("Could not tell service workers to forget the scripts they read: {error}");
            }
        }
    }

    fn handle_set_network_online_state(&mut self, online: bool) {
        let previously_online = std::mem::replace(&mut self.online, online);
        if previously_online == online {
            return;
        }

        for manager in self.shared_worker_managers.values() {
            if let Err(error) = manager
                .sender
                .send(SharedWorkerManagerMessage::SetNetworkOnlineState(online))
            {
                warn!("Failed to update SharedWorker network state: {error}");
            }
        }

        for event_loop in self.event_loops() {
            if let Err(error) = event_loop.send(ScriptThreadMessage::SetNetworkOnlineState(online))
            {
                error!("Could not send network online state to event loop: {error}");
            }
        }

        for service_worker_manager in self.sw_managers.values() {
            if let Err(error) = service_worker_manager
                .sender
                .send(ServiceWorkerMsg::SetNetworkOnlineState(online))
            {
                error!("Could not send network online state to service worker: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, Instant};

    use servo_base::generic_channel;

    use super::wait_for_exit;

    /// #2903: a storage thread that never answers does not hold up the quit.
    #[test]
    fn a_thread_that_does_not_answer_is_waited_for_until_the_deadline() {
        // Before the first channel, as every test of this crate that makes one.
        crate::event_loop::tests::ipc();
        let limit = Duration::from_millis(200);
        // The sender in the message is still held, as by a thread that stands still.
        let stuck = generic_channel::channel::<()>().unwrap();
        let _held = stuck.0.clone();
        // One that has answered, asked after the deadline.
        let answered = generic_channel::channel::<()>().unwrap();
        answered.0.send(()).unwrap();

        let (done, waited) = crossbeam_channel::bounded(1);
        thread::spawn(move || {
            let start = Instant::now();
            let deadline = start + limit;
            wait_for_exit("stuck", Some(stuck), deadline);
            wait_for_exit("answered", Some(answered), deadline);
            let _ = done.send(start.elapsed());
        });
        let elapsed = waited
            .recv_timeout(Duration::from_secs(10))
            .expect("the quit waits without an end");
        // A channel between processes waits in whole milliseconds, rounded down.
        assert!(elapsed >= limit - Duration::from_millis(10));
    }
}
