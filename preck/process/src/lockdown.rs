// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::io;
use std::process::Command;
use std::sync::Arc;

use crate::kind::ChildKind;
use crate::process::ChildProcess;

/// The hook where a lockdown is applied to a child before any page data reaches it.
///
/// A lockdown is made of four parts, because no system confines a process from one side only:
/// what the launcher can do to a child before it exists, as it is made, and from outside once
/// it exists (a restricted token, the list of handles that it inherits and a job object on
/// Windows, namespaces and a cgroup on Linux), and what the child can only do to itself (a
/// system call filter). All four run only for a child that is to be locked down, and the
/// launcher sends that child nothing until all four have returned (the crate documentation
/// gives the order).
///
/// A hook that fails stops the start: the child is ended, and the failure is the error of
/// [`Launcher::spawn`](crate::Launcher::spawn), with the reason in its message. Every method has a
/// default that does nothing more than an unconfined start does, so that the lockdown of one
/// system implements what it needs.
pub trait Lockdown: Send + Sync {
    /// In the launcher, before the child is started: change how it is started.
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        let _ = (kind, command);
        Ok(())
    }

    /// In the launcher: start the child. The default is the start of a child with no lockdown:
    /// on Windows the child inherits the handles that `inherited` names and no other (issue
    /// #1066), and elsewhere `command` runs as Rust's `Command::spawn` runs it.
    ///
    /// A lockdown starts the child itself where the system takes what confines a process as
    /// arguments of the call that makes it, and Rust's `Command` cannot pass them. Windows is
    /// such a system: the token that a process runs under, the exact list of handles that it
    /// inherits and the policies that it cannot take off again are all given when it is made
    /// (issue #96, `docs/design/process-lockdown-windows.md`). `inherited` names the handles
    /// that the child needs from the launcher, which such a lockdown has to pass on.
    fn start(
        &self,
        kind: ChildKind,
        command: &mut Command,
        inherited: &Inherited,
    ) -> io::Result<ChildProcess> {
        start_unconfined(kind, command, inherited)
    }

    /// In the launcher, as soon as the child exists and before it is told anything: put the
    /// child under the limits that only the launcher can set.
    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> io::Result<()> {
        let _ = (kind, child);
        Ok(())
    }

    /// The most threads that a child of `kind` is to have, for the first process to hold it to
    /// ([`ChildProcess::threads_over_limit`]). `None`, the default, is no limit.
    fn thread_limit(&self, kind: ChildKind) -> Option<u64> {
        let _ = kind;
        None
    }

    /// In the child, before it receives any channel, option or preference: confine this process.
    /// It is called by [`enter`](crate::enter), so a child that skips `enter` is not confined. For
    /// that reason what only the child can do belongs here, and what must hold whatever the child
    /// does belongs in [`start`](Lockdown::start) or [`adopt`](Lockdown::adopt).
    fn enter(&self, kind: ChildKind) -> io::Result<()> {
        let _ = kind;
        Ok(())
    }
}

/// Start a child with no lockdown: what the launcher does without one, and what
/// [`Lockdown::start`] does unless a lockdown says otherwise.
///
/// On Windows the child is made with the written list of what it inherits. Rust's
/// `Command::spawn` would give it every handle of this process that may be inherited at that
/// moment (issue #1066). Of `command`, what `windows_create::create` uses counts: not what it
/// says about the standard streams or the flags.
#[cfg(windows)]
pub(crate) fn start_unconfined(
    kind: ChildKind,
    command: &mut Command,
    inherited: &Inherited,
) -> io::Result<ChildProcess> {
    let mut child = ChildProcess::listed_suspended(kind, command, inherited)?;
    if let Err(error) = child.resume() {
        child.kill();
        return Err(error);
    }
    Ok(child)
}

/// Start a child with no lockdown, as Rust starts any program: a child inherits only the
/// descriptors that are left open for it.
#[cfg(not(windows))]
pub(crate) fn start_unconfined(
    kind: ChildKind,
    command: &mut Command,
    _inherited: &Inherited,
) -> io::Result<ChildProcess> {
    ChildProcess::spawn(kind, command)
}

