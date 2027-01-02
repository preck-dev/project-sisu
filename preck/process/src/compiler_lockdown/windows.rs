// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The compiler's lockdown on Windows: the one of a content process under `--sandbox`
//! ([`WindowsLockdown::TURNED_ON`]), whose job also holds the compiler's limits. The child enters
//! that lockdown as every child does.
//!
//! **Threads** (`THREADS`, issue #2124): Windows has no limit on the threads of one process. A
//! job limits processes, memory and processor time, and no mitigation policy refuses a new
//! thread. So the first process counts them and ends a compiler that has more. That ends a
//! compiler that keeps more threads than it may until the next look. It does **not** hold
//! against one that was taken over and lets them end sooner. The job bounds the memory that the
//! process commits, such as a thread's stack and TEB, and not what the kernel holds for each
//! thread (its kernel stack and thread object): between two looks only the interval of the
//! count bounds that. The first process's wall time ends the compiler. The job's processor time
//! counts every thread's time in the process's own code, and not the system's time for making
//! them. A count that cannot be read ends nothing: the first process logs it, once for each
//! compiler, and the compiler goes on.

use std::io;
use std::process::Command;

use super::CompilerLockdown;
use crate::kind::ChildKind;
use crate::lockdown::{Inherited, Lockdown};
use crate::process::ChildProcess;
use crate::windows_lockdown::{JobBudget, WindowsLockdown};

/// The most threads of a compiler. It compiles on one; Windows may start a few more of its own
/// in any process (those that load its libraries), and so may a program that is put into it.
const THREADS: u64 = 16;

impl CompilerLockdown {
    fn inner(&self) -> io::Result<WindowsLockdown> {
        Ok(
            WindowsLockdown::from_description(WindowsLockdown::TURNED_ON)?.with_budget(JobBudget {
                memory: self.max_memory,
                cpu_seconds: Some(self.max_cpu_seconds),
            }),
        )
    }
}

fn only_compiler(kind: ChildKind) -> io::Result<()> {
    if kind == ChildKind::Compiler {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "the lockdown of the compiler is not one of a {}",
            kind.label()
        )))
    }
}

impl Lockdown for CompilerLockdown {
    fn thread_limit(&self, _: ChildKind) -> Option<u64> {
        Some(THREADS)
    }

    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        only_compiler(kind)?;
        self.inner()?.prepare(kind, command)
    }

    fn start(
        &self,
        kind: ChildKind,
        command: &mut Command,
        inherited: &Inherited,
    ) -> io::Result<ChildProcess> {
        self.inner()?.start(kind, command, inherited)
    }

    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> io::Result<()> {
        self.inner()?.adopt(kind, child)
    }

    fn enter(&self, kind: ChildKind) -> io::Result<()> {
        only_compiler(kind)?;
        self.inner()?.enter(kind)
    }
}
