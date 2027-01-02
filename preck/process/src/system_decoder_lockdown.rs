// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The lockdown of a media process that decodes with **Windows' own decoder** (issue #2828,
//! `docs/design/process-broker/2764-media-process-windows.md`): H.264 on the processor.
//!
//! That decoder does not start under the `lockdown` token, so this is an AppContainer with no
//! capability, one for each process, with every other piece that a content process has,
//! `no-win32k` among them, and the ban on new machine code. **It is looser than the lockdown of a
//! content process**: such a process reads what every AppContainer may read, the user's registry
//! among it, and can listen on a port. It opens no file of the user's, makes no connection and
//! starts nothing. The job holds its memory, and the first process its threads.
//!
//! The program must be readable by every AppContainer, as one under `Program Files` is. Where it
//! is not, the process does not start; it is not started under a looser token instead.

use std::io;
use std::process::Command;

use crate::kind::ChildKind;
use crate::lockdown::{Inherited, Lockdown};
use crate::process::ChildProcess;
use crate::windows_lockdown::{JobBudget, WindowsLockdown};

/// The pieces. A test reads them, and the order is the one that
/// [`WindowsLockdown::description`] gives, which is how a child knows them again.
pub(crate) const PIECES: &str = "appcontainer,job,job-ui,policies,no-new-code,no-win32k,\
                                 system-fonts,no-child,strict-handles,profile,desktop";

const DEFAULT_MEMORY: u64 = 1 << 30;

/// As many as a media process has on Linux.
const THREADS: u64 = 256;

/// The lockdown of a media process with Windows' decoder. Give it to the launcher of a media
/// child ([`Launcher::lockdown`](crate::Launcher::lockdown)); no other kind of child is started
/// under it. The child needs nothing: [`lockdown_for_this_system`](crate::lockdown_for_this_system)
/// knows these pieces when the first process names them.
#[derive(Clone, Copy, Debug)]
pub struct SystemDecoderLockdown {
    max_memory: u64,
}

impl Default for SystemDecoderLockdown {
    fn default() -> SystemDecoderLockdown {
        SystemDecoderLockdown::new()
    }
}

impl SystemDecoderLockdown {
    pub fn new() -> SystemDecoderLockdown {
        SystemDecoderLockdown {
            max_memory: DEFAULT_MEMORY,
        }
    }

    /// The most memory that the process commits, in bytes.
    pub fn max_memory(mut self, bytes: u64) -> SystemDecoderLockdown {
        self.max_memory = bytes;
        self
    }

    fn inner(&self) -> io::Result<WindowsLockdown> {
        Ok(
            WindowsLockdown::from_description(PIECES)?.with_budget(JobBudget {
                memory: self.max_memory,
                cpu_seconds: None,
            }),
        )
    }
}

fn only_media(kind: ChildKind) -> io::Result<()> {
    if kind == ChildKind::Media {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "the lockdown of Windows' decoder is not one of a {}",
            kind.label()
        )))
    }
}

impl Lockdown for SystemDecoderLockdown {
    fn thread_limit(&self, _: ChildKind) -> Option<u64> {
        Some(THREADS)
    }

    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        only_media(kind)?;
        self.inner()?.prepare(kind, command)
    }

    fn start(
        &self,
        kind: ChildKind,
        command: &mut Command,
        inherited: &Inherited,
    ) -> io::Result<ChildProcess> {
        only_media(kind)?;
        self.inner()?.start(kind, command, inherited)
    }

    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> io::Result<()> {
        only_media(kind)?;
        self.inner()?.adopt(kind, child)
    }

    fn enter(&self, kind: ChildKind) -> io::Result<()> {
        only_media(kind)?;
        self.inner()?.enter(kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A child compares what it is told with this, so the two must be written alike.
    #[test]
    fn the_pieces_are_written_as_a_lockdown_describes_them() {
        let lockdown = WindowsLockdown::from_description(PIECES).expect("pieces");
        assert_eq!(lockdown.description(), PIECES);
    }

    /// Nothing else that a variable can name is taken for the decoder's lockdown in a child.
    #[test]
    fn only_a_media_process_takes_the_decoders_pieces() {
        let described = Some(PIECES.to_owned());
        assert!(crate::windows_lockdown::enters_decoder_lockdown(
            ChildKind::Media,
            described.as_deref()
        ));
        for kind in [ChildKind::Content, ChildKind::Worker, ChildKind::Compiler] {
            assert!(!crate::windows_lockdown::enters_decoder_lockdown(
                kind,
                described.as_deref()
            ));
        }
        for other in [None, Some("low"), Some("appcontainer,profile")] {
            assert!(!crate::windows_lockdown::enters_decoder_lockdown(
                ChildKind::Media,
                other
            ));
        }
    }
}
