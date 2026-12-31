// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The lockdown of the process that compiles one WebAssembly module (issue #1990).
//!
//! The process runs a compiler on bytes that a page chose. It is given its channels after it has
//! locked itself down. Its **limits** are held by the system: its memory and its processor time.
//! At either the process ends, or its allocation fails and it aborts. The wall time is held by
//! whoever started it, and so is the limit on its threads on Windows
//! ([`ChildProcess::threads_over_limit`](crate::ChildProcess::threads_over_limit)). How the rest
//! is held is each system's: [`linux.rs`] and [`windows.rs`].
//!
//! [`linux.rs`]: ../src/compiler_lockdown/linux.rs
//! [`windows.rs`]: ../src/compiler_lockdown/windows.rs

#[cfg_attr(target_os = "linux", path = "compiler_lockdown/linux.rs")]
#[cfg_attr(windows, path = "compiler_lockdown/windows.rs")]
mod system;

const DEFAULT_MEMORY: u64 = 2 << 30;
const DEFAULT_CPU_SECONDS: u64 = 60;

/// The limits of a compiler. Give it to the launcher of a compiler child
/// ([`Launcher::lockdown`](crate::Launcher::lockdown)).
#[derive(Clone, Copy, Debug)]
pub struct CompilerLockdown {
    max_memory: u64,
    max_cpu_seconds: u64,
}

impl Default for CompilerLockdown {
    fn default() -> CompilerLockdown {
        CompilerLockdown::new()
    }
}

impl CompilerLockdown {
    pub fn new() -> CompilerLockdown {
        CompilerLockdown {
            max_memory: DEFAULT_MEMORY,
            max_cpu_seconds: DEFAULT_CPU_SECONDS,
        }
    }

    /// The most memory that the process writes, in bytes.
    pub fn max_memory(mut self, bytes: u64) -> CompilerLockdown {
        self.max_memory = bytes;
        self
    }

    /// The most processor time, in seconds.
    pub fn max_cpu_seconds(mut self, seconds: u64) -> CompilerLockdown {
        self.max_cpu_seconds = seconds;
        self
    }
}
