// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! **Check 68, the WebAssembly compilers of a content process** (issue #1990,
//! `docs/design/process-broker/1990-compiler.md`).
//!
//! A content process has at most [`MOST_COMPILES`] compiles that run or wait. The first process
//! names the asker itself, so that a process stops only its own, and is told when the asker is
//! gone, which ends what it still had.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use preck_wasm_requests::CompilerRequest;
use servo_base::generic_channel::GenericSender;

use crate::gate::gate_direct_then;
use crate::record::ProcessRecord;

pub const CHANNEL: &str = "wasm-compiler";

/// How many compiles of one process may run or wait.
pub const MOST_COMPILES: usize = 2;

/// The number of the next asker. 0 is the first process.
static NEXT_REQUESTER: AtomicU64 = AtomicU64::new(1);

/// The process's own channel to what starts the compilers. `share` is whose turn its compiles
/// are (issue #2070), as the constellation knows it: processes with the same one wait as one.
/// It is read at each start, as the constellation moves that of a worker manager.
pub fn admit(
    record: &Arc<ProcessRecord>,
    share: Arc<AtomicU64>,
    target: GenericSender<CompilerRequest>,
) -> GenericSender<CompilerRequest> {
    let requester = NEXT_REQUESTER.fetch_add(1, Ordering::Relaxed);
    gate_direct_then(
        record,
        CHANNEL,
        target,
        move |record, message| rule(record, requester, share.load(Ordering::Relaxed), message),
        move |_, target| {
            let _ = target.send(CompilerRequest::Gone { requester });
        },
    )
}

/// The rule of the channel, for the asker that the first process calls `requester`.
fn rule(
    record: &Arc<ProcessRecord>,
    requester: u64,
    share: u64,
    message: CompilerRequest,
) -> Option<CompilerRequest> {
    match message {
        CompilerRequest::Start { number, reply, .. } => match record.start_compile(number) {
            Ok(()) => Some(CompilerRequest::Start {
                requester,
                share,
                number,
                reply,
            }),
            Err(reason) => {
                record.refuse_asked(CHANNEL, "Start", reason);
                let _ = reply.send(None);
                None
            },
        },
        // One is sent for a refused start too: nothing is said about it.
        CompilerRequest::Stop { number, .. } => record
            .end_compile(number)
            .then_some(CompilerRequest::Stop { requester, number }),
        CompilerRequest::Gone { .. } => {
            record.refuse(
                CHANNEL,
                "Gone",
                "only the first process says this".to_owned(),
            );
            None
        },
    }
}
