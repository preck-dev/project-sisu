// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the tests and the child that they start have in common: a payload and a lockdown that
//! write what they do, one line at a time, to a log file. The log is appended to by both
//! processes, so the order of its lines is the order in which things happened.

// Each of the two programs that include this file uses only part of it.
#![allow(dead_code)]

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use ipc_channel::ipc::IpcSender;
use preck_process::{ChildKind, ChildProcess, Lockdown};
use serde::{Deserialize, Serialize};

/// The environment variable by which the lockdown's `prepare` tells the child where the log is.
pub const LOG_VARIABLE: &str = "PRECK_PROCESS_TEST_LOG";

/// If this is set in the child's environment, its `enter` fails.
pub const FAIL_VARIABLE: &str = "PRECK_PROCESS_TEST_FAIL_ENTER";

/// What [`Probe::say`] holds to have the child write on to the launcher after it has started.
pub const WRITE_ON: &str = "write on";

/// What [`Probe::say`] holds to have the child try to start threads after it has started.
pub const START_THREADS: &str = "start threads";

/// Add one line to the log. An empty path is no log.
pub fn log(path: &Path, line: &str) {
    if path.as_os_str().is_empty() {
        return;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("the log can be opened");
    file.write_all(format!("{line}\n").as_bytes())
        .expect("the log can be written");
}

/// The lines of the log so far.
pub fn read_log(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// What the test child is sent. Serialising it is when the launcher sends it, and deserialising it
/// is when the child receives it, and each writes a line, so the log shows when.
#[derive(Clone, Deserialize, Serialize)]
#[serde(from = "ProbeData", into = "ProbeData")]
pub struct Probe {
    pub log: PathBuf,
    /// A channel, as the real payload has many: the child answers on it.
    pub reply: IpcSender<String>,
    /// The child ends instead of saying that it has started.
    pub end_before_started: bool,
    /// What the child is to do to the descriptors in flight: `flood` or `send`. In the payload,
    /// since a child gets only the environment variables on a written list.
    pub descriptors: Option<String>,
    /// What the child is to write to its standard streams (`say.rs`).
    pub say: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct ProbeData {
    log: PathBuf,
    reply: IpcSender<String>,
    end_before_started: bool,
    descriptors: Option<String>,
    say: Option<String>,
}

impl From<Probe> for ProbeData {
    fn from(probe: Probe) -> ProbeData {
        log(&probe.log, "launcher: payload sent");
        ProbeData {
            log: probe.log,
            reply: probe.reply,
            end_before_started: probe.end_before_started,
            descriptors: probe.descriptors,
            say: probe.say,
        }
    }
}

impl From<ProbeData> for Probe {
    fn from(data: ProbeData) -> Probe {
        log(&data.log, "child: payload received");
        Probe {
            log: data.log,
            reply: data.reply,
            end_before_started: data.end_before_started,
            descriptors: data.descriptors,
            say: data.say,
        }
    }
}

/// If this is set in the child's environment, it is locked down by a lockdown that does
/// nothing.
pub const PLAIN_VARIABLE: &str = "PRECK_PROCESS_TEST_PLAIN_ENTER";

/// The child's end of a lockdown that does nothing.
pub struct PlainLockdown;

impl Lockdown for PlainLockdown {}

/// If this is set in the child's environment, it is locked down by the system's lockdown.
pub const SYSTEM_VARIABLE: &str = "PRECK_PROCESS_TEST_SYSTEM_ENTER";

/// A lockdown that does nothing but write down when its hooks run.
pub struct RecordingLockdown {
    pub log: PathBuf,
    /// Make `enter` fail in the child.
    pub fail_in_child: bool,
}

impl RecordingLockdown {
    /// The lockdown as the child sees it: the log is where `prepare` said.
    pub fn in_child() -> Option<RecordingLockdown> {
        let log = std::env::var_os(LOG_VARIABLE)?;
        Some(RecordingLockdown {
            log: PathBuf::from(log),
            fail_in_child: std::env::var_os(FAIL_VARIABLE).is_some(),
        })
    }
}

impl Lockdown for RecordingLockdown {
    fn prepare(&self, _kind: ChildKind, command: &mut Command) -> io::Result<()> {
        log(&self.log, "launcher: prepare");
        command.env(LOG_VARIABLE, &self.log);
        if self.fail_in_child {
            command.env(FAIL_VARIABLE, "1");
        }
        Ok(())
    }

    fn adopt(&self, _kind: ChildKind, _child: &ChildProcess) -> io::Result<()> {
        log(&self.log, "launcher: adopt");
        Ok(())
    }

    fn enter(&self, _kind: ChildKind) -> io::Result<()> {
        log(&self.log, "child: enter");
        if self.fail_in_child {
            return Err(io::Error::other("the test lockdown was told to fail"));
        }
        Ok(())
    }
}
