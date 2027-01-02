// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A real `Window` on Boa, for the tests of the generated glue (issue 18 of
//! `docs/design/boa-swap/milestone-4.md`, `tests/unit/script/glue.rs`).
//!
//! The generator's own tests (`components/script_bindings/tests/generator_tests`) run the glue against a small set of
//! WebIDL files and a `Window` that does nothing. This makes the one that `script` makes: a `ScriptThread`, and the
//! `Window`, `WindowProxy` and `Document` that it makes for `about:blank` when the constellation asks for a pipeline
//! (`ScriptThread::spawn_pipeline`, the path of a page load that needs no network), with the real
//! `defer_all_exposed_interfaces` of the realm and the real generated `DomTypeHolder` behind every interface.
//!
//! What it is given and what it makes of its own:
//!
//! - **The layout and the image cache are given** (`LayoutFactoryImpl` of `servo-layout` and `ImageCacheFactoryImpl`
//!   of `servo-net`, which `script` does not depend on).
//! - **Every other channel to another thread of the browser is a channel whose other end is kept here**, and nothing
//!   reads it: the embedder, the storage and font services, the profilers. A page for `about:blank` asks
//!   none of them for anything it waits for.
//! - **The network thread's channel is read** by a thread that answers what script waits for when it stores a state
//!   of the history (`pushState`, `replaceState`). It drops every other message.
//! - **The constellation's channel is read** by a thread that answers what script waits for when it asks for the
//!   frames of a window of another script thread: there are none. It drops every other message.
//! - **The engine** starts once in the process (`init`), on the thread that asks first, and stays.
//!
//! [`with_a_window`] runs the test on a thread of its own (`js::dom::testing::on_a_thread_of_its_own`: a heap, a
//! count of DOM objects and, with `gc-stress`, a collection at every allocation) and ends it in order: the script
//! thread is told to exit, as the constellation tells it (`handle_exit_script_thread_msg`: the pipeline's exit,
//! layout shut down, the window's runtime cleared), every handle is dropped, and the thread's shutdown fails the
//! test if a DOM object is still alive.

use std::cell::Cell;
use std::ffi::CString;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use background_hang_monitor_api::{
    BackgroundHangMonitor, BackgroundHangMonitorClone, BackgroundHangMonitorExitSignal,
    BackgroundHangMonitorRegister, HangAnnotation, MonitoredComponentId,
};
use content_security_policy::{CspList, PolicyDisposition, PolicySource};
use embedder_traits::{
    EmbedderMsg, EventLoopWaker, JavaScriptEvaluationError, ScriptToEmbedderChan, ViewportDetails,
};
use euclid::{Scale, Size2D};
use fonts::SystemFontServiceProxySender;
use js::context::JSContext;
use js::dom::PAGE_WORLD;
use js::jsapi::JSObject;
use js::jsval::{BooleanValue, ObjectValue, UndefinedValue};
use js::panic::maybe_resume_unwind;
use js::realm::AutoRealm;
use js::rooted;
use js::rust::{CompileOptionsWrapper, evaluate_script};
use layout_api::LayoutFactory;
use media::WindowGLContext;
use net_traits::image_cache::ImageCacheFactory;
use net_traits::{CoreResourceMsg, ResourceThreads};
use paint_api::CrossProcessPaintApi;
use profile_traits::mem::ProfilerMsg;
/// The interfaces, for [`RealWindow::has_made`].
pub use script_bindings::codegen::PrototypeList;
/// What `docs/design/boa-swap/measure/define_interfaces_real.rs` sets to time the definition of a realm's interfaces
/// inside a page load.
pub use script_bindings::interface::{
    DefinitionPhase, observe_definition_of_all_interfaces as observe_definition,
};
use script_bindings::js::JS_IsExceptionPending;
use script_bindings::principals::realm_principals;
use script_bindings::reflector::DomObject;
use script_traits::{InitialScriptState, NewPipelineInfo, ScriptThreadMessage, WebViewState};
use servo_base::generic_channel::{self, GenericReceiver, GenericSender};
use servo_base::id::{
    BrowsingContextId, MessagePortId, OffscreenCanvasId, PainterId, PipelineId, PipelineNamespace,
    PipelineNamespaceId, PipelineNamespaceRequest, ScriptEventLoopId, WebViewId,
};
use servo_constellation_traits::{
    BlobImpl, LoadData, MessagePortImpl, PortMessageTask, ScriptToConstellationMessage,
    StructuredSerializedData, TargetSnapshotParams, TransferableOffscreenCanvas,
};
use servo_url::{MutableOrigin, ServoUrl};
use storage_traits::StorageThreads;
use storage_traits::cache_storage::CacheStorageThreadMessage;
use storage_traits::client_storage::{ClientStorageThreadMessage, StorageKey};
use storage_traits::indexeddb::IndexedDBThreadMsg;
use storage_traits::webstorage_thread::WebStorageThreadMsg;
use style::thread_state::{self, ThreadState};

