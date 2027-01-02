// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use serde::{Deserialize, Serialize};

/// What a child process is for. The lockdown of each kind can differ (a worker needs no window
/// system, a media process will need a decoder), so the child is told its kind before it receives
/// anything.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[non_exhaustive]
pub enum ChildKind {
    /// A script event loop: the page's DOM, its layout and its JavaScript engine.
    Content,
    /// A service worker manager or a shared worker manager, in a process of its own.
    Worker,
    /// The audio and video decoder of one content process (issue #460,
    /// `docs/design/process-broker/454-media-process.md`). On Linux it has a lockdown of its
    /// own; on Windows it has the pieces that a content process has, and the ban on new machine
    /// code in every build (issue #2764), or, to decode with Windows' decoder, those of
    /// `SystemDecoderLockdown` (issue #2828). It is not started on another system.
    Media,
    /// The compiler of one WebAssembly module (issue #1990). It has a lockdown of its own, on
    /// Linux and Windows, and is not started on another system.
    Compiler,
}

impl ChildKind {
    /// How error messages and logs name a child of this kind.
    pub fn label(self) -> &'static str {
        match self {
            ChildKind::Content => "content process",
            ChildKind::Worker => "worker process",
            ChildKind::Media => "media process",
            ChildKind::Compiler => "compiler process",
        }
    }

    /// Whether a child of this kind draws text, and so loads what that needs before it locks
    /// itself down. A media process and a compiler draw none.
    pub fn needs_fonts(self) -> bool {
        match self {
            ChildKind::Content | ChildKind::Worker => true,
            ChildKind::Media | ChildKind::Compiler => false,
        }
    }
}

/// Whether a child is to be locked down before it receives anything.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Confinement {
    /// The child is started as it is. The lockdown's hooks do not run.
    Open,
    /// The lockdown's hooks run, and the child receives nothing until the last of them has
    /// returned. If the build has no lockdown for this system, the child is not started.
    LockedDown,
}

impl From<bool> for Confinement {
    /// `true`, as Servo's `--sandbox` option, asks for a lockdown.
    fn from(lock_down: bool) -> Self {
        if lock_down {
            Confinement::LockedDown
        } else {
            Confinement::Open
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ChildKind;

    #[test]
    fn a_media_process_needs_no_fonts() {
        assert!(ChildKind::Content.needs_fonts());
        assert!(ChildKind::Worker.needs_fonts());
        assert!(!ChildKind::Media.needs_fonts());
    }
}
