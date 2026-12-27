/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::sync::Arc;
use std::thread::JoinHandle;

#[cfg(feature = "multiprocess")]
use ipc_channel::IpcError;
use net_traits::image_cache::ImageCacheFactory;
#[cfg(feature = "multiprocess")]
use preck_wasm_requests::CompilerRequest;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::GenericSender;
#[cfg(feature = "multiprocess")]
use servo_config::opts::{self, Opts};
#[cfg(feature = "multiprocess")]
use servo_config::{prefs, prefs::Preferences};
use servo_constellation_traits::{SWManagerSenders, ServiceWorkerManagerFactory};
use servo_url::ImmutableOrigin;

#[cfg(feature = "multiprocess")]
use crate::process_manager::Process;
#[cfg(feature = "multiprocess")]
use crate::sandboxing::UnprivilegedContent;
#[cfg(feature = "multiprocess")]
use crate::sandboxing::spawn_multiprocess;

/// Conceptually, this is glue to start an agent-cluster for a service worker agent.
/// <https://html.spec.whatwg.org/multipage/#obtain-a-service-worker-agent>
#[derive(Deserialize, Serialize)]
pub struct ServiceWorkerUnprivilegedContent {
    #[cfg(feature = "multiprocess")]
    pub opts: Opts,
    #[cfg(feature = "multiprocess")]
    pub prefs: Box<Preferences>,
    /// Where the manager has WebAssembly modules compiled, when it is a process (issue #1990).
    #[cfg(feature = "multiprocess")]
    pub wasm_compiler: Option<GenericSender<CompilerRequest>>,
    senders: SWManagerSenders,
    origin: ImmutableOrigin,
    lifeline_sender: Option<GenericSender<()>>,
}

/// A service worker manager that has been started, and the lifeline that tells the
/// constellation that its process is alive.
pub struct RunningServiceWorkerManager {
    thread: Option<JoinHandle<()>>,
    _lifeline: Option<GenericSender<()>>,
}

impl RunningServiceWorkerManager {
    /// Wait until the manager has ended, then close the lifeline. Returns at once if the thread
    /// of the manager could not be started.
    pub fn join(self) -> std::thread::Result<()> {
        match self.thread {
            Some(thread) => thread.join(),
            None => Ok(()),
        }
    }
}

impl ServiceWorkerUnprivilegedContent {
    pub fn new(
        senders: SWManagerSenders,
        origin: ImmutableOrigin,
        lifeline_sender: Option<GenericSender<()>>,
    ) -> ServiceWorkerUnprivilegedContent {
        ServiceWorkerUnprivilegedContent {
            #[cfg(feature = "multiprocess")]
            opts: opts::get().for_content_process(),
            #[cfg(feature = "multiprocess")]
            prefs: Box::new(prefs::get().for_content_process()),
            #[cfg(feature = "multiprocess")]
            wasm_compiler: None,
            senders,
            origin,
            lifeline_sender,
        }
    }

    /// Start the agent-cluster. In a process of its own, the caller waits for the manager with
    /// [`RunningServiceWorkerManager::join`]; until it has ended, the lifeline stays open, so
    /// the constellation can tell that the process is alive.
    pub fn start<SWF>(
        self,
        image_cache_factory: Arc<dyn ImageCacheFactory>,
    ) -> RunningServiceWorkerManager
    where
        SWF: ServiceWorkerManagerFactory,
    {
        RunningServiceWorkerManager {
            thread: SWF::create(self.senders, self.origin, image_cache_factory),
            _lifeline: self.lifeline_sender,
        }
    }

    /// Start the agent-cluster in it's own process.
    #[cfg(feature = "multiprocess")]
    pub fn spawn_multiprocess(self) -> Result<Process, IpcError> {
        spawn_multiprocess(UnprivilegedContent::ServiceWorker(self))
    }
}