use crate::ScriptThread;
use crate::boa::isolated_world::new_isolated_world;
use crate::dom::bindings::codegen::Bindings::DocumentBinding::DocumentMethods;
use crate::dom::bindings::codegen::Bindings::MessagePortBinding::MessagePortMethods;
use crate::dom::bindings::codegen::Bindings::NavigatorBinding::NavigatorMethods;
use crate::dom::bindings::codegen::Bindings::ServiceWorkerContainerBinding::{
    RegistrationOptions, ServiceWorkerContainerMethods,
};
use crate::dom::bindings::codegen::Bindings::WindowBinding::WindowMethods;
use crate::dom::bindings::codegen::UnionTypes::TrustedScriptURLOrUSVString;
use crate::dom::bindings::error::{Error, ErrorToJsval};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::{DOMString, USVString};
use crate::dom::bindings::structuredclone;
use crate::dom::bindings::utils::set_dictionary_property;
use crate::dom::dissimilaroriginwindow::DissimilarOriginWindow;
use crate::dom::document::Document;
use crate::dom::event::{Event, EventBubbles, EventCancelable};
use crate::dom::eventtarget::EventTarget;
use crate::dom::globalscope::GlobalScope;
use crate::dom::messageport::MessagePort;
use crate::dom::promise::Promise;
use crate::dom::window::Window;
use crate::dom::windowproxy::{CreatorBrowsingContextInfo, WindowProxy};
use crate::fetch::body::{FetchedData, run_json_data_algorithm};
use crate::realms::enter_auto_realm;
use crate::scripting::fetching_options::ScriptFetchOptions;
use crate::scripting::script_module::fetch_inline_module_script;

/// Starts the engine the first time it is asked, in the process, as `script::init` does for the browser.
fn start_the_engine() {
    static START: Once = Once::new();
    START.call_once(|| {
        // The engine stays for the rest of the process, like the one that the browser starts in `main`: its
        // handle is in a static that every thread's runtime asks for.
        std::mem::forget(crate::init());
    });
}

/// A hang monitor that watches nothing.
#[derive(Clone)]
struct NoHangMonitor;

impl BackgroundHangMonitorClone for NoHangMonitor {
    fn clone_box(&self) -> Box<dyn BackgroundHangMonitorRegister> {
        Box::new(self.clone())
    }
}

impl BackgroundHangMonitorRegister for NoHangMonitor {
    fn register_component(
        &self,
        _component: MonitoredComponentId,
        _transient_hang_timeout: Duration,
        _permanent_hang_timeout: Duration,
        _exit_signal: Box<dyn BackgroundHangMonitorExitSignal>,
    ) -> Box<dyn BackgroundHangMonitor> {
        Box::new(self.clone())
    }
}

impl BackgroundHangMonitor for NoHangMonitor {
    fn notify_activity(&self, _annotation: HangAnnotation) {}
    fn notify_wait(&self) {}
    fn unregister(&self) {}
}

/// An event loop that nobody wakes.
#[derive(Clone)]
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
    fn wake(&self) {}
}

/// The other ends of the channels that the script thread was given, kept until the test is over so that a send
/// does not fail on a channel nobody holds.
#[allow(dead_code)]
struct Others {
    embedder: crossbeam_channel::Receiver<EmbedderMsg>,
    namespaces: GenericReceiver<PipelineNamespaceRequest>,
    client_storage: GenericReceiver<ClientStorageThreadMessage>,
    indexeddb: GenericReceiver<IndexedDBThreadMsg>,
    web_storage: GenericReceiver<WebStorageThreadMsg>,
    cache_storage: GenericReceiver<CacheStorageThreadMessage>,
    memory_profiler: GenericReceiver<ProfilerMsg>,
    fonts: GenericReceiver<fonts_traits::SystemFontServiceMessage>,
    script_thread: GenericSender<ScriptThreadMessage>,
}

fn channel<T>() -> (GenericSender<T>, GenericReceiver<T>)
where
    T: for<'de> serde::Deserialize<'de> + serde::Serialize,
{
    generic_channel::channel().expect("a channel")
}

/// Answers the questions about frames that script waits for (no frames), until the last sender is dropped.
fn answer_as_the_constellation(
    receiver: GenericReceiver<(WebViewId, PipelineId, ScriptToConstellationMessage)>,
) {
    std::thread::spawn(move || {
        while let Ok((_, _, message)) = receiver.recv() {
            match message {
                ScriptToConstellationMessage::GetChildBrowsingContextId(_, _, reply) => {
                    let _ = reply.send(None);
                },
                ScriptToConstellationMessage::GetChildBrowsingContextCount(_, reply) => {
                    let _ = reply.send(0);
                },
                _ => {},
            }
        }
    });
}

/// Says that a state of the history is stored, which script waits for, until the last sender is dropped.
fn answer_as_the_network(receiver: GenericReceiver<CoreResourceMsg>) {
    std::thread::spawn(move || {
        while let Ok(message) = receiver.recv() {
            if let CoreResourceMsg::SetHistoryState(_, _, stored) = message {
                let _ = stored.send(());
            }
        }
    });
}

