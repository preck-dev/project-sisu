/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! This module contains the `EventLoop` type, which is the constellation's
//! view of a script thread. When an `EventLoop` is dropped, an `ExitScriptThread`
//! message is sent to the script thread, asking it to shut down.

use std::marker::PhantomData;
use std::path::PathBuf;
use std::rc::Rc;
#[cfg(feature = "multiprocess")]
use std::sync::Arc;

use background_hang_monitor_api::{BackgroundHangMonitorControlMsg, HangAlert};
use content_security_policy::sandboxing_directive::SandboxingFlagSet;
use embedder_traits::ScriptToEmbedderChan;
#[cfg(feature = "multiprocess")]
use embedder_traits::resources::ResourceBytes;
use layout_api::ScriptThreadFactory;
use log::error;
use media::WindowGLContext;
use net_traits::response::PendingRedirect;
#[cfg(feature = "multiprocess")]
use preck_broker::trail::Step;
#[cfg(feature = "multiprocess")]
use preck_wasm_requests::CompilerRequest;
#[cfg(feature = "multiprocess")]
use script_traits::DocumentActivity;
use script_traits::{InitialScriptState, ScriptThreadMessage};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{GenericReceiver, GenericSender, SendError};
use servo_base::id::{BrowsingContextId, PipelineId, ScriptEventLoopId, WebViewId};
#[cfg(feature = "multiprocess")]
use servo_config::opts::{self, Opts};
#[cfg(feature = "multiprocess")]
use servo_config::prefs::{self, Preferences};
use servo_constellation_traits::{
    LoadData, NavigationHistoryBehavior, ServiceWorkerManagerFactory,
};
use servo_url::{ImmutableOrigin, ServoUrl};

use crate::Constellation;
#[cfg(feature = "multiprocess")]
use crate::media_processes::MediaProcessInfo;
#[cfg(feature = "multiprocess")]
use crate::process_manager::ProcessOwner;
#[cfg(feature = "multiprocess")]
use crate::redirect::Redirected;

/// <https://html.spec.whatwg.org/multipage/#event-loop>
pub struct EventLoop {
    script_chan: GenericSender<ScriptThreadMessage>,
    id: ScriptEventLoopId,
    is_private: bool,
    /// The number of the private session that this event loop was started in.
    private_session: u64,
    /// When running in another process, this is an `IpcSender` to the BackgroundHangMonitor
    /// on the other side of the process boundary. When running in the same process, the
    /// BackgroundHangMonitor is shared among all [`EventLoop`]s so this will be `None`.
    background_hang_monitor_sender: Option<GenericSender<BackgroundHangMonitorControlMsg>>,
    /// What the first process knows about the content process of this event loop: the sites it
    /// holds, and when its user last did something to it (docs/design/process-broker.md). `None`
    /// when the event loop is a thread of the first process.
    #[cfg(feature = "multiprocess")]
    process_record: Option<Arc<preck_broker::ProcessRecord>>,
    /// How the constellation sends into the content process's script port, and its hang monitor's
    /// control port: through the process's own queue, so that a process that does not read them
    /// never makes the constellation's thread wait (docs/design/process-broker.md, F31). `None`
    /// when the event loop is a thread of the first process, whose port is the first process's own.
    #[cfg(feature = "multiprocess")]
    queued_script_sender: Option<preck_broker::ProcessSender<ScriptThreadMessage>>,
    #[cfg(feature = "multiprocess")]
    queued_hang_monitor_sender:
        Option<preck_broker::ProcessSender<BackgroundHangMonitorControlMsg>>,
    dont_send_or_sync: PhantomData<Rc<()>>,
}

impl Drop for EventLoop {
    fn drop(&mut self) {
        self.send_message_to_background_hang_monitor(&BackgroundHangMonitorControlMsg::Exit);

        if let Err(error) = self.send(ScriptThreadMessage::ExitScriptThread) {
            error!("Did not successfully request EventLoop exit: {error}");
        }

        // Let go of what keeps the process's gates alive, so that they end with the process.
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.close();
        }
    }
}