/// What a child is to inherit from the launcher at the moment it is made ([`Lockdown::start`]).
///
/// On Windows these are the three handles of `docs/decisions/0004-windows-transport.md`: the
/// child's control pipe, and its ends of the two first channels, the one on which it reports
/// and the one on which it is told things (issue #271). The launcher has made them inheritable
/// for the length of the call. The launcher also names the pipes for the child's standard output
/// and standard error (issue #936), which the start of this crate and its lockdowns give to the
/// child they make. On the other systems a child inherits nothing that the launcher
/// has to name, and this is empty.
#[derive(Clone, Debug, Default)]
pub struct Inherited {
    #[cfg(windows)]
    handles: Vec<std::os::windows::io::RawHandle>,
    #[cfg(windows)]
    output: Option<[std::os::windows::io::RawHandle; 2]>,
    #[cfg(windows)]
    input: Option<std::os::windows::io::RawHandle>,
}

#[cfg(windows)]
impl Inherited {
    /// The handles that a child is to inherit. Each must be inheritable when the child is made.
    pub fn new(handles: Vec<std::os::windows::io::RawHandle>) -> Inherited {
        Inherited {
            handles,
            output: None,
            input: None,
        }
    }

    /// The same, with one more handle, which must be inheritable too.
    pub(crate) fn with_handle(mut self, handle: std::os::windows::io::RawHandle) -> Inherited {
        self.handles.push(handle);
        self
    }

    /// The same, with the handles that are the child's standard output and standard error. They
    /// need not be inheritable.
    pub(crate) fn with_output(
        mut self,
        output: std::os::windows::io::RawHandle,
        error: std::os::windows::io::RawHandle,
    ) -> Inherited {
        self.output = Some([output, error]);
        self
    }

    pub(crate) fn output(&self) -> Option<[std::os::windows::io::RawHandle; 2]> {
        self.output
    }

    /// The same, with the handle that is the child's standard input: the pipe of its sound
    /// ([`Launcher::sound`](crate::Launcher::sound)). It need not be inheritable.
    pub(crate) fn with_input(
        mut self,
        input: Option<std::os::windows::io::RawHandle>,
    ) -> Inherited {
        self.input = input;
        self
    }

    pub(crate) fn input(&self) -> Option<std::os::windows::io::RawHandle> {
        self.input
    }

    pub fn handles(&self) -> &[std::os::windows::io::RawHandle] {
        &self.handles
    }
}

/// The lockdown that this build has for this system, if it has one.
///
/// * **Linux on x86-64 and aarch64:** the test lockdown of issue #92 ([`LinuxLockdown`]). It bans
///   new machine code, unless the build says that its engine makes machine code at run time (the
///   crate's feature `engine-makes-machine-code`, which Servo's `js_jit` turns on).
/// * **Windows:** the pieces of the Windows lockdown that are turned on
///   ([`WindowsLockdown::TURNED_ON`](crate::WindowsLockdown::TURNED_ON), issue #945): the shape
///   that `docs/design/process-lockdown-windows.md` proposes, in which a child can open nothing
///   by name and cannot call into the window system. It has not been audited. The first
///   process's environment does not change it. The one exception to "no variable is read" is a
///   media child (issue #2828): where the first process set its `PRECK_WINDOWS_LOCKDOWN` to
///   exactly the pieces of `SystemDecoderLockdown`, it enters by those. Until issue #270 this
///   was the test token of issue #91 ([`WindowsTestToken`](crate::WindowsTestToken)), which is
///   kept for its tests.
/// * **Elsewhere:** none yet, so a child that is asked to be locked down is not started, with a
///   message that says so.
pub fn lockdown_for_this_system() -> Option<Arc<dyn Lockdown>> {
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    {
        Some(Arc::new(
            crate::linux::LinuxLockdown::new()
                .forbid_new_machine_code(!cfg!(feature = "engine-makes-machine-code")),
        ))
    }
    #[cfg(windows)]
    {
        Some(crate::windows_lockdown::for_this_process())
    }
    #[cfg(not(any(
        windows,
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    )))]
    {
        None
    }
}
