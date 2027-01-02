// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The probe of issue #2764: Media Foundation and Windows' own video decoders in a child under
//! each piece of the content lockdown alone, and under all of them together. It reports what
//! Windows answered and judges nothing.
//!
//! `media-lockdown-probe <results.md> <name>=<clip.mp4>...`
//!
//! The first process, which is not locked down, takes the compressed pictures of each clip out
//! of its file, so that a child needs no file reader. Each child is made by the three calls that
//! the launcher makes (`prepare`, `start`, `adopt`), reads the pictures, and does its steps in
//! one of three orders around `enter`.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    probe::main();
}

#[cfg(windows)]
mod probe;
