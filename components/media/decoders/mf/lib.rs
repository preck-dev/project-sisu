// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! H.264 and AAC, decoded by Windows (Media Foundation), for a media process (issue #2828,
//! `docs/design/media-rust.md`, "Windows' decoders").
//!
//! It takes the packets of a container that was read elsewhere: Windows reads no file here.
//!
//! **Only a process in an AppContainer gets a decoder** ([`MediaFoundation::start`]). Neither the
//! first process nor a page's process is one, so the hostile bytes of a page never reach Windows'
//! decoders there. The media process of `SystemDecoderLockdown` (`preck-process`) is one.
//!
//! What does not call Windows (the parameter sets of H.264, the layout of a picture) is plain
//! Rust that builds on every system. CI runs its tests on Windows only.

pub mod avc;
pub mod nv12;
#[cfg(windows)]
mod system;

#[cfg(windows)]
pub use crate::system::{AacDecoder, Error, H264Decoder, MediaFoundation, Pcm};
