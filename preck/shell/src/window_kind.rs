// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Whether a window is an ordinary one or a private one (`docs/design/ux/windows.md`, section 3).
//! Everything that keeps something apart for private windows asks this one type.

use crate::strings::broken as words;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum WindowKind {
    #[default]
    Ordinary,
    Private,
}

impl WindowKind {
    pub fn is_private(self) -> bool {
        self == WindowKind::Private
    }

    /// How long a choice made in this kind of window holds, as a phrase for a sentence.
    pub fn until(self) -> &'static str {
        match self {
            WindowKind::Ordinary => words::UNTIL_BROWSER,
            WindowKind::Private => words::UNTIL_PRIVATE,
        }
    }
}
