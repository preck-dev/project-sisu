// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a content process says to the first process about its media process (issue #460), on a
//! channel of its own that the first process checks (`docs/design/process-broker.md`, check 19).

use std::num::NonZeroU32;

use ipc_channel::ipc::IpcSender;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{GenericReceiver, GenericSender};
use servo_base::id::ScriptEventLoopId;

use crate::protocol::{FromMedia, ToMedia};

/// The content process's ends of the channel to the media process that was started for it, or
/// `None` if there is none. The receiver is an IPC one ([`GenericReceiver::from_ipc`]): the
/// first process's gate turns away an answer that carries a plain `IpcReceiver`.
pub type MediaChannels = Option<(IpcSender<ToMedia>, GenericReceiver<FromMedia>)>;

/// A page (a web view) as [`MediaProcessRequest`] names it: the two numbers of its browsing
/// context's identifier. Each page has a media process, and so a pipe for its sound, of its own.
pub type Page = (u32, NonZeroU32);

/// From a content process to the first process. The process writes neither `event_loop` nor
/// `number` in a way that counts: the first process's gate replaces both with what it knows of
/// the sender, before the constellation reads the message.
#[derive(Debug, Deserialize, Serialize)]
pub enum MediaProcessRequest {
    /// Start a media process for the sender and answer with its channel.
    Start {
        event_loop: Option<ScriptEventLoopId>,
        /// The page that the media process is for. The constellation starts one only for a
        /// page that the sender holds.
        page: Page,
        /// Which of the sender's media processes this is, counted from 1.
        number: u64,
        reply: GenericSender<MediaChannels>,
    },
    /// The sender's media process ended, does not answer or sent what was refused: end it.
    Lost {
        event_loop: Option<ScriptEventLoopId>,
        page: Page,
        number: u64,
    },
}