impl EventLoop {
    pub(crate) fn spawn<STF: ScriptThreadFactory, SWF: ServiceWorkerManagerFactory>(
        constellation: &mut Constellation<STF, SWF>,
        is_private: bool,
        // Whose turn the WebAssembly compiles of its pages are (issue #2070).
        #[cfg_attr(not(feature = "multiprocess"), expect(unused_variables))] compile_share: u64,
    ) -> Result<Rc<Self>, SendError> {
        let (script_chan, script_port) =
            servo_base::generic_channel::channel().ok_or_else(|| {
                error!("No channel for the pipeline's script could be made");
                SendError::Disconnected
            })?;

        let embedder_chan = constellation.embedder_proxy.sender.clone();
        let eventloop_waker = constellation.embedder_proxy.event_loop_waker.clone();

        let resource_threads = if is_private {
            constellation.private_resource_threads.clone()
        } else {
            constellation.public_resource_threads.clone()
        };
        let storage_threads = if is_private {
            constellation.private_storage_threads.clone()
        } else {
            constellation.public_storage_threads.clone()
        };

        let event_loop_id = ScriptEventLoopId::new();
        let pipeline_namespace_id =
            constellation.next_pipeline_namespace_id().ok_or_else(|| {
                error!("All the pipeline namespace numbers are used; no script thread is started");
                SendError::Disconnected
            })?;

        // A content process of its own gets channels of its own, which the first process
        // checks (docs/design/process-broker.md, issue #95). A thread of the first process
        // has no process boundary to check.
        #[cfg(feature = "multiprocess")]
        let (
            resource_threads,
            storage_threads,
            script_to_embedder_sender,
            script_to_constellation_sender,
            cross_process_paint_api,
            process_record,
        ) = if opts::get().multiprocess {
            let admitted = preck_broker::admit(
                format!("{event_loop_id:?}"),
                is_private,
                &resource_threads,
                &storage_threads,
                embedder_chan,
                eventloop_waker,
            );
            // What the process says to the constellation and to painting is checked as well
            // (docs/design/process-broker.md, issue #396): it may speak only for the pages that
            // the constellation puts into it, and for the pipeline numbers of its own namespace.
            admitted.record.set_own_namespace(pipeline_namespace_id);
            admitted.record.set_event_loop(event_loop_id);
            // A navigation that is redirected to another site is the constellation's to take
            // over (#941).
            let redirects = constellation.redirect_sender.clone();
            admitted
                .record
                .on_redirect_to_another_site(move |pipeline, redirect, place| {
                    let _ = redirects.send((pipeline, Redirected::Away(Box::new(redirect)), place));
                });
            // Both go down one channel, so the constellation has heard of the earlier redirects
            // of a chain when it hears that the page leaves.
            let redirects = constellation.redirect_sender.clone();
            admitted
                .record
                .on_redirect_within_the_site(move |pipeline, status, place| {
                    let _ = redirects.send((pipeline, Redirected::Within(status), place));
                });
            let script_to_constellation_sender = preck_broker::admit_script_to_constellation(
                &admitted.record,
                constellation.script_sender.clone(),
            );
            let cross_process_paint_api = preck_broker::admit_paint(
                &admitted.record,
                constellation.paint_proxy.sender.clone(),
                constellation.paint_proxy.event_loop_waker.clone(),
            );
            (
                admitted.resource_threads,
                admitted.storage_threads,
                admitted.script_to_embedder_sender,
                script_to_constellation_sender,
                cross_process_paint_api,
                Some(admitted.record),
            )
        } else {
            (
                resource_threads,
                storage_threads,
                ScriptToEmbedderChan::new(embedder_chan, eventloop_waker),
                constellation.script_sender.clone(),
                constellation.paint_proxy.cross_process_paint_api.clone(),
                None,
            )
        };
        #[cfg(not(feature = "multiprocess"))]
        let (script_to_embedder_sender, script_to_constellation_sender, cross_process_paint_api) = (
            ScriptToEmbedderChan::new(embedder_chan, eventloop_waker),
            constellation.script_sender.clone(),
            constellation.paint_proxy.cross_process_paint_api.clone(),
        );

        // The profilers, the hang monitor's alerts and the requests for a pipeline namespace are
        // channels that every process shared a copy of. Each content process gets one of its own,
        // which the first process checks (docs/design/process-broker.md, check 31, F8).
        #[cfg(feature = "multiprocess")]
        let (time_profiler_sender, memory_profiler_sender, namespace_request_sender) =
            match &process_record {
                Some(record) => (
                    preck_broker::admit_time_profiler(record, &constellation.time_profiler_chan),
                    preck_broker::admit_memory_profiler(record, &constellation.mem_profiler_chan),
                    preck_broker::admit_namespace_requests(
                        record,
                        constellation.process_namespace_sender.clone(),
                    ),
                ),
                None => (
                    constellation.time_profiler_chan.clone(),
                    constellation.mem_profiler_chan.clone(),
                    constellation.namespace_ipc_sender.clone(),
                ),
            };
        #[cfg(not(feature = "multiprocess"))]
        let (time_profiler_sender, memory_profiler_sender, namespace_request_sender) = (
            constellation.time_profiler_chan.clone(),
            constellation.mem_profiler_chan.clone(),
            constellation.namespace_ipc_sender.clone(),
        );

        // The font service is one more: a content process had a copy of the first process's own
        // sender, and now has one of its own, which the first process checks (check 32, F5).
        #[cfg(feature = "multiprocess")]
        let system_font_service = match &process_record {
            Some(record) => preck_broker::admit_font_service(
                record,
                &constellation.system_font_service.to_sender(),
            ),
            None => constellation.system_font_service.to_sender(),
        };
        #[cfg(not(feature = "multiprocess"))]
        let system_font_service = constellation.system_font_service.to_sender();

        // The things that draw are two more (checks 33 and 34, F6). The channel to the canvas
        // thread is not here: the constellation makes the thread when the first canvas is asked
        // for, and the process's gate to it is made from the answer (`preck_broker::canvas`).
        #[cfg(feature = "webgl")]
        let webgl_chan = constellation
            .webgl_threads
            .as_ref()
            .map(|threads| threads.pipeline());
        #[cfg(all(feature = "webgl", feature = "multiprocess"))]
        let webgl_chan = match (&process_record, webgl_chan) {
            (Some(record), Some(pipeline)) => Some(preck_broker::admit_webgl(record, &pipeline)),
            (_, pipeline) => pipeline,
        };
        // Only for a script thread of this process: it arrives inactive in a content process
        // (check 35).
        let player_context = WindowGLContext::get();

        // The WebXR registry is one more (check 38, F41): a content process had a copy of the
        // first process's own registry, and now has one of its own that the first process
        // checks, and that wakes the main thread only when it has passed a request on.
        #[cfg(feature = "multiprocess")]
        let webxr_registry = match (&process_record, &constellation.webxr_registry) {
            (Some(record), Some(registry)) => {
                Some(preck_broker::admit_webxr_registry(record, registry))
            },
            (_, registry) => registry.clone(),
        };
        #[cfg(not(feature = "multiprocess"))]
        let webxr_registry = constellation.webxr_registry.clone();

        // The developer tools' channel is one for all threads of this process; a content process
        // gets one of its own (#1450).
        #[cfg(all(feature = "devtools", feature = "multiprocess"))]
        let devtools_server_sender = match &process_record {
            Some(record) => constellation.process_to_devtools_callback(record),
            None => constellation.script_to_devtools_callback(),
        };
        #[cfg(all(feature = "devtools", not(feature = "multiprocess")))]
        let devtools_server_sender = constellation.script_to_devtools_callback();

        let initial_script_state = InitialScriptState {
            id: event_loop_id,
            is_private,
            script_to_constellation_sender,
            script_to_embedder_sender,
            namespace_request_sender,
            #[cfg(feature = "devtools")]
            devtools_server_sender,
            // Only while the preference is on: what a process does not hold needs no guarding.
            #[cfg(feature = "bluetooth")]
            bluetooth_sender: servo_config::pref!(dom_bluetooth_enabled)
                .then(|| constellation.bluetooth_ipc_sender.clone()),
            system_font_service,
            resource_threads,
            storage_threads,
            time_profiler_sender,
            memory_profiler_sender,
            constellation_to_script_sender: script_chan,
            constellation_to_script_receiver: script_port,
            pipeline_namespace_id,
            cross_process_paint_api,
            #[cfg(feature = "webgl")]
            webgl_chan,
            webxr_registry,
            player_context,
            privileged_urls: constellation.privileged_urls.clone(),
            connection_is_direct: constellation.connection_is_direct,
            user_contents_for_manager_id: constellation.user_contents_for_manager_id.clone(),
            online: constellation.online(),
        };

        #[cfg(feature = "multiprocess")]
        let event_loop = if opts::get().multiprocess {
            let record = process_record.clone();
            Self::spawn_in_process(
                constellation,
                initial_script_state,
                is_private,
                compile_share,
                process_record,
            )
            // Whatever failed: the record holds its own gates, and only closing it ends them
            // and gives their descriptors back (#744).
            .inspect_err(|_| {
                if let Some(record) = &record {
                    record.close();
                }
            })?
        } else {
            Self::spawn_in_thread(constellation, initial_script_state, is_private)
        };
        #[cfg(not(feature = "multiprocess"))]
        let event_loop = Self::spawn_in_thread(constellation, initial_script_state, is_private);

        let mut event_loop = event_loop;
        event_loop.private_session = constellation.private_session;
        let event_loop = Rc::new(event_loop);
        constellation.add_event_loop(&event_loop);
        Ok(event_loop)
    }

