// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! AV1 decoding with `rav1d` (`docs/design/media-rust.md`, "Where the decoders run"), and the
//! pictures in AVIF that are made of it.
//!
//! `rav1d` holds `unsafe` code and assembly, so it decodes in the media process and nowhere else.
//! There is no media process that does this yet. Until there is, the only way to a decoder is the
//! feature `media-video-in-page-process`, and without it there is nothing here.

#[cfg(feature = "media-video-in-page-process")]
pub mod avif;
#[cfg(feature = "media-video-in-page-process")]
mod colour;
#[cfg(feature = "media-video-in-page-process")]
mod container;
#[cfg(feature = "media-video-in-page-process")]
mod decoder;

#[cfg(feature = "media-video-in-page-process")]
pub use decoder::{Decoder, Error, Picture};
