/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::sync::Arc;

use crossbeam_channel::{Receiver, Select};
use log::{debug, info};
use preck_broker::{LifelineTimes, ProcessRecord};
pub(crate) use preck_process::ChildProcess as Process;
use profile_traits::mem::ProfilerChan;
use servo_base::generic_channel::GenericReceiver;
use servo_base::id::ScriptEventLoopId;

use crate::content_sound::ContentSound;
use crate::serviceworker_updates::ServiceWorkerManagerKey;

/// Says once that a process has ended and has been collected.
type ProcessReceiver = Receiver<()>;

/// What a child process was started for. When the process ends, this says whose work was lost.
#[derive(Debug)]
pub(crate) enum ProcessOwner {
    /// A script event loop: the pages of one or more tabs run in it.
    ScriptEventLoop(ScriptEventLoopId),
    /// The service worker manager of one origin and kind, and the private session in which it
    /// was started.
    ServiceWorkerManager {
        key: ServiceWorkerManagerKey,
        private_session: u64,
    },
}

struct Child {
    ended: ProcessReceiver,
    owner: ProcessOwner,
    /// The first process's end of the sound of a content process, which ends with this entry.
    sound: Option<Box<dyn ContentSound>>,
}

pub(crate) struct ProcessManager {
    processes: Vec<Child>,
    mem_profiler_chan: ProfilerChan,
}

impl ProcessManager {
    pub fn new(mem_profiler_chan: ProfilerChan) -> Self {
        Self {
            processes: vec![],
            mem_profiler_chan,
        }
    }

    /// Watch `process`, whose lifeline is `lifeline`, on threads of its own
    /// ([`preck_broker::watch_lifeline`]): the constellation hears of it only when it has ended.
    ///
    /// `record` is what the first process knows of the process. Before the process is collected,
    /// the reporters that it registered with the memory profiler are taken out of it and their
    /// names are let go (check 31). That has to come first: `system-content-<number>` holds the
    /// number of the process, which the system may give to the next process as soon as this one
    /// is collected. A reporter whose registration is still on its way is one of a process that
    /// is gone, and the profiler drops it at its next report.
    pub fn add(
        &mut self,
        lifeline: GenericReceiver<()>,
        process: Process,
        owner: ProcessOwner,
        record: Arc<ProcessRecord>,
    ) {
        let pid = process.pid();
        // Whose process a later line about `pid` speaks of (issue #1882).
        info!(target: "preck::window", "Process {pid} is started for {owner:?}");
        let (ended_sender, ended_receiver) = crossbeam_channel::bounded(1);
        let profiler = self.mem_profiler_chan.clone();
        let released = record.clone();
        preck_broker::watch_lifeline(
            process,
            lifeline,
            Some(record),
            LifelineTimes::default(),
            move || {
                debug!("Removing process pid={pid}");
                preck_broker::profilers::unregister_reporters(&released, &profiler);
            },
            move || {
                let _ = ended_sender.send(());
            },
        );
        self.processes.push(Child {
            ended: ended_receiver,
            owner,
            sound: None,
        });
    }

    /// The sound of the content process of `event_loop`, to be ended when the process has.
    pub fn set_sound(&mut self, event_loop: ScriptEventLoopId, sound: Box<dyn ContentSound>) {
        if let Some(child) = self.processes.iter_mut().find(
            |child| matches!(child.owner, ProcessOwner::ScriptEventLoop(id) if id == event_loop),
        ) {
            child.sound = Some(sound);
        }
    }

    /// Silences, or lets be heard, the sound of every content process as `muted` says.
    pub fn set_sound_muted(&self, muted: impl Fn(ScriptEventLoopId) -> Option<bool>) {
        for child in &self.processes {
            if let (ProcessOwner::ScriptEventLoop(event_loop), Some(sound)) =
                (&child.owner, &child.sound) &&
                let Some(muted) = muted(*event_loop)
            {
                sound.set_muted(muted);
            }
        }
    }

    pub fn register<'a>(&'a self, select: &mut Select<'a>) {
        for child in &self.processes {
            select.recv(&child.ended);
        }
    }

    pub fn receiver_at(&self, index: usize) -> &ProcessReceiver {
        &self.processes[index].ended
    }

    /// Take a process that has ended off the list. Returns what it was started for, so that the
    /// caller can tell whose work was lost.
    #[servo_tracing::instrument(skip_all)]
    pub fn remove(&mut self, index: usize) -> ProcessOwner {
        self.processes.swap_remove(index).owner
    }
}