    fn spawn_in_thread<STF: ScriptThreadFactory, SWF: ServiceWorkerManagerFactory>(
        constellation: &mut Constellation<STF, SWF>,
        initial_script_state: InitialScriptState,
        is_private: bool,
    ) -> Self {
        let script_chan = initial_script_state.constellation_to_script_sender.clone();
        let id = initial_script_state.id;
        let background_hang_monitor_register = constellation
            .background_monitor_register
            .clone()
            .expect("Couldn't start content, no background monitor has been initiated");
        let join_handle = STF::create(
            initial_script_state,
            constellation.layout_factory.clone(),
            constellation.image_cache_factory.clone(),
            background_hang_monitor_register,
        );
        constellation.add_event_loop_join_handle(join_handle);

        Self {
            script_chan,
            id,
            is_private,
            private_session: 0,
            background_hang_monitor_sender: None,
            #[cfg(feature = "multiprocess")]
            process_record: None,
            #[cfg(feature = "multiprocess")]
            queued_script_sender: None,
            #[cfg(feature = "multiprocess")]
            queued_hang_monitor_sender: None,
            dont_send_or_sync: PhantomData,
        }
    }

    #[cfg(feature = "multiprocess")]
    fn spawn_in_process<STF: ScriptThreadFactory, SWF: ServiceWorkerManagerFactory>(
        constellation: &mut Constellation<STF, SWF>,
        initial_script_state: InitialScriptState,
        is_private: bool,
        compile_share: u64,
        process_record: Option<Arc<preck_broker::ProcessRecord>>,
    ) -> Result<Self, SendError> {
        let script_chan = initial_script_state.constellation_to_script_sender.clone();
        let id = initial_script_state.id;

        let no_channel = || {
            error!("No channel for the content process could be made");
            SendError::Disconnected
        };
        let (background_hand_monitor_sender, backgrond_hand_monitor_receiver) =
            servo_base::generic_channel::channel().ok_or_else(no_channel)?;
        let (lifeline_sender, lifeline_receiver) =
            servo_base::generic_channel::channel().ok_or_else(no_channel)?;

        // In a statement of its own: the lock of the preferences must not be held while the
        // process is started.
        let prefs = Box::new(prefs::get().for_content_process());

        // The pipe of this process's sound. Without one the process plays silently.
        let sound = constellation.content_sound.as_ref().and_then(|pipes| {
            pipes()
                .inspect_err(|error| log::warn!("No pipe for the sound of a process: {error}"))
                .ok()
        });
        let (pipe, sound) = sound.unzip();

        let content = crate::UnprivilegedContent::ScriptEventLoop(NewScriptEventLoopProcessInfo {
            initial_script_state,
            constellation_to_bhm_receiver: backgrond_hand_monitor_receiver,
            bhm_to_constellation_sender: match &process_record {
                Some(record) => preck_broker::admit_hang_monitor(
                    record,
                    constellation.background_hang_monitor_sender.clone(),
                ),
                None => constellation.background_hang_monitor_sender.clone(),
            },
            lifeline_sender,
            opts: opts::get().for_content_process(),
            prefs,
            broken_image_icon_data: constellation.broken_image_icon_data.clone(),
            // And a compiler of WebAssembly (check 68).
            wasm_compiler: constellation
                .wasm_compiler
                .clone()
                .zip(process_record.as_ref())
                .map(|(target, record)| {
                    preck_broker::admit_wasm_compiler(
                        record,
                        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(compile_share)),
                        target,
                    )
                }),
            // Only a process that a gate watches can be given a media process (check 19).
            media: constellation
                .media_process
                .as_ref()
                .zip(process_record.as_ref())
                .map(|(setup, record)| MediaProcessInfo {
                    requests: preck_broker::admit_media_process(
                        record,
                        constellation.media_ipc_sender.clone(),
                    ),
                    types: setup.types.clone(),
                }),
            sound: pipe.is_some(),
        });
        // The last of its gates is made: with one of them missing it is not started (#744).
        if let Some(record) = &process_record &&
            let Some(why) = record.start_failure()
        {
            error!("No content process is started: {why}");
            return Err(SendError::Disconnected);
        }
        let process = crate::sandboxing::spawn_with_sound(content, pipe)
            // With the reason: the embedder is told why its page has no process.
            .map_err(|error| SendError::NotStarted(error.to_string()))?;
        // The process may speak for its own system memory reporter, by the number that the system
        // gave it, and no other (check 31). Its gate waits for this, so the process may send at
        // once.
        if let Some(record) = &process_record {
            record.set_process_id(process.pid());
        }

