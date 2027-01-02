// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the probe of the Windows lockdown and the child that it starts say to each other
//! (issue #96, `docs/design/process-lockdown-windows.md`).

// Each of the two programs that include this file uses only part of it.
#![allow(dead_code)]

use ipc_channel::ipc::{IpcReceiver, IpcSender, IpcSharedMemory};
use serde::{Deserialize, Serialize};

/// What the first process puts into the shared memory that it sends.
pub const FROM_THE_FIRST_PROCESS: &[u8] = b"from the first process";

/// What a child puts into the shared memory that it sends to the first process.
pub const FROM_THE_CHILD: &[u8] = b"from the child";

/// What waits in the receiving end that the first process sends.
pub const WAITING: &str = "this was sent before the receiving end moved";

/// What the first process says on a channel that the child made.
pub const HEARD: &str = "the first process on the child's own channel";

/// The last line that a child writes in the mode without the launcher.
pub const DONE: &str = "done";

/// The environment variable by which the probe tells a child that the launcher starts to do
/// step 2 of the start without the starting token on its thread (issue #271).
pub const STEP_TWO_WITHOUT_THE_STARTING_TOKEN: &str =
    "PRECK_PROBE_STEP_TWO_WITHOUT_THE_STARTING_TOKEN";

/// What such a child says about the starting token, in the order in which it comes to know it:
/// whether its thread had a token of its own when the program began, whether that token could
/// be taken off before step 2, whether the thread had one when step 2 was done, and whether it
/// could be put back for `enter`, which needs it and then gives it up for good.
pub const THE_TOKEN_AT_THE_BEGINNING: &str =
    "the start: the thread's own token when the program began";
pub const THE_TOKEN_IS_TAKEN_OFF: &str = "the start: the starting token is taken off before step 2";
pub const THE_TOKEN_AT_STEP_TWO: &str = "the start: the thread's own token when step 2 was done";
pub const THE_TOKEN_IS_PUT_BACK: &str = "the start: the starting token is put back before `enter`";

/// Said by a child under the decoder's pieces: whether it entered by the lockdown that the crate
/// chooses, as the engine's children do (issue #2828). A child whose list of those pieces differs
/// from the first process's enters by its own instead, which nothing else would show.
pub const ENTERED_AS_THE_ENGINE_DOES: &str = "the start: entered by the crate's lockdown";

/// Said by a child in an AppContainer with a profile: the folder for local data that Windows
/// gives it, which is its container's own.
pub const THE_FOLDER_OF_THE_CONTAINER: &str = "about: the folder of the container";

/// What a child that the launcher started says of the channels that it had made when step 2
/// of the start was done (issue #272): how many it had made itself, each a pipe with a name
/// that it opened by that name, and how many it had asked the first process for. A child makes
/// none in order to start, either way.
pub const CHANNELS_AT_STEP_TWO: &str =
    "the start: channels that the child had made when step 2 was done";
pub const NO_CHANNELS: &str = "made itself: 0, asked the first process for: 0";

/// A channel, as a child that the launcher started makes one since issue #272: it asks the
/// first process, which makes the pipe and puts both ends into the child. (A child that was
/// started alone has no first process to ask, and makes the pipe itself, as before.)
pub const A_CHANNEL_THAT_IS_ASKED_FOR: &str = "make a channel (the first process is asked for it)";

/// A channel as ipc-channel makes one by itself: what a child that was started alone tries.
pub const A_CHANNEL_MADE_BY_NAME: &str =
    "make a channel as ipc-channel does (a pipe with a name, then open it)";

/// What a child that the launcher started says of its channels when it has done everything:
/// how many it made itself, and how many it asked the first process for.
pub const CHANNELS_MADE_ITSELF: &str =
    "channels that the child made itself, each a pipe with a name, in all";
pub const CHANNELS_ASKED_FOR: &str = "channels that the child asked the first process for, in all";

/// How many channels a child makes, one after the other, to say what one costs.
pub const CHANNELS_TIMED: u32 = 100;

/// What a thread says of its own token when it has none (Windows' error 1008,
/// `ERROR_NO_TOKEN`), and when it has one.
pub const NO_TOKEN: &str = "none (error 1008)";
pub const A_TOKEN: &str = "has one";

