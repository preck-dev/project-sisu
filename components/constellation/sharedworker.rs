/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::thread::JoinHandle;

use crossbeam_channel::Sender;
use layout_api::ScriptThreadFactory;
use net_traits::ResourceThreads;
use net_traits::image_cache::ImageCacheFactory;
#[cfg(feature = "multiprocess")]
use preck_wasm_requests::CompilerRequest;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericCallback, GenericSender, SendError};
use servo_base::id::{PipelineId, ScriptEventLoopId};
#[cfg(feature = "multiprocess")]
use servo_config::opts::{self, Opts};
#[cfg(feature = "multiprocess")]
use servo_config::{prefs, prefs::Preferences};
use servo_constellation_traits::{
    ServiceWorkerManagerFactory, SharedWorkerLifeline, SharedWorkerManagerMessage,
    SharedWorkerManagerSenders,
};
use servo_url::ImmutableOrigin;

use crate::Constellation;
use crate::constellation_webview::ManagerShare;
use crate::manager_sender::ManagerSender;
#[cfg(feature = "multiprocess")]
use crate::sandboxing::{UnprivilegedContent, spawn_multiprocess};

/// What the first process knows of the process of a worker manager, shared or service.
#[cfg(feature = "multiprocess")]
pub(crate) type SharedWorkerRecord = std::sync::Arc<preck_broker::ProcessRecord>;
#[cfg(not(feature = "multiprocess"))]
pub(crate) type SharedWorkerRecord = std::convert::Infallible;

pub(crate) enum SharedWorkerManagerHost {
    Thread(JoinHandle<()>),
    /// The thread of its lifeline owns the process.
    #[cfg(feature = "multiprocess")]
    Process,
}

/// What the constellation keeps of a shared worker manager that it sends to.
pub(crate) struct SharedWorkerManagerHandle {
    pub(crate) id: ScriptEventLoopId,
    pub(crate) sender: ManagerSender<SharedWorkerManagerMessage>,
    /// The pages that have connected to a worker of this manager.
    pub(crate) owners: HashSet<PipelineId>,
    /// A worker with `extendedLifetime` was asked for, which goes on without a page.
    pub(crate) stays: bool,
    /// Whose turn its WebAssembly compiles are.
    pub(crate) compile_share: ManagerShare,
}

// Wherever the constellation lets go of a manager, its pages are let go of too.
impl Drop for SharedWorkerManagerHandle {
    fn drop(&mut self) {
        net_traits::third_party::worker_manager_ended(self.id);
    }
}

struct ManagerExit {
    id: ScriptEventLoopId,
    sender: Sender<ScriptEventLoopId>,
}

impl Drop for ManagerExit {
    fn drop(&mut self) {
        let _ = self.sender.send(self.id);
    }
}

/// <https://html.spec.whatwg.org/multipage/#shared-worker-manager>
#[derive(Deserialize, Serialize)]
pub struct SharedWorkerUnprivilegedContent {
    #[cfg(feature = "multiprocess")]
    pub opts: Opts,
    #[cfg(feature = "multiprocess")]
    pub prefs: Box<Preferences>,
    /// Where the manager has WebAssembly modules compiled, when it is a process (issue #1990).
    #[cfg(feature = "multiprocess")]
    pub wasm_compiler: Option<GenericSender<CompilerRequest>>,
    senders: SharedWorkerManagerSenders,
    origin: ImmutableOrigin,
}

impl SharedWorkerUnprivilegedContent {
    pub(crate) fn spawn<STF: ScriptThreadFactory, SWF: ServiceWorkerManagerFactory>(
        constellation: &Constellation<STF, SWF>,
        origin: ImmutableOrigin,
        resource_threads: ResourceThreads,
        id: ScriptEventLoopId,
        exit_sender: Sender<ScriptEventLoopId>,
        // Whose turn the manager's WebAssembly compiles are, which the constellation may move.
        #[cfg_attr(not(feature = "multiprocess"), expect(unused_variables))] compile_share: Arc<
            AtomicU64,
        >,
        admit: impl FnOnce(&mut SharedWorkerManagerSenders) -> Option<SharedWorkerRecord>,
    ) -> Result<
        (
            ManagerSender<SharedWorkerManagerMessage>,
            SharedWorkerManagerHost,
        ),
        SendError,
    > {
        let (sender, receiver) = generic_channel::channel().ok_or(SendError::Disconnected)?;
        #[cfg(feature = "multiprocess")]
        let multiprocess = opts::get().multiprocess;
        #[cfg(not(feature = "multiprocess"))]
        let multiprocess = false;
        let (lifeline, lifeline_receiver) = if multiprocess {
            let (lifeline, receiver) = generic_channel::channel().ok_or(SendError::Disconnected)?;
            (SharedWorkerLifeline::Process(lifeline), Some(receiver))
        } else {
            let exit = ManagerExit {
                id,
                sender: exit_sender.clone(),
            };
            let callback = GenericCallback::new(move |_| {
                let _keep_alive = &exit;
            })?;
            (SharedWorkerLifeline::Thread(callback), None)
        };
        // In a statement of its own, so that the lock of the preferences is let go at once.
        #[cfg(feature = "multiprocess")]
        let prefs = Box::new(prefs::get().for_content_process());
        let content = Self {
            #[cfg(feature = "multiprocess")]
            opts: opts::get().for_content_process(),
            #[cfg(feature = "multiprocess")]
            prefs,
            #[cfg(feature = "multiprocess")]
            wasm_compiler: None,
            senders: SharedWorkerManagerSenders {
                resource_threads,
                paint_api: constellation.paint_proxy.cross_process_paint_api.clone(),
                system_font_service_sender: constellation.system_font_service.to_sender(),
                receiver,
                namespace_request_sender: constellation.namespace_ipc_sender.clone(),
                lifeline,
            },
            origin,
        };
        let mut content = content;
        // The first process's own channels become the manager's own gates, when the manager is a
        // process (docs/design/process-broker.md, check 37).
        let record = admit(&mut content.senders);
        #[cfg(feature = "multiprocess")]
        {
            content.wasm_compiler = constellation
                .wasm_compiler
                .clone()
                .zip(record.as_ref())
                .map(|(target, record)| {
                    preck_broker::admit_wasm_compiler(record, compile_share, target)
                });
        }
        #[cfg(feature = "multiprocess")]
        if let Some(lifeline_receiver) = lifeline_receiver {
            let process = spawn_multiprocess(UnprivilegedContent::SharedWorker(content))?;
            let sender = ManagerSender::new(sender, record.as_ref(), "shared-worker-manager-port");
            preck_broker::watch_lifeline(
                process,
                lifeline_receiver,
                record,
                preck_broker::LifelineTimes::default(),
                // Nothing is kept under the number of a manager's process.
                || {},
                move || {
                    let _ = exit_sender.send(id);
                },
            );
            return Ok((sender, SharedWorkerManagerHost::Process));
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = (record, lifeline_receiver, exit_sender);
        let thread = content.start::<STF>(constellation.image_cache_factory.clone());
        Ok((
            ManagerSender::Thread(sender),
            SharedWorkerManagerHost::Thread(thread),
        ))
    }

    pub fn start<STF: ScriptThreadFactory>(
        self,
        image_cache_factory: Arc<dyn ImageCacheFactory>,
    ) -> JoinHandle<()> {
        STF::create_shared_worker_manager(self.senders, self.origin, image_cache_factory)
    }
}
