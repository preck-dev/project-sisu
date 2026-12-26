// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The compiler's lockdown on Windows: the one of a content process under `--sandbox`
//! ([`WindowsLockdown::TURNED_ON`]), whose job also holds the compiler's limits. The child enters
//! that lockdown as every child does.

use std::io;
use std::process::Command;

use super::CompilerLockdown;
use crate::kind::ChildKind;
use crate::lockdown::{Inherited, Lockdown};
use crate::process::ChildProcess;
use crate::windows_lockdown::{JobBudget, WindowsLockdown};

impl CompilerLockdown {
    fn inner(&self) -> io::Result<WindowsLockdown> {
        Ok(
            WindowsLockdown::from_description(WindowsLockdown::TURNED_ON)?.with_budget(JobBudget {
                memory: self.max_memory,
                cpu_seconds: self.max_cpu_seconds,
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