/// The state that a `ScriptThread` is made from, and the other ends of its channels.
fn initial_script_state() -> (InitialScriptState, Others) {
    let (namespace_request_sender, namespaces) = channel();
    let (constellation_to_script_sender, constellation_to_script_receiver) = channel();
    let (script_to_constellation_sender, constellation) = channel();
    let (embedder_sender, embedder) = crossbeam_channel::unbounded();
    let (core_thread, resources) = channel();
    let (client_storage_thread, client_storage) = channel();
    let (idb_thread, indexeddb) = channel();
    let (web_storage_thread, web_storage) = channel();
    let (cache_storage_thread, cache_storage) = channel();
    let (memory_profiler, memory_profiler_receiver) = channel();
    let (fonts_sender, fonts) = channel();

    // The sender that stays outside is the one that a constellation would hold: the test keeps it so that the
    // script thread's receiver has a sender until the end.
    let script_thread = constellation_to_script_sender.clone();

    let state = InitialScriptState {
        id: ScriptEventLoopId::new(),
        namespace_request_sender,
        constellation_to_script_sender,
        constellation_to_script_receiver,
        script_to_constellation_sender,
        script_to_embedder_sender: ScriptToEmbedderChan::new(embedder_sender, Box::new(NoWaker)),
        system_font_service: SystemFontServiceProxySender(fonts_sender),
        resource_threads: ResourceThreads::new(core_thread),
        storage_threads: StorageThreads::new(
            client_storage_thread,
            idb_thread,
            web_storage_thread,
            cache_storage_thread,
        ),
        #[cfg(feature = "bluetooth")]
        bluetooth_sender: None,
        time_profiler_sender: profile_traits::time::ProfilerChan(None),
        memory_profiler_sender: profile_traits::mem::ProfilerChan(memory_profiler),
        #[cfg(feature = "devtools")]
        devtools_server_sender: None,
        pipeline_namespace_id: PipelineNamespaceId(2),
        #[cfg(feature = "webgl")]
        webgl_chan: None,
        webxr_registry: None,
        cross_process_paint_api: CrossProcessPaintApi::dummy(),
        player_context: WindowGLContext::inactive(),
        privileged_urls: vec![],
        connection_is_direct: true,
        user_contents_for_manager_id: Default::default(),
        online: true,
        is_private: false,
    };
    answer_as_the_constellation(constellation);
    answer_as_the_network(resources);
    let others = Others {
        embedder,
        namespaces,
        client_storage,
        indexeddb,
        web_storage,
        cache_storage,
        memory_profiler: memory_profiler_receiver,
        fonts,
        script_thread,
    };
    (state, others)
}

/// What a test is given: a real `Window` for `about:blank` and its document, in a script thread of its own, and a
/// context to run script in the window's realm with.
pub struct RealWindow<'a> {
    cx: &'a mut JSContext,
    window: DomRoot<Window>,
    document: DomRoot<Document>,
    /// The world that the scripts of the test run in.
    world: u32,
}

/// An isolated world of a page, which [`RealWindow::add_isolated_world`] made.
#[derive(Clone, Copy)]
pub struct IsolatedWorld(u32);

/// The `WindowProxy` that [`RealWindow::add_remote_window`] made.
pub struct RemoteWindow(DomRoot<WindowProxy>);

/// What an event is fired at ([`RealWindow::fire_trusted_event`]).
pub enum Target<'a> {
    /// The `Window`.
    Window,
    /// The `Document`.
    Document,
    /// The element of the document that has this `id`.
    Element(&'a str),
}

