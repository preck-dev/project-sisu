// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the constellation sends to a worker manager, shared or service.

use serde::Serialize;
use servo_base::generic_channel::{GenericSender, SendError};

use crate::sharedworker::SharedWorkerRecord;

/// The channel of a worker manager, as the constellation writes it.
pub(crate) enum ManagerSender<T: Serialize> {
    /// A manager that is a thread: a plain send.
    Thread(GenericSender<T>),
    /// A manager that is a process may stop reading. Its channel is written through a queue of
    /// its own, as a content process's script port is: the constellation never waits for it, and
    /// the descriptors that are unread are bounded (`docs/design/process-broker.md`, check 75).
    #[cfg(feature = "multiprocess")]
    Process(preck_broker::ProcessSender<T>),
}

impl<T: Serialize + Send + 'static> ManagerSender<T> {
    /// A sender into `sender`, which the process of `record` reads; `port` names it, for the log
    /// and for the thread that writes it. With no record the manager is a thread.
    pub(crate) fn new(
        sender: GenericSender<T>,
        record: Option<&SharedWorkerRecord>,
        #[cfg_attr(not(feature = "multiprocess"), expect(unused_variables))] port: &'static str,
    ) -> Self {
        match record {
            #[cfg(feature = "multiprocess")]
            Some(record) => Self::Process(preck_broker::ProcessSender::new(record, port, sender)),
            #[cfg(not(feature = "multiprocess"))]
            Some(record) => match *record {},
            None => Self::Thread(sender),
        }
    }

    pub(crate) fn send(&self, message: T) -> Result<(), SendError> {
        match self {
            Self::Thread(sender) => sender.send(message),
            #[cfg(feature = "multiprocess")]
            Self::Process(sender) => sender.send(message),
        }
    }
}
