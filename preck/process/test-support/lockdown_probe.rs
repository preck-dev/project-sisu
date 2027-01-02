// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the test of the Linux lockdown and the child that it starts have in common.

// Each of the two programs that include this file uses only part of it.
#![allow(dead_code)]

use ipc_channel::ipc::IpcSender;
use serde::{Deserialize, Serialize};

/// The variable by which the launcher says whether the child bans new machine code: `1` or `0`.
pub const FORBID_VARIABLE: &str = "PRECK_PROCESS_TEST_FORBID_MACHINE_CODE";

/// Before a value of [`RULE_VARIABLE`]: the child is refused Landlock, as on a kernel without it.
pub const NO_LANDLOCK: &str = "no-landlock-";

/// Set to have the child start a thread before it enters the lockdown.
pub const THREAD_VARIABLE: &str = "PRECK_PROCESS_TEST_SECOND_THREAD";

/// Set to have the child try the pipe of its sound, instead of the other tries.
pub const SOUND_VARIABLE: &str = "PRECK_PROCESS_TEST_SOUND";

/// What the child is asked to try, after it has entered the lockdown.
#[derive(Deserialize, Serialize)]
pub struct Tries {
    /// Where the child reports, one line for each try.
    pub reply: IpcSender<Vec<String>>,
    /// A file to open for reading.
    pub path: String,
    /// A program to start.
    pub program: String,
    /// What the child is to look for and to do to the first process (issue #621). With `None`
    /// the child makes the other tries.
    pub look: Option<Look>,
    /// Make calls that an allow list would and would not let through (issue #935), instead of
    /// the other tries.
    pub unlisted: bool,
    /// With `unlisted`: also make a call with every signal blocked. Only where the calls are
    /// written down, because a trap would then end the process.
    pub signals_blocked: bool,
    /// Make the calls that the allow list of issue #937 refuses, and some that it gives,
    /// instead of the other tries.
    pub allow_list: bool,
    /// Signal the first process and connect to its abstract socket (issue #939), instead of the
    /// other tries.
    pub reach: Option<Reach>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Reach {
    /// The first process.
    pub first: u32,
    /// The name of an abstract socket that it listens on.
    pub socket: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Look {
    /// The first process.
    pub first: u32,
    /// The made-up secret that it has, for the child to look for in `/proc`.
    pub secret: String,
    /// Paths next to the listed files, from `/`, for the child to open.
    pub beside: Vec<String>,
    /// A file that is not on the list, whose mode, owner, size, times and attributes the child
    /// is to change.
    pub target: std::path::PathBuf,
}

/// The first version-2 control group of this process, from `/`.
pub fn group_of_this_process() -> Option<std::path::PathBuf> {
    let groups = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    let group = groups.lines().find_map(|line| line.strip_prefix("0::/"))?;
    Some(std::path::Path::new("sys/fs/cgroup").join(group))
}

/// Set to `landlock` to have Landlock hold the paths, and to `none` to enter no lockdown. With
/// [`WITHOUT_FILTER`] before it the child enters the lockdown's kernel rules only.
pub const RULE_VARIABLE: &str = "PRECK_LOCKDOWN_TEST_RULE";

/// See [`RULE_VARIABLE`].
pub const WITHOUT_FILTER: &str = "without-filter:";