        constellation.process_manager.add(
            lifeline_receiver,
            process,
            ProcessOwner::ScriptEventLoop(id),
            process_record
                .clone()
                .expect("a content process has a record"),
        );
        // It ends with the process, not only with its pipe.
        if let Some(sound) = sound {
            constellation.process_manager.set_sound(id, sound);
        }

        Ok(Self::for_process(
            script_chan,
            id,
            is_private,
            background_hand_monitor_sender,
            process_record,
        ))
    }

    /// The event loop of a content process: what the constellation sends to the process goes
    /// through the process's own queues, one for the script port and one for the hang monitor's
    /// control port, because the process may stop reading them (F31, the second review of #511).
    /// With no record (a process that no gate watches) a send is a plain send.
    #[cfg(feature = "multiprocess")]
    fn for_process(
        script_chan: GenericSender<ScriptThreadMessage>,
        id: ScriptEventLoopId,
        is_private: bool,
        background_hang_monitor_sender: GenericSender<BackgroundHangMonitorControlMsg>,
        process_record: Option<Arc<preck_broker::ProcessRecord>>,
    ) -> Self {
        let queued_script_sender = process_record.as_ref().map(|record| {
            preck_broker::ProcessSender::new(record, "script-port", script_chan.clone())
        });
        let queued_hang_monitor_sender = process_record.as_ref().map(|record| {
            preck_broker::ProcessSender::new(
                record,
                "hang-monitor-port",
                background_hang_monitor_sender.clone(),
            )
        });
        Self {
            script_chan,
            id,
            is_private,
            private_session: 0,
            background_hang_monitor_sender: Some(background_hang_monitor_sender),
            process_record,
            queued_script_sender,
            queued_hang_monitor_sender,
            dont_send_or_sync: PhantomData,
        }
    }

    /// The constellation puts a page at `url` into this event loop: its process now holds the
    /// site of that address, and a `file:` page if it is one (docs/design/process-broker.md).
    /// This must happen before the page's pipeline is sent to the process, so that what the page
    /// asks for in its first moments is already allowed.
    pub(crate) fn hold_url(&self, url: &ServoUrl) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.hold_url(url);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = url;
    }

    /// The constellation puts pipeline `pipeline` into this event loop, for the page at `url` in
    /// `webview_id`: its process may speak for it to the constellation
    /// and to painting from now on (docs/design/process-broker.md, F4), and `is_in_its_tab` says
    /// whether the page belongs to what its web view shows (check 42). `sandboxing` is what the
    /// page is made with, which a frame in it has too (check 15). This must happen before the
    /// pipeline is sent to the process.
    #[expect(clippy::fn_params_excessive_bools)]
    pub(crate) fn hold_pipeline(
        &self,
        pipeline: PipelineId,
        webview_id: WebViewId,
        url: &ServoUrl,
        is_frame: bool,
        is_in_its_tab: bool,
        sandboxing: SandboxingFlagSet,
    ) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.hold_page(
                pipeline,
                webview_id,
                url,
                is_frame,
                is_in_its_tab,
                sandboxing,
            );
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (
            pipeline,
            webview_id,
            url,
            is_frame,
            is_in_its_tab,
            sandboxing,
        );
    }

    /// A WebDriver session sent keys to an element of `pipeline`: if that element is a file
    /// input, these are the files that its process may be given (check 25). Before the command is
    /// sent to the process.
    pub(crate) fn name_files(&self, pipeline: PipelineId, paths: Vec<PathBuf>) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.name_files(pipeline, paths);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (pipeline, paths);
    }

    /// The address of the tab that `pipeline` is in, by which its requests are judged
    /// (docs/design/process-broker.md, check 45). After [`hold_pipeline`](Self::hold_pipeline),
    /// and before the pipeline is sent.
    #[cfg(feature = "multiprocess")]
    pub(crate) fn set_page_of(&self, pipeline: PipelineId, page: preck_broker::PageAddress) {
        if let Some(record) = &self.process_record {
            record.set_page_of(pipeline, page);
        }
    }

    /// The constellation put `pipeline` into another event loop: if this process made the number
    /// itself, it may no longer speak for it.
    pub(crate) fn give_away_pipeline(&self, pipeline: PipelineId) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.give_away_pipeline(pipeline);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = pipeline;
    }

    /// The constellation asks this event loop to close `pipeline`. A process of its own whose
    /// pages are all asked to close, and that does not end, is ended
    /// (docs/design/process-broker.md, check 50).
    pub(crate) fn closing_pipeline(&self, pipeline: PipelineId) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.close_pipeline(pipeline);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = pipeline;
    }

    /// Whether `pipeline`, of a process of its own, was asked to close and has not said that it
    /// has: losing the process then loses nothing that a tab shows.
    pub(crate) fn is_closing_pipeline(&self, pipeline: PipelineId) -> bool {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            return record.is_closing_pipeline(pipeline);
        }
        let _ = pipeline;
        false
    }

    /// The constellation makes the page `page` in a frame of `parent`, a page of this event loop:
    /// the display lists of `parent` may embed it (docs/design/process-broker.md, check 18).
    fn hold_frame(&self, parent: PipelineId, page: PipelineId) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.hold_frame(parent, page);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (parent, page);
    }

    /// The constellation makes the page `page` with `load`, in a frame of `maker` or as a window
    /// that `maker` opened. A blank one may take `maker`'s address by `document.open()`
    /// (docs/design/process-broker.md, check 15). Before the pipeline is sent.
    pub(crate) fn note_blank_page(
        &self,
        page: PipelineId,
        maker: PipelineId,
        load: &LoadData,
        sandboxing: SandboxingFlagSet,
    ) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.note_blank_page(page, maker, load, sandboxing);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (page, maker, load, sandboxing);
    }

    /// The constellation makes a page with the number `page`: an earlier one with that number may
    /// have been in a frame of a page of this event loop.
    fn forget_frame(&self, page: PipelineId) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.forget_frame(page);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = page;
    }

    /// The constellation does not do what a message of this event loop asks for, and counts it
    /// against its process.
    pub(crate) fn refuse(&self, message: &'static str, reason: String) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.refuse(preck_broker::constellation::CHANNEL, message, reason);
            return;
        }
        error!("Refused {message}: {reason}");
    }

    /// The constellation closed `pipeline`, which was in this event loop.
    pub(crate) fn release_pipeline(&self, pipeline: PipelineId) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.release_pipeline(pipeline);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = pipeline;
    }

    /// The first process is about to send this event loop's process a batch of image keys (the
    /// answer to `GenerateImageKeysForPipeline`): the process may give a canvas or a WebGL context
    /// one of these from now on, and no other (docs/design/process-broker.md, checks 33 and 34).
    /// This must happen before the keys are sent.
    #[cfg(feature = "multiprocess")]
    pub(crate) fn hold_image_keys(&self, keys: &[preck_broker::ImageKey]) {
        if let Some(record) = &self.process_record {
            record.hold_image_keys(keys.iter().copied());
        }
    }

    /// The constellation made `pipeline`, a page of this event loop at the top of its web view,
    /// the web view's page (`active_top_level_pipeline_id`), with the epoch of that change: the
    /// first process lets the page set the tab's title, icon and load status, and send the updates
    /// of its accessibility tree (docs/design/process-broker.md, check 26).
    pub(crate) fn top_level_activated(&self, pipeline: PipelineId, epoch: servo_base::Epoch) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.activate_top_level(pipeline, epoch);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (pipeline, epoch);
    }

    /// The constellation made another page the web view's page, and `pipeline`, of this event
    /// loop, which was, is no longer.
    pub(crate) fn top_level_left(&self, pipeline: PipelineId) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.leave_top_level(pipeline);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = pipeline;
    }

    /// The web view of `pipeline`, a page of this event loop, shows it: it is the web view's page
    /// or a frame in it. The requests of its process may be for that web view
    /// (docs/design/process-broker.md, check 42).
    pub(crate) fn enter_tab(&self, pipeline: PipelineId) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.enter_tab(pipeline);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = pipeline;
    }

    /// The web view of `pipeline` no longer shows it: it stays in the session history, or was closed.
    pub(crate) fn leave_tab(&self, pipeline: PipelineId) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.leave_tab(pipeline);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = pipeline;
    }

    /// A page of this event loop's process in `opener` opens a window, `opened`, whose first page,
    /// `first`, the constellation puts into the same process: the page may ask for the session
    /// storage of `opener` to be copied into `opened`, once, while `first` is still its page and
    /// the page that `opened` shows, and no other copy is allowed it
    /// (docs/design/process-broker.md, check 22). This must happen before the page is answered.
    pub(crate) fn allow_session_storage_copy(
        &self,
        opener: WebViewId,
        opened: WebViewId,
        first: PipelineId,
    ) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.allow_session_storage_copy(opener, opened, first);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (opener, opened, first);
    }

    /// The web view `webview` shows another page than the one it showed: no copy of session
    /// storage may be made into it any more (docs/design/process-broker.md, check 22).
    pub(crate) fn end_session_storage_copy_into(&self, webview: WebViewId) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.end_session_storage_copy_into(webview);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = webview;
    }

    /// Whether a change that a page of this event loop made in the storage of `origin` is told to
    /// a page of that origin in the event loop `told`. The event carries the key and the values,
    /// so both processes must be ones that the storage would answer (docs/design/
    /// process-broker.md, check 2): a blank page has the origin of the page that started its
    /// load, and can be in a process that does not hold the site of that origin. Private and
    /// ordinary pages have separate storage areas.
    pub(crate) fn may_tell_of_storage(&self, told: &EventLoop, origin: &ImmutableOrigin) -> bool {
        self.is_private == told.is_private &&
            self.may_use_storage_of(origin) &&
            told.may_use_storage_of(origin)
    }

    /// Whether the process of this event loop holds the site of `origin`, and so may use its
    /// storage. A thread of the first process has no record, and may.
    fn may_use_storage_of(&self, origin: &ImmutableOrigin) -> bool {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            return record.holds_site_of_origin(origin);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = origin;
        true
    }

    /// The record of the process of this event loop, if it runs in a process of its own.
    #[cfg(feature = "multiprocess")]
    pub(crate) fn process_record(&self) -> Option<&Arc<preck_broker::ProcessRecord>> {
        self.process_record.as_ref()
    }

    /// The constellation puts the page of `pipeline` at `url` into this event loop, and **names**
    /// that address for it: the process may fetch it as a navigation, once, and no other address
    /// (docs/design/process-broker.md, check 8). This must happen before the pipeline is sent to
    /// the process, so that the page's own request for itself is already allowed.
    ///
    /// The load also names the origin of the page that made it, if a page did (the parent of an
    /// iframe of another site): the navigation's request is made for it, as the Fetch Standard
    /// says, and the process that runs the new page does not hold its site (check 7). The sender
    /// of the load held that site (check 15).
    pub(crate) fn name_page(&self, pipeline: PipelineId, load_data: &LoadData) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.name_navigation(pipeline, load_data);
            record.note_load(
                pipeline,
                &load_data.headers,
                load_data.has_transient_activation,
            );
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (pipeline, load_data);
    }

    /// The constellation puts the page of `pipeline` into this event loop to follow `redirect`,
    /// which led another process's navigation to this site (#941): its process may follow it,
    /// once. This must happen before the pipeline is sent to the process.
    pub(crate) fn name_redirect(
        &self,
        pipeline: PipelineId,
        load_data: &LoadData,
        redirect: &PendingRedirect,
    ) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.name_redirect(pipeline, load_data, &redirect.response.url, &load_data.url);
            // The request that follows has the headers that the load still has (check 52).
            record.note_load(
                pipeline,
                &load_data.headers,
                load_data.has_transient_activation,
            );
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (pipeline, load_data, redirect);
    }

    /// The constellation is about to ask this event loop for a new page for the iframe
    /// `browsing_context`, whose frame asked for a load from elsewhere: the answer with the number
    /// `request` is passed on once (docs/design/process-broker.md). This must happen before the
    /// question is sent.
    pub(crate) fn expect_frame_load(&self, browsing_context: BrowsingContextId, request: u64) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.expect_frame_load(browsing_context, request);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (browsing_context, request);
    }

    /// The constellation sends `load_data` to this event loop, for the iframe `context` of its
    /// page `parent`. A body in it was written elsewhere and keeps its writer when this process
    /// sends the load back (docs/design/process-broker/835-unreadable-messages.md), which is
    /// noted before the process has the load. Returns `Ok(false)` if the load is not sent,
    /// because the process's record can keep no further body.
    pub(crate) fn navigate_iframe(
        &self,
        parent: PipelineId,
        context: BrowsingContextId,
        load_data: LoadData,
        history_handling: NavigationHistoryBehavior,
        frame_request: Option<u64>,
    ) -> Result<bool, SendError> {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record &&
            !record.carry_body(parent, context, &load_data)
        {
            return Ok(false);
        }
        self.send(ScriptThreadMessage::NavigateIframe(
            parent,
            context,
            load_data,
            history_handling,
            frame_request,
        ))?;
        Ok(true)
    }

    /// Whether this event loop's process may ask for the shared workers of `origin`: it holds the
    /// site of that origin (docs/design/process-broker.md, check 10). A refusal is logged on its
    /// record. A thread of the first process has no record, and may.
    pub(crate) fn may_start_worker_of(&self, origin: &ImmutableOrigin) -> bool {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            return preck_broker::may_start_worker(record, origin);
        }
        let _ = origin;
        true
    }

    /// The constellation forwards an input event of the user to `pipeline`, a page of this event
    /// loop: the first process notes which kind of act it is, for that page (docs/design/
    /// process-broker.md, checks 5 and 28).
    pub(crate) fn note_input_event(
        &self,
        pipeline: PipelineId,
        event: &embedder_traits::InputEvent,
    ) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.note_input(pipeline, preck_broker::embedder::input_of(event));
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (pipeline, event);
    }

    /// The constellation forwards to `pipeline` the user's choice in a menu of the window (for
    /// instance "copy the address of the link"): a command of the user that writes to the
    /// clipboard (check 28).
    pub(crate) fn note_menu_choice(
        &self,
        pipeline: PipelineId,
        answer: &embedder_traits::EmbedderControlResponse,
    ) {
        #[cfg(feature = "multiprocess")]
        if let Some(record) = &self.process_record {
            record.note_input(pipeline, preck_broker::embedder::input_of_answer(answer));
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (pipeline, answer);
    }

    pub(crate) fn id(&self) -> ScriptEventLoopId {
        self.id
    }

    pub(crate) fn is_private(&self) -> bool {
        self.is_private
    }

    /// Whether this event loop's pages are private and their session is over, `current` being
    /// the number of the session now.
    pub(crate) fn is_of_ended_session(&self, current: u64) -> bool {
        self.is_private && self.private_session != current
    }

    pub(crate) fn private_session(&self) -> u64 {
        self.private_session
    }

    /// Whether this event loop runs in a content process of its own, so that it can be lost
    /// without the first process being lost with it.
    pub(crate) fn is_in_own_process(&self) -> bool {
        self.background_hang_monitor_sender.is_some()
    }

    /// Send a message to the event loop.
    ///
    /// For an event loop in a process of its own this **does not wait for the process**: the message
    /// is put into the process's queue, and a thread of the first process that serves that process
    /// only writes it. A process that has not read what waits for it (it is hung, or has been
    /// taken over) makes this fail, as for a process that is gone, and every later send fails
    /// too: the process never gets a message that came after one that was dropped.
    pub fn send(&self, msg: ScriptThreadMessage) -> Result<(), SendError> {
        #[cfg(feature = "multiprocess")]
        self.note_what_lets_a_page_act(&msg);
        #[cfg(feature = "multiprocess")]
        if let Some(queued) = &self.queued_script_sender {
            return queued.send(msg);
        }
        self.script_chan.send(msg)
    }

    /// A test of the whole engine sees from this what the process's record said of a page at the
    /// moment that the page could begin to act on it (`preck_broker::trail`).
    #[cfg(feature = "multiprocess")]
    fn note_what_lets_a_page_act(&self, msg: &ScriptThreadMessage) {
        let Some(record) = &self.process_record else {
            return;
        };
        match msg {
            ScriptThreadMessage::SpawnPipeline(info) => {
                record.note_step(info.new_pipeline_id, Step::SentToProcess);
                record.note_sent_load("SpawnPipeline", &info.load_data);
            },
            ScriptThreadMessage::NavigateIframe(_, _, load_data, ..) => {
                record.note_sent_load("NavigateIframe", load_data);
            },
            ScriptThreadMessage::SetDocumentActivity(pipeline, DocumentActivity::FullyActive) => {
                record.note_step(*pipeline, Step::Woken);
            },
            ScriptThreadMessage::SetDocumentActivity(pipeline, _) => {
                record.note_step(*pipeline, Step::ToldNotActive);
            },
            _ => {},
        }
    }

    /// If this is [`EventLoop`] is in another process, send a message to its `BackgroundHangMonitor`,
    /// otherwise do nothing.
    pub(crate) fn send_message_to_background_hang_monitor(
        &self,
        message: &BackgroundHangMonitorControlMsg,
    ) {
        #[cfg(feature = "multiprocess")]
        if let Some(queued) = &self.queued_hang_monitor_sender {
            // Through the process's queue, as `send` does.
            if let Err(error) = queued.send(message.clone()) {
                error!("Could not send message ({message:?}) to BHM: {error}");
            }
            return;
        }
        if let Some(background_hang_monitor_sender) = &self.background_hang_monitor_sender &&
            let Err(error) = background_hang_monitor_sender.send(message.clone())
        {
            error!("Could not send message ({message:?}) to BHM: {error}");
        }
    }
}

