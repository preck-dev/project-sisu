// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The message ports that the constellation has handed to one process (check 65), and what the
//! process keeps of its rights to them after it has passed them on.

use std::collections::{BTreeMap, HashMap};

use servo_base::id::MessagePortId;

/// The most ports that a process was handed and has passed on again for which it keeps the right
/// to post to them and to their other ends. The one passed on the longest ago goes first: the
/// right is only there for what a page posted before it passed the port on, which goes out soon.
pub const MOST_PASSED_ON_PORTS: usize = 16 * 1024;

/// The most port numbers of its own that one process may have made or passed on, and not
/// disentangled since. At it, a message of the process that makes another, or carries another for
/// the first time, is refused. Ports of another's numbers that it was handed take no room, so that
/// nobody can use up a process's room by posting ports to it (#1600).
pub const MOST_PORT_NUMBERS_OF_A_PROCESS: usize = 1 << 20;

struct Handed {
    /// When the process passed the port on, as a count of such; `None` while it holds it.
    passed_on: Option<u64>,
    /// When the process disentangled the port, which it still holds: a page may send on a
    /// port whose other end was closed.
    disentangled: Option<u64>,
    /// What the port was entangled with when it was handed over.
    other_end: Option<MessagePortId>,
}

#[derive(Default)]
pub(crate) struct HandedPorts {
    ports: HashMap<MessagePortId, Handed>,
    /// The ports of `ports` that were passed on, the longest ago first.
    passed_on: BTreeMap<u64, MessagePortId>,
    /// The ports of `ports` that were disentangled and not passed on since, the longest ago
    /// first.
    disentangled: BTreeMap<u64, MessagePortId>,
    next: u64,
    /// The other ends of the ports of `ports`, and of how many each is one.
    other_ends: HashMap<MessagePortId, usize>,
}

impl HandedPorts {
    /// The process is handed `port`, and holds it.
    pub(crate) fn hand(&mut self, port: MessagePortId) {
        let handed = self.ports.entry(port).or_insert(Handed {
            passed_on: None,
            disentangled: None,
            other_end: None,
        });
        if let Some(when) = handed.passed_on.take() {
            self.passed_on.remove(&when);
        }
        if let Some(when) = handed.disentangled.take() {
            self.disentangled.remove(&when);
        }
    }

    /// The port `port`, which was handed to the process, is entangled with `other`.
    pub(crate) fn hand_other_end(&mut self, port: MessagePortId, other: MessagePortId) {
        let Some(handed) = self.ports.get_mut(&port) else {
            return;
        };
        if handed.other_end == Some(other) {
            return;
        }
        let before = handed.other_end.replace(other);
        *self.other_ends.entry(other).or_default() += 1;
        if let Some(before) = before {
            self.forget_other_end(before);
        }
    }

    /// The process passes `port` on. Nothing to do for one that it was not handed.
    pub(crate) fn pass_on(&mut self, port: MessagePortId) {
        let Some(handed) = self.ports.get_mut(&port) else {
            return;
        };
        if handed.passed_on.is_some() {
            return;
        }
        if let Some(when) = handed.disentangled.take() {
            self.disentangled.remove(&when);
        }
        handed.passed_on = Some(self.next);
        self.passed_on.insert(self.next, port);
        self.next += 1;
        while self.passed_on.len() > MOST_PASSED_ON_PORTS {
            let Some((_, oldest)) = self.passed_on.pop_first() else {
                break;
            };
            self.forget(oldest);
        }
    }

    /// The process disentangles `port`. It holds it still, but only the last
    /// [`MOST_PASSED_ON_PORTS`] such are kept: a closed port may no longer count against its
    /// maker, so nothing else bounds them. Nothing to do for one that it does not hold.
    pub(crate) fn disentangle(&mut self, port: MessagePortId) {
        let Some(handed) = self.ports.get_mut(&port) else {
            return;
        };
        if handed.passed_on.is_some() || handed.disentangled.is_some() {
            return;
        }
        handed.disentangled = Some(self.next);
        self.disentangled.insert(self.next, port);
        self.next += 1;
        while self.disentangled.len() > MOST_PASSED_ON_PORTS {
            let Some((_, oldest)) = self.disentangled.pop_first() else {
                break;
            };
            self.forget(oldest);
        }
    }

    fn forget(&mut self, port: MessagePortId) {
        if let Some(other) = self.ports.remove(&port).and_then(|gone| gone.other_end) {
            self.forget_other_end(other);
        }
    }

    fn forget_other_end(&mut self, other: MessagePortId) {
        if let Some(count) = self.other_ends.get_mut(&other) {
            *count -= 1;
            if *count == 0 {
                self.other_ends.remove(&other);
            }
        }
    }

    /// Whether the process was handed `port` and has not passed it on since.
    pub(crate) fn holds(&self, port: MessagePortId) -> bool {
        self.ports
            .get(&port)
            .is_some_and(|handed| handed.passed_on.is_none())
    }

    /// Whether `port` was handed to the process, or is the other end of one that was.
    pub(crate) fn may_post_to(&self, port: MessagePortId) -> bool {
        self.ports.contains_key(&port) || self.other_ends.contains_key(&port)
    }

    /// How many ports that were passed on are kept.
    pub(crate) fn passed_on_count(&self) -> usize {
        self.passed_on.len()
    }
}
