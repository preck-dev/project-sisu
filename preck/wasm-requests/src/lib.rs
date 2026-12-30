// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a process asks the first process for its compilers with, and the asking side.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ipc_channel::ipc::IpcSender;
use preck_wasm_compiler::{Compiler, Reply};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericReceiver, GenericSender, TryReceiveError};

#[cfg(feature = "service")]
pub mod service;

/// The asker's ends of the two channels to its compiler. The receiving end is a
/// [`GenericReceiver`]: the first process's gate turns away a request whose answer would carry a
/// plain `IpcReceiver`, which it cannot queue.
pub type CompilerChannels = (IpcSender<Vec<u8>>, GenericReceiver<Reply>);

/// What the first process is asked. `requester` and `share` are written by the first process's
/// gate (or are 0, the first process itself), never taken from a process.
#[derive(Debug, Deserialize, Serialize)]
pub enum CompilerRequest {
    /// Start a compiler. `number` is the asker's own name for the compile. The answer is `None`
    /// if there will be no compiler.
    Start {
        requester: u64,
        /// Whose turn the compile is: one for a window that the person opened, with its frames
        /// and workers and every window that its pages open, however many processes they are in.
        share: u64,
        number: u64,
        reply: GenericSender<Option<CompilerChannels>>,
    },
    /// The compile is over or no longer wanted: end its compiler. Sent for every `Start`.
    Stop { requester: u64, number: u64 },
    /// The asking process is gone. Only the first process says so.
    Gone { requester: u64 },
}

/// How often a wait looks whether the module is still wanted.
const LOOK: Duration = Duration::from_millis(20);

/// The [`Compiler`] that has the first process start a compiler process for each module.
pub struct Client {
    requests: Mutex<GenericSender<CompilerRequest>>,
    next: AtomicU64,
}

impl Client {
    pub fn new(requests: GenericSender<CompilerRequest>) -> Client {
        Client {
            requests: Mutex::new(requests),
            next: AtomicU64::new(0),
        }
    }

    fn send(&self, request: CompilerRequest) -> Option<()> {
        let requests = self.requests.lock().unwrap_or_else(PoisonError::into_inner);
        requests.send(request).ok()
    }
}

/// Sends the `Stop` of one compile when it goes.
struct Stop<'a>(&'a Client, u64);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        let _ = self.0.send(CompilerRequest::Stop {
            requester: 0,
            number: self.1,
        });
    }
}

impl Compiler for Client {
    fn compile(&self, bytes: &[u8], wanted: &dyn Fn() -> bool) -> Option<Reply> {
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let (reply, answer) = generic_channel::channel()?;
        self.send(CompilerRequest::Start {
            requester: 0,
            share: 0,
            number,
            reply,
        })?;
        let _stop = Stop(self, number);
        let (to_compiler, from_compiler) = loop {
            if !wanted() {
                return None;
            }
            match answer.try_recv_timeout(LOOK) {
                Ok(channels) => break channels?,
                Err(TryReceiveError::Empty) => {},
                Err(TryReceiveError::ReceiveError(_)) => return None,
            }
        };
        to_compiler.send(bytes.to_vec()).ok()?;
        loop {
            if !wanted() {
                return None;
            }
            match from_compiler.try_recv_timeout(LOOK) {
                Ok(reply) => return Some(reply),
                Err(TryReceiveError::Empty) => {},
                Err(TryReceiveError::ReceiveError(_)) => return None,
            }
        }
    }
}