/// More bytes than one write to a pipe holds (64 KiB), so that ipc-channel sends them through a
/// channel of their own, whose receiving end travels as one more handle.
pub fn many_bytes() -> Vec<u8> {
    (0..300_000u32).map(|i| (i % 251) as u8).collect()
}

/// What a child is to try things on.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Targets {
    /// The process that started the child.
    pub first_process: u32,
    /// Another program of the same user, which the launcher did not start and which is under no
    /// lockdown: a stand-in for the user's other programs.
    pub bystander: u32,
    /// Another child under the same pieces, or 0 for none.
    pub sibling: u32,
    /// A file in the user's own folder that the user's programs can read.
    pub file_of_the_user: String,
    /// A port of this computer on which the test listens.
    pub port: u16,
    /// A copy of a library of Windows, in a folder of the user, that was given a low label
    /// (issue #270): what a file has that a process at low integrity wrote.
    pub library_with_a_low_label: String,
    /// The user's own folder. The child is not told it by its environment (issue #570).
    pub home: String,
    /// A window of the first process, on the first process's desktop (issue #944), or 0.
    pub window: usize,
}

/// The message that a child posts to that window (`WM_APP`), which the window takes from a
/// process at a lower integrity level.
pub const A_MESSAGE: u32 = 0x8000;

/// The names of two answers of a child (issue #944).
pub const A_MESSAGE_TO_THE_FIRST_PROCESS: &str = "post a message to a window of the first process";
pub const THE_DESKTOP: &str = "the desktop of this thread";

/// Whether a child can get back: it opens the user's desktop and moves a thread there, and then
/// posts the same message from that thread.
pub const THE_USERS_DESKTOP: &str = "move a thread to the user's desktop";
pub const A_MESSAGE_FROM_THE_USERS_DESKTOP: &str =
    "post a message to the first process from the user's desktop";

/// The environment variable by which the test tells a child that the launcher starts to do
/// nothing after it has entered and started, so that its handles can be looked at.
pub const HOLD: &str = "PRECK_PROBE_HOLD";

/// What a child says of the privileges of its starting token, before it has given it up.
pub const THE_PRIVILEGES_OF_THE_STARTING_TOKEN: &str =
    "the start: privileges of the starting token";

/// What the child is sent when the launcher starts it.
#[derive(Deserialize, Serialize)]
pub struct Probe {
    pub targets: Targets,
    /// Where the child reports.
    pub report: IpcSender<Report>,
    /// Where the first process sends the child handles. The first process made this channel, so
    /// the child needs to make nothing to receive on it.
    pub answers: IpcReceiver<Answer>,
}

/// What the child reports when the launcher started it, in this order.
#[derive(Deserialize, Serialize)]
pub enum Report {
    /// What the child found: a name and an outcome, in words, for each thing that it looked at
    /// or tried.
    Findings(Vec<(String, String)>),
    /// What the child made of the handles that the first process sent: "ok", or what was wrong.
    Received(String),
    /// Handles from the child, if it could make them (the findings say why not).
    Sent(Option<FromChild>),
    /// What the child heard on the channel that it made itself.
    Heard(String),
    /// The last report (issue #272): how many channels the child had made itself and had asked
    /// the first process for by then, and what one more cost it, in microseconds, as the mean
    /// of [`CHANNELS_TIMED`]; 0 if one of those could not be made.
    Channels {
        made_itself: u64,
        asked_for: u64,
        microseconds_each: u64,
    },
}

/// Handles from the first process to the child.
#[derive(Deserialize, Serialize)]
pub struct Answer {
    pub memory: IpcSharedMemory,
    pub bytes: Vec<u8>,
    /// A receiving end in which [`WAITING`] already waits.
    pub waiting: IpcReceiver<String>,
}

/// Handles from the child to the first process.
#[derive(Deserialize, Serialize)]
pub struct FromChild {
    /// The sending end of a channel that the child made.
    pub sender: IpcSender<String>,
    pub memory: IpcSharedMemory,
    pub bytes: Vec<u8>,
}
