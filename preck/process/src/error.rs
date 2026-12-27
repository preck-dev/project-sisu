// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::{fmt, io};

use log::error;

use crate::kind::ChildKind;

/// The words in the reason of a start that failed because this system has neither of the two
/// kernel rules that the Linux lockdown holds paths with: it refused the mount namespace, which
/// needs a user namespace, and it has no Landlock. The window looks for them, to say so.
pub const NO_PATH_RULE: &str = "this system offers neither a user namespace nor Landlock";

/// A child that could not be started, with the reason in its message. The message begins "Could
/// not start a content process" (or a worker process) and says why. It is logged when the error
/// is made, so that it is seen whatever the caller does with the error.
#[derive(Debug)]
pub struct StartError {
    kind: io::ErrorKind,
    message: String,
}

impl StartError {
    pub(crate) fn new(child: ChildKind, kind: io::ErrorKind, reason: impl fmt::Display) -> Self {
        let message = format!("Could not start a {}: {reason}", child.label());
        error!("{message}");
        StartError { kind, message }
    }

    /// What kind of failure it was.
    pub fn kind(&self) -> io::ErrorKind {
        self.kind
    }

    /// The whole message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for StartError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for StartError {}

impl From<StartError> for io::Error {
    fn from(error: StartError) -> io::Error {
        io::Error::new(error.kind, error.message)
    }
}

/// Servo's constellation reports a failed start as an `IpcError`.
impl From<StartError> for ipc_channel::IpcError {
    fn from(error: StartError) -> ipc_channel::IpcError {
        ipc_channel::IpcError::Io(error.into())
    }
}