impl RealWindow<'_> {
    /// The context, entered in nothing in particular: a function that needs the window's realm enters it itself.
    pub fn cx(&mut self) -> &mut JSContext {
        self.cx
    }

    /// Makes an isolated world beside the page (`boa/isolated_world.rs`), whose scripts run for the origin of the URL
    /// `origin` and under the content security policy `policy`.
    pub fn add_isolated_world(&mut self, origin: &str, policy: &str) -> IsolatedWorld {
        let origin = ServoUrl::parse(origin).expect("a URL").origin();
        let policy = CspList::parse(policy, PolicySource::Header, PolicyDisposition::Enforce);
        // As the set-up of a page: see `with_a_script_thread`.
        IsolatedWorld(js::dom::without_collecting_at_every_allocation(|| {
            new_isolated_world(self.cx, &self.window, &MutableOrigin::new(origin), policy)
        }))
    }

    /// Runs `f` with the same window and document, where the scripts of the test run in `world`.
    pub fn in_isolated_world<R>(
        &mut self,
        world: IsolatedWorld,
        f: impl FnOnce(&mut RealWindow) -> R,
    ) -> R {
        f(&mut RealWindow {
            cx: &mut *self.cx,
            window: self.window.clone(),
            document: self.document.clone(),
            world: world.0,
        })
    }

    /// Lets listeners of an isolated world run in a debug build, which otherwise stops when one is given the page's
    /// event (row 7 of section 2.3 of `docs/design/extensions.md`, until step B3).
    pub fn leave_listeners_unchecked(&self) {
        js::dom::leave_calls_unchecked();
    }

    /// The global object of the world that the scripts of the test run in. The window keeps it alive.
    fn global_object(&self) -> NonNull<JSObject> {
        js::dom::existing_wrapper(&*self.window, self.world)
            .expect("the window has a global object in this world")
    }

    /// The origin that the scripts of the test run for: the one of the realm's principals.
    pub fn origin_of_the_realm(&mut self) -> String {
        let global = self.global_object();
        let mut realm = AutoRealm::new(self.cx, global);
        realm_principals(&mut realm)
            .expect("the realm has principals")
            .origin()
            .immutable()
            .ascii_serialization()
            .into_owned()
    }

    /// Makes the `WindowProxy` of a browsing context of another script thread, as the script thread does for a
    /// frame of another process (`WindowProxy::new_dissimilar_origin`), and makes it the property `name` of the
    /// window's global object.
    pub fn add_remote_window(&mut self, name: &str) -> RemoteWindow {
        let window = self.window.clone();
        let mut realm = enter_auto_realm(&mut *self.cx, &*window);
        let cx = &mut realm;
        let webview_id = WebViewId::new(PainterId::next());
        let proxy = WindowProxy::new_dissimilar_origin(
            cx,
            window.upcast::<GlobalScope>(),
            BrowsingContextId::from(webview_id),
            webview_id,
            None,
            None,
            CreatorBrowsingContextInfo::from(None, None),
        );
        rooted!(&in(cx) let global = window.reflector().get_jsobject().get());
        rooted!(&in(cx) let value = ObjectValue(proxy.reflector().get_jsobject().get()));
        let name = CString::new(name).expect("no nul");
        set_dictionary_property(cx, global.handle(), &name, value.handle())
            .expect("the property is set");
        RemoteWindow(proxy)
    }

    /// The browsing context of `remote` navigates to a page of this thread: this window.
    pub fn navigate_here(&mut self, remote: &RemoteWindow) {
        remote.0.set_currently_active(self.cx, &self.window);
    }

    /// The browsing context of `remote` navigates to a page of another script thread again.
    pub fn navigate_away(&mut self, remote: &RemoteWindow) {
        remote.0.unset_currently_active(self.cx);
    }

    /// Whether the global of `remote` is a `DissimilarOriginWindow`, as Rust code that asks for it gets it.
    pub fn is_remote(&self, remote: &RemoteWindow) -> bool {
        remote.0.global().is::<DissimilarOriginWindow>()
    }

    /// Whether the members of the prototype object of `interface` are made in this window, by one of them, `member`.
    /// Asking makes none.
    pub fn has_made(&mut self, interface: PrototypeList::ID, member: &str) -> bool {
        let window = self.window.clone();
        let mut realm = enter_auto_realm(&mut *self.cx, &*window);
        js::dom::testing::member_is_made(&mut *realm, interface as u16, member)
    }

    /// The names of the interfaces that this window has made, in the order in which it made them.
    pub fn made_interfaces(&mut self) -> Vec<&'static str> {
        let window = self.window.clone();
        let mut realm = enter_auto_realm(&mut *self.cx, &*window);
        js::dom::testing::made_interfaces(&mut *realm)
            .into_iter()
            .map(PrototypeList::proto_id_to_name)
            .collect()
    }

    /// Performs a microtask checkpoint, which lets go what the script before it used, runs a collection, and
    /// performs a second checkpoint, which queues the tasks of the `FinalizationRegistry`s.
    pub fn collect(&mut self) {
        let global = self.window.upcast::<GlobalScope>();
        global.perform_a_microtask_checkpoint(self.cx);
        js::dom::testing::collect();
        global.perform_a_microtask_checkpoint(self.cx);
    }

    /// Starts, and posts to, a port that the global no longer has: one that was closed and let
    /// go, and one that was sent on. The answer of a shared worker can ask for the start this late.
    pub fn use_ports_that_are_gone(&mut self) {
        let window = self.window.clone();
        let mut realm = enter_auto_realm(&mut *self.cx, &*window);
        let cx = &mut realm.current_realm();
        let global = window.upcast::<GlobalScope>();

        let closed = MessagePort::new(cx, global);
        global.track_message_port(&closed, None);
        let sent_on = MessagePort::new(cx, global);
        global.track_message_port(&sent_on, None);
        // The global keeps its router while it has a port, so that the calls below reach the
        // map of ports, and not a global that manages none.
        let kept = MessagePort::new(cx, global);
        global.track_message_port(&kept, None);
        closed.Close(cx);
        global.perform_a_message_port_garbage_collection_checkpoint();
        global.mark_port_as_transferred(sent_on.message_port_id());

        for port in [&closed, &sent_on] {
            let id = *port.message_port_id();
            assert!(!global.is_managing_port(&id));
            global.start_message_port(cx, &id);
            rooted!(&in(cx) let value = UndefinedValue());
            let data = structuredclone::write(cx, value.handle(), None).expect("written");
            let origin = global.origin().immutable().clone();
            global.post_messageport_msg(id, PortMessageTask { origin, data });
        }
        assert!(global.is_managing_port(kept.message_port_id()));
    }

    /// Whether a call of `serviceWorker.register()` that fails for want of a storage key leaves the call before it
    /// waiting for its result. The page of a test has no storage key; the call before is one that is given a key.
    pub fn register_leaves_the_call_before_it(&mut self) -> bool {
        let window = self.window.clone();
        let mut realm = enter_auto_realm(&mut *self.cx, &*window);
        let cx = &mut realm.current_realm();
        let container = window.Navigator(cx).ServiceWorker(cx);
        let url = ServoUrl::parse("https://example.org/worker.js").expect("a URL");
        let promise = Promise::new_in_realm(cx);
        let storage_key = StorageKey::new(url.origin()).expect("a storage key");
        container.create_and_schedule_unregister_job(cx, storage_key, url.clone(), url, &promise);
        assert_eq!(container.waiting_for_a_test(), 1);
        let registered = container
            .Register(
                cx,
                TrustedScriptURLOrUSVString::USVString(USVString(
                    "https://example.org/worker.js".to_owned(),
                )),
                &RegistrationOptions::empty(),
            )
            .expect("the call returns a promise");
        assert!(registered.is_rejected());
        container.waiting_for_a_test() == 1
    }

    /// Reads a message that fails with an exception in the engine, a value nested too deeply, and gives whether
    /// `structuredclone::read` and `structuredclone::read_or_clear` leave an exception pending.
    ///
    /// # Panics
    /// If one of them reads the message.
    pub fn exceptions_left_by_an_unreadable_message(&mut self) -> (bool, bool) {
        let window = self.window.clone();
        let mut realm = enter_auto_realm(&mut *self.cx, &*window);
        let cx = &mut realm.current_realm();
        // Version 1: tag 18 and the count 1 for each of the sets, one inside the other, and `true`.
        let mut serialized = b"SCLN\x01\0\0\0".to_vec();
        serialized.extend([18, 1, 0, 0, 0].repeat(60_000));
        serialized.push(3);
        let data = || StructuredSerializedData {
            serialized: serialized.clone(),
            ..Default::default()
        };
        rooted!(&in(cx) let mut result = UndefinedValue());
        let global = window.upcast::<GlobalScope>();

        assert!(structuredclone::read(cx, global, data(), result.handle_mut()).is_err());
        let after_read = script_bindings::js::JS_IsExceptionPending(cx);
        script_bindings::js::JS_ClearPendingException(cx);

        assert!(structuredclone::read_or_clear(cx, global, data(), result.handle_mut()).is_err());
        let after_read_or_clear = script_bindings::js::JS_IsExceptionPending(cx);
        (after_read, after_read_or_clear)
    }

    /// Whether `structuredclone::read` reads a message of `true` into this window when the message also has the
    /// table `side_object`: `"ports"`, `"offscreen_canvases"` or `"blobs"` with one entry, `"empty"` for ports and
    /// blobs with none, or no table. A transferred object that the bytes do not name is refused.
    ///
    /// # Panics
    /// If the message is not written, is read as another value, or fails with another error than `DataCloneError`.
    pub fn reads_a_message_that_carries(&mut self, side_object: Option<&str>) -> bool {
        let window = self.window.clone();
        let mut realm = enter_auto_realm(&mut *self.cx, &*window);
        let cx = &mut realm.current_realm();
        rooted!(&in(cx) let value = BooleanValue(true));
        let mut data = structuredclone::write(cx, value.handle(), None).expect("written");
        match side_object {
            Some("ports") => {
                let id = MessagePortId::new();
                data.ports = Some([(id, MessagePortImpl::new(id))].into_iter().collect());
            },
            Some("blobs") => {
                let blob = BlobImpl::new_from_bytes(Default::default(), String::new());
                data.blobs = Some([(blob.blob_id(), blob)].into_iter().collect());
            },
            Some("offscreen_canvases") => {
                let canvas = TransferableOffscreenCanvas {
                    width: 1,
                    height: 1,
                };
                data.offscreen_canvases =
                    Some([(OffscreenCanvasId::new(), canvas)].into_iter().collect());
            },
            Some("empty") => {
                data.ports = Some(Default::default());
                data.blobs = Some(Default::default());
            },
            Some(other) => panic!("no table {other}"),
            None => {},
        }
        rooted!(&in(cx) let mut result = UndefinedValue());
        let global = window.upcast::<GlobalScope>();
        match structuredclone::read(cx, global, data, result.handle_mut()) {
            Ok(_) => {
                assert!(result.is_boolean() && result.to_boolean());
                true
            },
            Err(Error::DataClone(_)) => false,
            Err(error) => panic!("{error:?}"),
        }
    }

    /// Whether `structuredclone::read` reads a message of `true` that carries one port, and whose bytes name a
    /// transferred object for each of `interfaces`, all with the port's numbers. `index` replaces the port's.
    ///
    /// # Panics
    /// If the message is read as another value, or fails with another error than `DataCloneError`.
    pub fn reads_a_transferred_port(
        &mut self,
        interfaces: &[u32],
        index: impl FnOnce(u32) -> u32,
    ) -> bool {
        let window = self.window.clone();
        let mut realm = enter_auto_realm(&mut *self.cx, &*window);
        let cx = &mut realm.current_realm();
        let id = MessagePortId::new();
        let index = index(id.index.0.get());
        // Version 1: tag 23, the count, for each entry tag 22 and three numbers, and `true`.
        let mut serialized = b"SCLN\x01\0\0\0\x17".to_vec();
        serialized.extend((interfaces.len() as u32).to_le_bytes());
        for interface in interfaces {
            serialized.push(22);
            for number in [*interface, id.namespace_id.0, index] {
                serialized.extend(number.to_le_bytes());
            }
        }
        serialized.push(3);
        let data = StructuredSerializedData {
            serialized,
            ports: Some([(id, MessagePortImpl::new(id))].into_iter().collect()),
            ..Default::default()
        };
        rooted!(&in(cx) let mut result = UndefinedValue());
        let global = window.upcast::<GlobalScope>();
        match structuredclone::read(cx, global, data, result.handle_mut()) {
            Ok(ports) => {
                assert!(result.is_boolean() && result.to_boolean());
                assert_eq!(ports.len(), 1);
                true
            },
            Err(Error::DataClone(_)) => false,
            Err(error) => panic!("{error:?}"),
        }
    }

    /// What the streams make of a chunk whose copy a stop ended: the copy's error as a value
    /// (`Error::to_jsval`). Returns whether the value is undefined and no exception is left pending.
    ///
    /// # Panics
    /// If the copy is not ended by the stop.
    pub fn a_stopped_copy_as_a_value(&mut self) -> bool {
        let window = self.window.clone();
        let mut realm = enter_auto_realm(&mut *self.cx, &*window);
        let cx = &mut realm.current_realm();
        rooted!(&in(cx) let global = window.reflector().get_jsobject().get());
        rooted!(&in(cx) let mut chunk = UndefinedValue());
        let options = CompileOptionsWrapper::new(cx, c"stop-test".to_owned(), 1);
        evaluate_script(
            cx,
            global.handle(),
            "Array.from({ length: 1100 }, () => 0)",
            chunk.handle_mut(),
            options,
        )
        .expect("the chunk is made");
        let thread = js::rust::ThreadSafeJSContext::current();
        thread.request_interrupt_callback();
        let copy = structuredclone::write(cx, chunk.handle(), None);
        let Err(error @ Error::JSFailed) = copy else {
            panic!("the copy was not stopped");
        };
        rooted!(&in(cx) let mut value = BooleanValue(true));
        error.to_jsval(cx, window.upcast::<GlobalScope>(), value.handle_mut());
        thread.take_interrupt_request();
        value.is_undefined() && !JS_IsExceptionPending(cx)
    }

    /// Whether `Response.json()`'s parsing of a long text that a stop ends gives the undefined value and leaves no
    /// exception pending. Without a stop it must give the parsed value.
    pub fn a_stopped_json_body_ends_quietly(&mut self) -> bool {
        let window = self.window.clone();
        let mut realm = enter_auto_realm(&mut *self.cx, &*window);
        let cx = &mut realm.current_realm();
        let text = format!("[{}0]", "0,".repeat(1100));
        let parsed = run_json_data_algorithm(cx, text.as_bytes());
        assert!(matches!(parsed, Ok(FetchedData::Json(_))));
        let thread = js::rust::ThreadSafeJSContext::current();
        thread.request_interrupt_callback();
        let stopped = run_json_data_algorithm(cx, text.as_bytes());
        thread.take_interrupt_request();
        matches!(stopped, Ok(FetchedData::JSException(value)) if value.handle().is_undefined()) &&
            !JS_IsExceptionPending(cx)
    }

    /// The URL of the window's document.
    pub fn url(&self) -> String {
        self.document.url().to_string()
    }

    /// Evaluates `code` in the realm of the window, or of the isolated world that [`RealWindow::in_isolated_world`]
    /// gave, and gives the result, rooted, to `read`.
    ///
    /// # Panics
    /// If the script throws, or a native function that it calls panics.
    #[track_caller]
    fn evaluate<R>(&mut self, code: &str, read: impl FnOnce(js::jsval::JSVal) -> R) -> R {
        let global = self.global_object();
        let cx = &mut *self.cx;
        rooted!(&in(cx) let global = global.as_ptr());
        rooted!(&in(cx) let mut rval = UndefinedValue());
        let options = CompileOptionsWrapper::new(cx, CString::new("glue-test").expect("no nul"), 1);
        if evaluate_script(cx, global.handle(), code, rval.handle_mut(), options).is_err() {
            maybe_resume_unwind();
            rooted!(&in(cx) let mut exception = UndefinedValue());
            let message = js::rust::error_info_from_exception_stack(cx, exception.handle_mut())
                .map_or_else(|| String::from("<no message>"), |info| info.message);
            panic!("script failed: {message}\n{code}");
        }
        read(rval.get())
    }

    /// Evaluates `code` in the window's realm and returns the number that it gives.
    ///
    /// # Panics
    /// If the script throws or does not give a number.
    #[track_caller]
    pub fn eval_number(&mut self, code: &str) -> f64 {
        self.evaluate(code, |value| {
            assert!(value.is_number(), "not a number:\n{code}");
            value.to_number()
        })
    }

    /// Evaluates `code` in the window's realm and returns the boolean that it gives.
    ///
    /// # Panics
    /// If the script throws or does not give a boolean.
    #[track_caller]
    pub fn eval_bool(&mut self, code: &str) -> bool {
        self.evaluate(code, |value| {
            assert!(value.is_boolean(), "not a boolean:\n{code}");
            value.to_boolean()
        })
    }

    /// Evaluates `code`, which must give `true`. The code runs in a function of its own, so the names that two
    /// checks declare do not meet.
    ///
    /// # Panics
    /// If the script throws or does not give `true`.
    #[track_caller]
    pub fn check(&mut self, code: &str) {
        let wrapped = format!("(() => {{\n{code}\n}})()");
        assert!(
            self.eval_bool(&wrapped),
            "the script did not give true:\n{code}"
        );
    }

    /// Whether `code` throws an exception that is an instance of `kind` (`"TypeError"`, say).
    ///
    /// # Panics
    /// If the script does not run to its end by a throw of an `Error`.
    #[track_caller]
    pub fn throws(&mut self, kind: &str, code: &str) -> bool {
        let wrapped = format!(
            "(() => {{ try {{\n{code}\n}} catch (error) {{ return error instanceof {kind}; }} return false; }})()"
        );
        self.eval_bool(&wrapped)
    }

    /// Runs `code` as the browser runs the script of a WebDriver command or of the embedder
    /// (`GlobalScope::evaluate_js_on_global`).
    ///
    /// # Errors
    /// What that function gives: the script was not parsed, or threw.
    pub fn evaluate_on_global(&mut self, code: &str) -> Result<(), JavaScriptEvaluationError> {
        let window = self.window.clone();
        let global = self.global_object();
        let mut realm = AutoRealm::new(self.cx, global);
        let cx = &mut realm.current_realm();
        window.upcast::<GlobalScope>().evaluate_js_on_global(
            cx,
            code.to_owned().into(),
            "",
            None,
            None,
        )
    }

    /// Makes an inline module script of `code` and runs it, as a `<script type=module>` does (without the task
    /// between the two).
    pub fn run_module_script(&mut self, code: &str) {
        let window = self.window.clone();
        let global = window.upcast::<GlobalScope>();
        let module = fetch_inline_module_script(
            self.cx,
            global,
            code.into(),
            self.document.url(),
            ScriptFetchOptions::default(),
            1,
            None,
            |_, _| {},
        );
        // The graph is linked in a microtask.
        global.perform_a_microtask_checkpoint(self.cx);
        global.run_a_module_script(self.cx, module);
    }

    /// Fires an event of type `type_` at `target` as the browser fires one of its own: `isTrusted` is true (the
    /// steps of `Event::fire`). Returns whether the event was not cancelled.
    ///
    /// # Panics
    /// If `target` is an element that the document does not have.
    pub fn fire_trusted_event(&mut self, target: Target<'_>, type_: &str, bubbles: bool) -> bool {
        let global = self.window.upcast::<GlobalScope>();
        let window = self.window.clone();
        let mut realm = enter_auto_realm(&mut *self.cx, &*window);
        let cx = &mut realm;
        let event = Event::new(
            cx,
            global,
            stylo_atoms::Atom::from(type_),
            if bubbles {
                EventBubbles::Bubbles
            } else {
                EventBubbles::DoesNotBubble
            },
            EventCancelable::Cancelable,
        );
        match target {
            Target::Window => event.fire(cx, window.upcast::<EventTarget>()),
            Target::Document => event.fire(cx, self.document.upcast::<EventTarget>()),
            Target::Element(id) => {
                let element = self
                    .document
                    .GetElementById(cx, DOMString::from(id.to_owned()))
                    .unwrap_or_else(|| panic!("the document has no element with the id {id}"));
                event.fire(cx, element.upcast::<EventTarget>())
            },
        }
    }
}

