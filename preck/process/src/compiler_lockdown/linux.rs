// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The compiler's lockdown on Linux. It needs to open nothing, so no file can be opened at all
//! and no rule over paths is needed: this does not depend on user namespaces or Landlock.
//!
//! * **Limits:** `RLIMIT_DATA` for the memory that the process writes, `RLIMIT_CPU`.
//! * **One thread:** the filter refuses every new one, and that is what holds it:
//!   `RLIMIT_NPROC` counts all of the user's here. The first process's look at the count, every
//!   100 ms, is only a second one.
//! * **Nobody of the same user reaches it:** from its lockdown on it is not dumpable, so it
//!   cannot be traced, its memory cannot be written and it leaves no core.
//! * **System calls:** the common base of every lockdown, and nothing more
//!   ([`crate::allow_list`]). No new machine code where the kernel can ban it.

use std::process::{Command, Stdio};
use std::{fs, io};

use seccompiler::apply_filter_all_threads;

use super::CompilerLockdown;
use crate::kind::ChildKind;
use crate::lockdown::Lockdown;
use crate::{allow_list, linux, media_lockdown};

const MEMORY_VARIABLE: &str = "PRECK_COMPILER_MAX_MEMORY";
const CPU_VARIABLE: &str = "PRECK_COMPILER_MAX_CPU_SECONDS";

/// The compiler runs on one thread, and its filter refuses another.
const THREADS: u64 = 1;

impl CompilerLockdown {
    /// What the child was told by [`Lockdown::prepare`].
    fn from_environment() -> io::Result<CompilerLockdown> {
        let number = |name: &str| {
            std::env::var(name)
                .ok()
                .and_then(|text| text.parse::<u64>().ok())
                .ok_or_else(|| {
                    io::Error::other(format!("the launcher did not give the limit {name}"))
                })
        };
        Ok(CompilerLockdown {
            max_memory: number(MEMORY_VARIABLE)?,
            max_cpu_seconds: number(CPU_VARIABLE)?,
        })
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

fn check(result: libc::c_int) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

impl Lockdown for CompilerLockdown {
    fn thread_limit(&self, _: ChildKind) -> Option<u64> {
        Some(THREADS)
    }

    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        only_compiler(kind)?;
        command
            .env(MEMORY_VARIABLE, self.max_memory.to_string())
            .env(CPU_VARIABLE, self.max_cpu_seconds.to_string())
            .stdin(Stdio::null());
        Ok(())
    }

    fn enter(&self, kind: ChildKind) -> io::Result<()> {
        only_compiler(kind)?;
        let told = CompilerLockdown::from_environment()?;
        // The system calls are filtered for every thread, the rest holds the one that asks.
        let threads = fs::read_dir("/proc/self/task")?.count();
        if threads != 1 {
            return Err(io::Error::other(format!(
                "the compiler process has {threads} threads; it must lock itself down before it \
                 starts any"
            )));
        }
        // First to be ended when memory is short. Before the process stops being dumpable,
        // after which its files under `/proc` are root's.
        fs::write("/proc/self/oom_score_adj", "1000")?;
        // SAFETY: `prctl` with these arguments reads nothing from memory.
        check(unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) })?;
        media_lockdown::drop_descriptors()?;
        // SAFETY: as above.
        check(unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) })?;
        media_lockdown::limit(libc::RLIMIT_CORE, 0)?;
        media_lockdown::limit(libc::RLIMIT_DATA, told.max_memory)?;
        media_lockdown::limit(libc::RLIMIT_CPU, told.max_cpu_seconds)?;
        // Two of them may keep two cores busy. A failure changes nothing that matters.
        // SAFETY: `setpriority` takes numbers only.
        unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
        // Pulley needs no machine code. A kernel before Linux 6.3 has no such ban; the filter
        // still refuses to map anything as code.
        let _ = linux::ban_new_machine_code();
        linux::name_in_the_handler(kind);
        linux::install_handler()?;
        let mut programs = linux::keep_the_handler_and_hide_clone3()?;
        programs.push(allow_list::no_new_threads()?);
        programs.push(allow_list::filter(allow_list::compiler_rules()?)?);
        for program in programs {
            apply_filter_all_threads(&program).map_err(|error| {
                io::Error::other(format!("the system call filter was refused: {error}"))
            })?;
        }
        Ok(())
    }
}
