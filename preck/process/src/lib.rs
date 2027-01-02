// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The one crate through which the engine starts its child processes.
//!
//! Servo's constellation used to start a content process itself, with `gaol` for a sandbox and a
//! plain `spawn` otherwise. It now asks this crate (`docs/design/process-launch.md`, issue #90):
//!
//! * [`Launcher::spawn`] starts a child of a given [`ChildKind`], runs the lockdown's hooks, and
//!   sends the child what it is to run, its first channels, only when the lockdown is on it.
//! * [`enter`] is the other end: the first thing a child does.
//! * [`Lockdown`] is the hook. Linux has a test lockdown, `LinuxLockdown` (issue #92,
//!   `docs/design/process-lockdown-linux.md`), and for the media process an allow list,
//!   `MediaLockdown` (issue #460,
//!   `docs/design/process-broker/454-media-process.md`). Windows has the pieces of its lockdown,
//!   `WindowsLockdown` (issue #96, `docs/design/process-lockdown-windows.md`), of which
//!   `--sandbox` uses those that today's engine runs under (issue #270), and a test token,
//!   `WindowsTestToken` (issue #91, `docs/decisions/0004-windows-transport.md`), which was what
//!   `--sandbox` used before.
//! * On Windows a child inherits its first channels, the one on which it reports and (issue
//!   #271) the one on which it is told things, so that it makes no channel in order to start;
//!   and the handles that it sends and receives afterwards pass through the process that
//!   started it (issue #91, the same record). The module `first_channel` is where the systems
//!   differ.
//! * On Windows a child also asks the process that started it for every channel that it makes
//!   afterwards (issue #272): `ipc-channel` makes a channel by making a pipe with a name and
//!   opening it by that name, which a child under the tokens of the Windows lockdown may not
//!   do. That is in our fork of `ipc-channel` and needs nothing from a caller of this crate;
//!   the launcher serves the requests from the moment the child exists, on the control pipe
//!   that the child inherits.
//!
//! On Windows a child inherits only the handles that the launcher names, with and without a
//! lockdown, and another program that the first process starts is started with
//! [`start_program`], which gives it none (issue #1066).
//!
//! A child is given no handle to the standard streams of the process that starts it. What it
//! writes comes through a pipe of its own, and is passed on line by line, marked with the
//! process (issue #936, the module `output`).
//!
//! A child's environment holds the variables on a written list and nothing else (issue #570,
//! [`set_child_environment`]).
//!
//! The order is the point of the crate, so it is part of the protocol and not a matter of timing:
//!
//! 1. the launcher calls [`Lockdown::prepare`], starts the child with [`Lockdown::start`], then
//!    calls [`Lockdown::adopt`];
//! 2. the child connects and says so; **nothing has been sent to it yet**;
//! 3. the launcher tells the child to begin; the child calls [`Lockdown::enter`] and says that it
//!    has;
//! 4. only then does the launcher send the payload: the channels, options and preferences;
//! 5. the child sets itself up and says that it has started.
//!
//! A child that is not to be locked down skips the hooks and the reply of step 3; the rest is the
//! same.

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod allow_list;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod call_names;
mod child;
mod child_signal;
#[cfg(any(windows, test))]
mod command_line;
#[cfg(any(
    windows,
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
mod compiler_lockdown;
mod crash_trace;
#[cfg(target_os = "linux")]
mod descriptors;
mod environment;
mod error;
mod first_channel;
mod kind;
mod launcher;
mod lifetime;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod linux;
mod lockdown;
#[cfg(all(
    debug_assertions,
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod lockdown_log;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod media_lockdown;
mod output;
mod process;
mod program;
mod protocol;
#[cfg(windows)]
mod system_decoder_lockdown;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_create;
#[cfg(windows)]
mod windows_desktop;
#[cfg(windows)]
mod windows_lockdown;

use serde::{Deserialize, Serialize};

pub use crate::child::{Bootstrap, enter, enter_with};
pub use crate::child_signal::take_back as take_back_child_signal;
#[cfg(any(
    windows,
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
pub use crate::compiler_lockdown::CompilerLockdown;
#[doc(hidden)]
pub use crate::crash_trace::{TracePipe, child_traces_watched};
pub use crate::crash_trace::{TraceWatch, take_trace_pipe, watch_child_traces};
#[cfg(target_os = "linux")]
pub use crate::descriptors::{
    CHILD_DESCRIPTORS_VARIABLE, FIRST_PROCESS_DESCRIPTORS, MOST_CHILD_DESCRIPTORS, child_limit,
    raise_own_limit, soft_limit,
};
pub use crate::environment::set_child_environment;
pub use crate::error::{NO_PATH_RULE, StartError};
pub use crate::kind::{ChildKind, Confinement};
pub use crate::launcher::{CONTENT_PROCESS_ARGUMENT, LARGE_SEND_LIMIT, Launcher};
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub use crate::lifetime::close_descriptors_one_by_one;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub use crate::linux::LinuxLockdown;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[doc(hidden)]
pub use crate::linux::hold_content_paths_only;
pub use crate::lockdown::{Inherited, Lockdown, lockdown_for_this_system};
#[cfg(all(
    debug_assertions,
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub use crate::lockdown_log::LogCalls;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub use crate::media_lockdown::{MediaLockdown, PathRule, hold_media_paths_only, media_sound_pipe};
pub use crate::output::drain_child_output;
pub use crate::process::{ChildProcess, EndWatch};
#[cfg(windows)]
pub use crate::program::start_program_with_line;
pub use crate::program::{StartedProgram, start_program};
#[cfg(windows)]
pub use crate::system_decoder_lockdown::SystemDecoderLockdown;
#[cfg(windows)]
pub use crate::windows::WindowsTestToken;
#[cfg(windows)]
pub use crate::windows_lockdown::WindowsLockdown;

/// Not Linux: no descriptor limit is raised here.
#[cfg(not(target_os = "linux"))]
pub fn raise_own_limit() -> Option<u64> {
    None
}

/// Not Linux: no descriptor limit is read here.
#[cfg(not(target_os = "linux"))]
pub fn soft_limit() -> Option<u64> {
    None
}

/// What the first process raises its limit on descriptors to on Linux, where the bounds of what it
/// holds for a content process are worked out from it; the number that the bounds assume where
/// the limit is not read.
#[cfg(not(target_os = "linux"))]
pub const FIRST_PROCESS_DESCRIPTORS: u64 = 8192;

/// What a child is sent to run: everything it needs that the launcher knows (its channels, the
/// options and preferences), as one value. It crosses the process boundary, so it is serialised
/// by the launcher and deserialised in the child.
pub trait Payload: Serialize + for<'a> Deserialize<'a> + Send + 'static {}

impl<T> Payload for T where T: Serialize + for<'a> Deserialize<'a> + Send + 'static {}

/// In a content process that was started with the pipe of its sound ([`Launcher::sound`]): the
/// end that it writes. The child has the pipe at its standard input, and this is a copy.
pub fn content_sound_pipe() -> std::io::Result<std::io::PipeWriter> {
    let input = std::io::stdin();
    #[cfg(unix)]
    let end = std::os::fd::AsFd::as_fd(&input).try_clone_to_owned()?;
    #[cfg(windows)]
    let end = std::os::windows::io::AsHandle::as_handle(&input).try_clone_to_owned()?;
    Ok(end.into())
}
