/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the constellation asks of `preck-process`, the crate through which every child process is
//! started (`docs/design/process-launch.md`, issue #90).
//!
//! This file used to start the process itself, with `gaol` for a sandbox. It now says what is to
//! run in the child, and of which kind; starting it, its first channel, its lifetime and the hook
//! where a lockdown is applied before it receives anything are the crate's.

use std::io::PipeWriter;

use ipc_channel::IpcError;
use preck_process::{ChildKind, Confinement, Launcher};
use serde::{Deserialize, Serialize};
use servo_config::opts::{self, Opts};
use servo_config::prefs::Preferences;

use crate::event_loop::NewScriptEventLoopProcessInfo;
use crate::media_processes::MediaProcessContent;
use crate::process_manager::Process;
use crate::serviceworker::ServiceWorkerUnprivilegedContent;
use crate::sharedworker::SharedWorkerUnprivilegedContent;

#[derive(Deserialize, Serialize)]
#[expect(clippy::large_enum_variant)]
pub enum UnprivilegedContent {
    ScriptEventLoop(NewScriptEventLoopProcessInfo),
    ServiceWorker(ServiceWorkerUnprivilegedContent),
    SharedWorker(SharedWorkerUnprivilegedContent),
    Media(MediaProcessContent),
}

impl UnprivilegedContent {
    pub fn opts(&self) -> Opts {
        match self {
            UnprivilegedContent::ScriptEventLoop(content) => content.opts.clone(),
            UnprivilegedContent::ServiceWorker(content) => content.opts.clone(),
            UnprivilegedContent::SharedWorker(content) => content.opts.clone(),
            UnprivilegedContent::Media(content) => content.opts.clone(),
        }
    }

    pub fn prefs(&self) -> &Preferences {
        match self {
            UnprivilegedContent::ScriptEventLoop(content) => &content.prefs,
            UnprivilegedContent::ServiceWorker(content) => &content.prefs,
            UnprivilegedContent::SharedWorker(content) => &content.prefs,
            UnprivilegedContent::Media(content) => &content.prefs,
        }
    }

    /// What kind of process this content runs in.
    pub fn kind(&self) -> ChildKind {
        match self {
            UnprivilegedContent::ScriptEventLoop(_) => ChildKind::Content,
            UnprivilegedContent::ServiceWorker(_) | UnprivilegedContent::SharedWorker(_) => {
                ChildKind::Worker
            },
            UnprivilegedContent::Media(_) => ChildKind::Media,
        }
    }
}

/// Start a child process for `content`, and return it once it has started. A child that cannot
/// start is an error that begins "Could not start a content process" (or a worker process) and
/// says why, and the child is ended.
///
/// The program that serves as the child is the one that the embedder named in
/// [`Opts::content_process_program`]. `--sandbox` asks for a lockdown, which the crate applies
/// before the child receives anything, or says that this build has none for this system.
pub fn spawn_multiprocess(content: UnprivilegedContent) -> Result<Process, IpcError> {
    spawn_with_sound(content, None)
}

/// [`spawn_multiprocess`], for a child that is given the pipe of its sound.
pub(crate) fn spawn_with_sound(
    content: UnprivilegedContent,
    sound: Option<PipeWriter>,
) -> Result<Process, IpcError> {
    let opts = opts::get();
    let mut launcher = Launcher::new().program(opts.content_process_program.clone());
    if let Some(sound) = sound {
        launcher = launcher.sound(sound);
    }
    let confinement = Confinement::from(opts.sandbox);
    Ok(launcher.spawn(content.kind(), confinement, content)?)
}