/// The constellation makes the page `page`, in a frame of the page `parent` of an event loop if
/// there is one: from now on the display lists of `parent` may embed it, and those of no other page
/// in `event_loops`, which are all that there are (docs/design/process-broker.md, check 18). This
/// must happen before the page is put into an event loop.
pub(crate) fn place_page(
    event_loops: &[Rc<EventLoop>],
    parent: Option<(&EventLoop, PipelineId)>,
    page: PipelineId,
) {
    for event_loop in event_loops {
        event_loop.forget_frame(page);
    }
    if let Some((event_loop, parent)) = parent {
        event_loop.hold_frame(parent, page);
    }
}

/// All of the information necessary to create a new script [`EventLoop`] in a new process.
#[derive(Deserialize, Serialize)]
#[cfg(feature = "multiprocess")]
pub struct NewScriptEventLoopProcessInfo {
    pub initial_script_state: InitialScriptState,
    pub constellation_to_bhm_receiver: GenericReceiver<BackgroundHangMonitorControlMsg>,
    pub bhm_to_constellation_sender: GenericSender<HangAlert>,
    pub lifeline_sender: GenericSender<()>,
    pub opts: Opts,
    pub prefs: Box<Preferences>,
    /// The broken image icon data that is used to create an image to show in place of broken images.
    pub broken_image_icon_data: ResourceBytes,
    /// With it, the process has WebAssembly modules compiled (issue #1990).
    pub wasm_compiler: Option<GenericSender<CompilerRequest>>,
    /// With it, the process plays media in a media process of its own (issue #460).
    pub media: Option<MediaProcessInfo>,
    /// The process was given the pipe that its sound goes through
    /// (`docs/design/media-rust.md`).
    pub sound: bool,
}

