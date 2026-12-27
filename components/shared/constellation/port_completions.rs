// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a global has asked the constellation for, to complete the transfer of its ports, so that
//! it knows an answer that comes after the port has gone on (#1760).

use malloc_size_of_derive::MallocSizeOf;
use rustc_hash::FxHashMap;
use servo_base::id::MessagePortId;

/// The requests of one port that are not answered.
#[derive(Debug, Default, MallocSizeOf)]
struct Requests {
    unanswered: u32,
    /// How many of them, the oldest, were made before the global last sent the port on.
    stale: u32,
}

/// The requests of one port router. Each is answered once, in the order of asking, by a
/// completion or by `MessagePortMsg::CompletionDropped`.
#[derive(Debug, Default, MallocSizeOf)]
pub struct PortCompletions(FxHashMap<MessagePortId, Requests>);

impl PortCompletions {
    /// The global asks to complete the transfer of `port`.
    pub fn asked(&mut self, port: MessagePortId) {
        self.0.entry(port).or_default().unanswered += 1;
    }

    /// Whether every request has been answered.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The global sends `port` on.
    pub fn sent_on(&mut self, port: MessagePortId) {
        if let Some(requests) = self.0.get_mut(&port) {
            requests.stale = requests.unanswered;
        }
    }

    /// An answer for `port` has come. Whether its request was made since the global last sent the
    /// port on: only then are the messages for the port that the global has now.
    pub fn answered(&mut self, port: MessagePortId) -> bool {
        let Some(requests) = self.0.get_mut(&port) else {
            return true;
        };
        let current = requests.stale == 0;
        requests.stale = requests.stale.saturating_sub(1);
        requests.unanswered = requests.unanswered.saturating_sub(1);
        if requests.unanswered == 0 {
            self.0.remove(&port);
        }
        current
    }
}

#[cfg(test)]
mod tests {
    use servo_base::id::{PipelineNamespace, PipelineNamespaceId};

    use super::*;

    #[test]
    fn an_answer_to_a_request_from_before_the_port_went_on_is_not_for_it() {
        PipelineNamespace::install(PipelineNamespaceId(1));
        let (port, other) = (MessagePortId::new(), MessagePortId::new());
        let mut completions = PortCompletions::default();

        assert!(completions.is_empty());
        completions.asked(port);
        assert!(!completions.is_empty());
        assert!(completions.answered(port));
        assert!(completions.is_empty());

        // Sent on, come back and asked for again before the first answer: then twice.
        completions.asked(port);
        completions.asked(other);
        completions.sent_on(port);
        completions.asked(port);
        assert!(completions.answered(other));
        assert!(!completions.answered(port));
        assert!(completions.answered(port));

        completions.asked(port);
        completions.sent_on(port);
        completions.asked(port);
        completions.sent_on(port);
        completions.asked(port);
        assert!(!completions.answered(port));
        assert!(!completions.answered(port));
        assert!(completions.answered(port));
        assert!(completions.0.is_empty());
    }
}
