// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the process that compiles a WebAssembly module and the process that asked for it
//! share (issue #1990): the engine's settings, what comes back, and what the asker checks
//! before it loads it.
//!
//! The checks are guards against faults of our own, such as two replies that were crossed.
//! They are no defence against a compiler that was taken over: loading runs what it is given.
//! That is safe only if the reply comes from a compiler that nothing but the asker's own bytes
//! has reached.

use ipc_channel::ipc::{IpcReceiver, IpcSender};
use serde::{Deserialize, Serialize};

#[cfg(feature = "engine")]
mod engine;

#[cfg(feature = "compile")]
pub use crate::engine::compile;
#[cfg(feature = "engine")]
pub use crate::engine::{FEATURES_ON, REFERENCE_HEAP, config, load};

/// The largest compiled code of one module that is loaded.
pub const ARTIFACT_BYTES: usize = 256 * 1024 * 1024;

/// What a compiler process is sent once it is locked down: its ends of the two channels to the
/// one that asked, and to nobody else.
#[derive(Deserialize, Serialize)]
pub struct Task {
    /// The bytes of the one module.
    pub from_requester: IpcReceiver<Vec<u8>>,
    pub to_requester: IpcSender<Reply>,
}

/// What a compiler answers.
#[derive(Deserialize, Serialize)]
pub enum Reply {
    /// The code of the module whose SHA-256 is `of`.
    Compiled { of: [u8; 32], artifact: Vec<u8> },
    /// The bytes are no module that can be compiled.
    Invalid(String),
}

/// What compiles for the process that asks: in the browser, a compiler process for each module.
pub trait Compiler: Send + Sync {
    /// The reply of a compiler that was given `bytes` and nothing else. Blocks until there is
    /// one. `None` if there will be none: the compiler reached a limit or could not be started,
    /// or `wanted` said no.
    fn compile(&self, bytes: &[u8], wanted: &dyn Fn() -> bool) -> Option<Reply>;
}

/// A compiler in the asking process, with no limits: for tests.
#[cfg(feature = "in-this-process")]
pub struct InThisProcess;

#[cfg(feature = "in-this-process")]
impl Compiler for InThisProcess {
    fn compile(&self, bytes: &[u8], _: &dyn Fn() -> bool) -> Option<Reply> {
        let engine = wasmtime::Engine::new(&config()).expect("the settings are valid");
        Some(compile(&engine, bytes))
    }
}
