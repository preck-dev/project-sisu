// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The media process of a content process: what the two say to each other, and both ends of it
//! (section 8.4 of `docs/design/process-broker/454-media-process.md`, issue #460).
//!
//! * [`RemoteBackend`] is the media backend of a content process. Its players send messages and
//!   answer script's questions from what they keep, without waiting.
//! * [`serve`] is the media process's end. It drives the players of any [`servo_media::Backend`].
//! * `sound` (Linux) is the pipe that the media process's sound goes through to the first
//!   process.
//!
//! Neither end trusts the other: every message is checked by the end that receives it
//! ([`rules`]). A message that fails is refused, logged and counted ([`Refusals`]), and its player
//! gets an error.
//!
//! Nothing starts a media process yet.

mod protocol;
mod proxy;
mod request;
pub mod rules;
mod server;
#[cfg(target_os = "linux")]
pub mod sound;

pub use crate::protocol::{Event, FromMedia, TimeRanges, ToMedia, TypeTable};
pub use crate::proxy::{Channels, RemoteBackend, Starter, Timeouts};
pub use crate::request::{MediaChannels, MediaProcessRequest, Page};
pub use crate::rules::Refusals;
pub use crate::server::serve;

/// The most bytes that one [`ToMedia::PushData`] carries.
pub const MAX_PUSH: usize = 1 << 20;
/// The most `PushData` of one player that the media process has not yet answered with
/// [`FromMedia::Taken`].
pub const MAX_PUSHES_IN_FLIGHT: usize = 8;
/// The most bytes of one player that the content process keeps for later: above it
/// `push_data` says that there is enough.
pub const MAX_BACKLOG: usize = 16 * MAX_PUSH;
/// The most players that are live at once.
pub const MAX_PLAYERS: usize = 64;
/// The most bytes of one video frame (4096 x 4096 pixels of BGRA8).
pub const MAX_FRAME_BYTES: u64 = 64 << 20;
/// The blocks of frames that a player has.
pub const POOL_BLOCKS: usize = 3;
/// The most frames of one player that the content process holds at once.
pub const FRAMES_IN_FLIGHT: usize = 2;
/// The most bytes of a text that the media process sends (an error, a title, a format).
pub const MAX_TEXT: usize = 4096;
/// The most audio or video tracks that the media process names.
pub const MAX_TRACKS: usize = 64;
/// The most buffered or seekable ranges that the media process sends.
pub const MAX_RANGES: usize = 1024;