/// What the constellation sends to a content process must never make its own thread wait (F31, the
/// second review of #511, item 5). The wiring of [`EventLoop`] has a test of its own: an event
/// loop of a process whose script port and hang monitor's port are never read.
#[cfg(all(test, feature = "multiprocess"))]
pub(crate) mod tests {
    use std::rc::Rc;
    use std::sync::{Arc, Once, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use background_hang_monitor_api::BackgroundHangMonitorControlMsg;
    use embedder_traits::ViewportDetails;
    use net_traits::request::{BodySource, RequestBody};
    use preck_broker::ProcessRecord;
    use script_traits::ScriptThreadMessage;
    use servo_base::generic_channel::{GenericReceiver, channel, use_ipc};
    use servo_base::id::{
        BrowsingContextId, Index, PipelineId, PipelineNamespace, PipelineNamespaceId,
        TEST_SCRIPT_EVENT_LOOP_ID, TEST_WEBVIEW_ID,
    };
    use servo_config::opts::{self, Opts};
    use servo_constellation_traits::{
        IFrameLoadInfo, IFrameLoadInfoWithData, LoadData, NavigationHistoryBehavior,
        ScriptToConstellationMessage,
    };
    use servo_url::ServoUrl;

    use super::{EventLoop, place_page};

    /// Channels between processes, as in the engine with several processes: with crossbeam
    /// channels there is no socket to fill, and a plain send would never wait.
    ///
    /// The options of a program are set once, and the first channel that is made reads them:
    /// every test of this crate that makes a channel calls this before it does.
    pub(crate) fn ipc() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            opts::initialize_options(Opts {
                multiprocess: true,
                ..Opts::default()
            });
        });
        assert!(use_ipc(), "the channels are between processes");
    }

    /// The event loop of a process with `record`, and its two ports.
    pub(crate) fn event_loop_of(
        record: Arc<ProcessRecord>,
    ) -> (
        EventLoop,
        GenericReceiver<ScriptThreadMessage>,
        GenericReceiver<BackgroundHangMonitorControlMsg>,
    ) {
        ipc();
        let (script_chan, script_port) = channel().expect("a port");
        let (hang_monitor, hang_monitor_port) = channel().expect("a port");
        let event_loop = EventLoop::for_process(
            script_chan,
            TEST_SCRIPT_EVENT_LOOP_ID,
            false,
            hang_monitor,
            Some(record),
        );
        (event_loop, script_port, hang_monitor_port)
    }

    /// A process may use the number of a closed page again, for a page elsewhere.
    #[test]
    fn a_page_is_in_the_frame_that_it_was_made_in_last_and_in_no_other() {
        let page = |index| PipelineId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(index).expect("an index"),
        };
        let records = [ProcessRecord::quiet("one"), ProcessRecord::quiet("two")];
        let (one, _script_one, _hang_one) = event_loop_of(records[0].clone());
        let (two, _script_two, _hang_two) = event_loop_of(records[1].clone());
        let event_loops = [Rc::new(one), Rc::new(two)];
        let [one, two] = &event_loops;
        let framed = page(3);

        place_page(&event_loops, Some((one, page(1))), framed);
        assert!(records[0].holds_frame(page(1), framed));
        place_page(&event_loops, Some((two, page(2))), framed);
        assert!(!records[0].holds_frame(page(1), framed));
        assert!(records[1].holds_frame(page(2), framed));
        // At the top of a tab.
        place_page(&event_loops, None, framed);
        assert!(!records[1].holds_frame(page(2), framed));
    }

    /// A `storage` event carries the key and the values, so it goes only from a process that could
    /// have changed the storage to one that could ask the storage for them.
    #[test]
    fn check_2_a_storage_event_goes_between_processes_that_hold_the_site_only() {
        let address = |url| ServoUrl::parse(url).expect("an address");
        let own = address("http://127.0.0.1/");
        let origin = own.origin();
        let records = ["one", "two", "other", "none"].map(ProcessRecord::quiet);
        records[0].hold_url(&own);
        records[1].hold_url(&own);
        records[2].hold_url(&address("http://127.0.0.2/"));
        // A process that has a blank page only holds no site.
        records[3].hold_url(&address("about:blank"));
        let [
            (one, _script_one, _hang_one),
            (two, _script_two, _hang_two),
            (other, _script_other, _hang_other),
            (none, _script_none, _hang_none),
        ] = records.map(event_loop_of);

        assert!(one.may_tell_of_storage(&two, &origin));
        assert!(two.may_tell_of_storage(&one, &origin));
        for without in [&other, &none] {
            assert!(
                !without.may_tell_of_storage(&one, &origin),
                "a page whose process does not hold the site told of a change"
            );
            assert!(
                !one.may_tell_of_storage(without, &origin),
                "a page whose process does not hold the site was told of a change"
            );
        }
    }

    /// What the constellation does to a process that has stopped reading both of its ports: 100
    /// animation ticks of 100 KiB each, and a message to the hang monitor. The thread that sends
    /// gets through them at once (a plain send into a port that is full waits for ever), and the
    /// messages went through the process's own queues, one for each port.
    #[test]
    fn an_event_loop_of_a_process_never_waits_for_a_port_that_is_not_read() {
        ipc();
        let record = ProcessRecord::quiet("event-loop-that-is-not-read");
        let (script_chan, _unread_script_port) = channel::<ScriptThreadMessage>().expect("a port");
        let (hang_monitor, _unread_hang_monitor_port) =
            channel::<BackgroundHangMonitorControlMsg>().expect("a port");
        let (done, finished) = mpsc::channel();
        // An `EventLoop` is not `Send`: it is made, used and dropped in the thread that sends.
        thread::spawn(move || {
            let start = Instant::now();
            let event_loop = EventLoop::for_process(
                script_chan,
                TEST_SCRIPT_EVENT_LOOP_ID,
                false,
                hang_monitor,
                Some(record),
            );
            let mut failed = 0;
            for _ in 0..100 {
                let tick = ScriptThreadMessage::TickAllAnimations(vec![TEST_WEBVIEW_ID; 25_000]);
                if event_loop.send(tick).is_err() {
                    failed += 1;
                }
            }
            event_loop
                .send_message_to_background_hang_monitor(&BackgroundHangMonitorControlMsg::Exit);
            let script = event_loop
                .queued_script_sender
                .as_ref()
                .expect("a process's script port is written through its queue");
            let hang_monitor = event_loop
                .queued_hang_monitor_sender
                .as_ref()
                .expect("a process's hang monitor port is written through its queue");
            let queued = (
                script.unsent() + script.written() + script.dropped(),
                hang_monitor.unsent() + hang_monitor.written() + hang_monitor.dropped(),
            );
            let _ = done.send((failed, queued, start.elapsed()));
        });
        let (failed, (script, hang_monitor), took) = finished
            .recv_timeout(Duration::from_secs(30))
            .expect("the thread that sends did not return: it waited for a port that is not read");
        assert_eq!(
            failed, 0,
            "100 messages of 100 KiB fit in the queue's 32 MiB"
        );
        assert_eq!(
            script, 100,
            "every tick went through the script port's queue"
        );
        assert_eq!(
            hang_monitor, 1,
            "the hang monitor's message went through its queue"
        );
        assert!(took < Duration::from_secs(10), "the sends took {took:?}");
    }

    /// The body of a form that targets an iframe goes to the page's process through the parent's:
    /// when the parent sends the load back, a chunk of the body that cannot be read is still
    /// counted against who wrote it, and not against the parent.
    #[test]
    fn the_body_of_a_load_that_is_sent_to_an_iframes_parent_keeps_its_writer() {
        ipc();
        PipelineNamespace::install(PipelineNamespaceId(9));
        let parent = ProcessRecord::quiet("parent");
        let writer = ProcessRecord::quiet("writer");
        let url = ServoUrl::parse("http://127.0.0.1/page.html").expect("an address");
        let webview = TEST_WEBVIEW_ID;
        let page = PipelineId::new();
        parent.set_own_namespace(PipelineNamespaceId(9));
        parent.hold_url(&url);
        parent.hold_pipeline(page, webview, &url);
        let frame = BrowsingContextId::new();
        let load = |report| {
            let (stream, _) = ipc_channel::ipc::channel().expect("a channel");
            let mut body = RequestBody::new(stream, BodySource::Object, None);
            body.set_unreadable_report(report);
            // A content process cannot say that the first process started a load.
            let mut load = LoadData::new_for_no_page(url.clone());
            load.creator_pipeline_id = Some(page);
            load.data = Some(body);
            load
        };

        let (script_chan, _script_port) = channel::<ScriptThreadMessage>().expect("a port");
        let (hang_monitor, _hang_monitor_port) =
            channel::<BackgroundHangMonitorControlMsg>().expect("a port");
        let event_loop = EventLoop::for_process(
            script_chan,
            TEST_SCRIPT_EVENT_LOOP_ID,
            false,
            hang_monitor,
            Some(parent.clone()),
        );
        let sent = event_loop.navigate_iframe(
            page,
            frame,
            load(writer.unreadable_report()),
            NavigationHistoryBehavior::Push,
            None,
        );
        assert!(sent.expect("the load is sent"));

        let loaded = IFrameLoadInfoWithData {
            info: IFrameLoadInfo {
                parent_pipeline_id: page,
                browsing_context_id: frame,
                webview_id: webview,
                new_pipeline_id: PipelineId::new(),
                inherited_secure_context: None,
                history_handling: NavigationHistoryBehavior::Push,
                target_snapshot_params: Default::default(),
                name: None,
                frame_request: None,
            },
            // What the parent writes in the report is not used.
            load_data: load(parent.unreadable_report()),
            viewport_details: ViewportDetails::default(),
        };
        let message = ScriptToConstellationMessage::ScriptLoadedURLInIFrame(loaded);
        let Some((_, _, ScriptToConstellationMessage::ScriptLoadedURLInIFrame(passed))) =
            preck_broker::constellation::rule(&parent, (webview, page, message))
        else {
            panic!("the load was refused: {:?}", parent.refusals());
        };
        passed
            .load_data
            .data
            .expect("a body")
            .unreadable_report()
            .tell("not a message");
        assert_eq!(writer.refused(), 1);
        assert_eq!(parent.refused(), 0);
    }
}