/// A script thread of its own, made as the browser makes one, with no page loaded yet. `test` of
/// [`with_a_script_thread`] is given it; [`with_a_window`] is the common case of one page.
pub struct Thread<'a> {
    cx: &'a mut JSContext,
    script_thread: &'a Rc<ScriptThread>,
    stress_the_setup: bool,
}

/// A page that [`Thread::load_about_blank`] loaded: the pipeline whose window and document it made.
#[derive(Clone, Copy)]
pub struct Page(PipelineId);

impl Thread<'_> {
    /// The thread's context.
    pub fn cx(&mut self) -> &mut JSContext {
        self.cx
    }

    /// Loads `about:blank` into a webview of its own, as the constellation asks a script thread to
    /// (`ScriptThread::spawn_pipeline`, the path of a page that needs no network): the real `Window`, `WindowProxy`
    /// and `Document`, with every interface object of the realm defined, and the parser's `<html><head><body>`.
    pub fn load_about_blank(&mut self) -> Page {
        let script_thread = self.script_thread;
        let cx = &mut *self.cx;
        let load = |cx: &mut JSContext| {
            let pipeline_id = PipelineId::new();
            let webview_id = WebViewId::new(PainterId::next());
            let browsing_context_id = BrowsingContextId::from(webview_id);
            let url = ServoUrl::parse("about:blank").expect("a URL");
            let mut load_data = LoadData::new_for_new_unrelated_webview(url);
            load_data.is_initial_about_blank = true;
            script_thread.spawn_pipeline(
                cx,
                NewPipelineInfo {
                    excepted: false,
                    above: Default::default(),
                    webview_state: WebViewState {
                        id: webview_id,
                        theme: Cell::new(embedder_traits::Theme::Light),
                        has_system_focus: Cell::new(true),
                        closable_by_script: false,
                    },
                    parent_info: None,
                    new_pipeline_id: pipeline_id,
                    browsing_context_id,
                    opener: None,
                    load_data,
                    viewport_details: ViewportDetails {
                        size: Size2D::new(800.0, 600.0),
                        hidpi_scale_factor: Scale::new(1.0),
                        device_size: Size2D::new(800.0, 600.0),
                    },
                    user_content_manager_id: None,
                    webview_hidden: false,
                    target_snapshot_params: TargetSnapshotParams::default(),
                    frame_name: None,
                    history_state: None,
                    manual_scroll_restoration: false,
                    redirect: None,
                },
            );
            Page(pipeline_id)
        };
        if self.stress_the_setup {
            load(cx)
        } else {
            js::dom::without_collecting_at_every_allocation(|| load(cx))
        }
    }

    /// Runs the tasks that the pages have queued, and what those queue, as the event loop does.
    pub fn run_tasks(&mut self) {
        self.script_thread.run_tasks_for_a_test(self.cx);
    }

    /// The page goes, as when its tab is closed.
    pub fn exit(&mut self, page: Page) {
        self.script_thread.exit_page_for_a_test(self.cx, page.0);
    }

    /// Makes the global property `name` of `from`, an object, a global property of `to` as well.
    pub fn share(&mut self, name: &str, from: Page, to: Page) {
        rooted!(&in(self.cx) let mut value = UndefinedValue());
        self.with_window(from, |window| {
            let object = window.evaluate(name, |value| value);
            value.set(object);
        });
        let name = CString::new(name).expect("no nul");
        self.with_window(to, |window| {
            let to = window.window.clone();
            let mut realm = enter_auto_realm(&mut *window.cx, &*to);
            let cx = &mut realm;
            rooted!(&in(cx) let global = to.reflector().get_jsobject().get());
            set_dictionary_property(cx, global.handle(), &name, value.handle())
                .expect("the property is set");
        });
    }

    /// Runs `f` with the window and the document that `page` made.
    ///
    /// # Panics
    /// If the script thread has no document for the page.
    pub fn with_window<R>(&mut self, page: Page, f: impl FnOnce(&mut RealWindow) -> R) -> R {
        let document = ScriptThread::find_document(page.0)
            .expect("the script thread made a document for about:blank");
        let window = DomRoot::from_ref(document.window());
        let mut real = RealWindow {
            cx: &mut *self.cx,
            window,
            document,
            world: PAGE_WORLD,
        };
        f(&mut real)
    }
}

/// Runs `test` on a thread of its own with a real script thread, and ends the thread in order (see the module's
/// documentation). The thread counts the DOM objects that are alive when it ends, and fails the test if there is
/// one.
///
/// `layout_factory` and `image_cache_factory` are what the browser gives the script thread: the tests give
/// `LayoutFactoryImpl` and `ImageCacheFactoryImpl`.
///
/// **`gc-stress`.** The set-up is a script thread (a Boa context with its built-ins, layout, the user-agent style
/// sheets) and, for each page, a page load (the parser, the realm with its 583 interface objects): hundreds of
/// thousands of allocations, which would each run a full collection and take most of an hour. The mode is off for
/// the set-up and on for what the test does (the calls of the generated glue, and the shutdown).
/// `SCRIPT_TEST_STRESS_SETUP=1` leaves it on for the set-up as well, for a run that asks whether the realm's
/// creation survives it.
#[track_caller]
pub fn with_a_script_thread(
    layout_factory: Arc<dyn LayoutFactory>,
    image_cache_factory: Arc<dyn ImageCacheFactory>,
    test: impl FnOnce(&mut Thread) + Send + 'static,
) {
    start_the_engine();
    // A test that fails is a panic. The thread is still ended in order (a thread that leaves with a window in its
    // heap aborts the process, from the destructor of a thread-local, and the failure is lost): the panic is kept,
    // the teardown runs, and the panic goes on in the test's own thread.
    let failure: Arc<Mutex<Option<Box<dyn std::any::Any + Send>>>> = Arc::new(Mutex::new(None));
    let kept = Arc::clone(&failure);
    js::dom::testing::on_a_thread_of_its_own(move || {
        thread_state::initialize(ThreadState::SCRIPT);
        PipelineNamespace::install(PipelineNamespaceId(2));
        let (state, others) = initial_script_state();
        let stress_the_setup = std::env::var_os("SCRIPT_TEST_STRESS_SETUP").is_some();
        let make = || {
            ScriptThread::new(
                state,
                layout_factory,
                image_cache_factory,
                Box::new(NoHangMonitor),
            )
        };
        let (script_thread, mut cx) = if stress_the_setup {
            make()
        } else {
            js::dom::without_collecting_at_every_allocation(make)
        };
        ScriptThread::make_current(&script_thread);

        {
            let mut thread = Thread {
                cx: &mut cx,
                script_thread: &script_thread,
                stress_the_setup,
            };
            if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                test(&mut thread);
            })) {
                *kept.lock().expect("the lock") = Some(panic);
            }
        }

        // The constellation's last message to a script thread: every pipeline exits, and layout shuts down.
        script_thread.exit_for_a_test(&mut cx);
        drop(script_thread);
        drop(others);
    });
    if let Some(panic) = failure.lock().expect("the lock").take() {
        std::panic::resume_unwind(panic);
    }
}

/// Turns `OffscreenCanvas` on, which is behind a preference. It is the process's: every window made later has it.
pub fn enable_offscreen_canvas() {
    let mut preferences = servo_config::prefs::get().clone();
    preferences.dom_offscreen_canvas_enabled = true;
    servo_config::prefs::set(preferences);
}

/// Runs `test` with a real `Window` for `about:blank` in a script thread of its own: [`with_a_script_thread`] and
/// one [`Thread::load_about_blank`].
#[track_caller]
pub fn with_a_window(
    layout_factory: Arc<dyn LayoutFactory>,
    image_cache_factory: Arc<dyn ImageCacheFactory>,
    test: impl FnOnce(&mut RealWindow) + Send + 'static,
) {
    with_a_script_thread(layout_factory, image_cache_factory, move |thread| {
        let page = thread.load_about_blank();
        thread.with_window(page, test);
    });
}
