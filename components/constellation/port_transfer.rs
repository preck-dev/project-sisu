// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where a message port is on its way, and which global was last given what waited for it
//! (docs/design/process-broker/1600-port-returns.md).

use log::warn;
#[cfg(feature = "multiprocess")]
use preck_broker::ProcessRecord;
use servo_base::id::{MessagePortId, MessagePortRouterId, ScriptEventLoopId};

use crate::port_backlog::{PortBacklog, PortSender};

#[derive(Debug)]
/// Info related to a message-port tracked by the constellation.
pub(crate) struct MessagePortInfo {
    /// The current state of the messageport.
    pub(crate) state: TransferState,

    /// The id of the entangled port, if any.
    pub(crate) entangled_with: Option<MessagePortId>,

    /// The event loop that last sent the port off: a port that is never finished ends with it.
    pub(crate) sent_off_by: Option<ScriptEventLoopId>,

    /// While messages are kept for the port: the process that keeps it on its way, which they
    /// are counted against. Held from the sending, since the event loop goes with its last
    /// page and the port may stay on its way for longer.
    pub(crate) keeper: Option<PortSender>,
}

impl MessagePortInfo {
    /// `asker` asks to take the port. What waits for it, if it is to be sent now: then it is
    /// the one that keeps the port on its way. While another's answer is out it is that other
    /// that holds the port up, and nothing is noted of `asker` yet.
    pub(crate) fn asked(&mut self, asker: Asker) -> Option<PortBacklog> {
        let buffer = self.state.asked(asker.clone());
        if buffer.is_some() {
            self.sent_off_by = asker.event_loop;
            self.keeper = asker.keeper;
        }
        buffer
    }

    /// The answer that `asker` waited for has come: it is sent what waited.
    pub(crate) fn handed_over(asker: Asker, entangled_with: Option<MessagePortId>) -> Self {
        MessagePortInfo {
            state: TransferState::CompletionInProgress(asker.router, PortBacklog::default()),
            entangled_with,
            sent_off_by: asker.event_loop,
            keeper: asker.keeper,
        }
    }

    /// The global of `router` is gone. As in [`Self::answerer_gone`], and what it was sent for a
    /// port that it has not sent on it will not answer for either.
    pub(crate) fn router_removed(
        &mut self,
        router: MessagePortRouterId,
    ) -> Option<(Asker, PortBacklog)> {
        match self.state {
            // Nobody is left to answer: nothing more is kept, and what comes is dropped, as for
            // any port of a global that is gone.
            TransferState::CompletionInProgress(sent_to, _) if sent_to == router => {
                self.state = TransferState::Managed(router);
                self.sent_off_by = None;
                self.keeper = None;
                None
            },
            _ => self.answerer_gone(|gone| gone == router),
        }
    }

    /// The globals of the routers that `is_gone` names answer no more. A port that had already
    /// been sent on does not wait for them: only what such a global was sent is lost. A request
    /// of one that is gone is for nothing. If another global asks, it is now the one that was
    /// sent what waited, and is returned with what it is to be sent.
    pub(crate) fn answerer_gone(
        &mut self,
        is_gone: impl Fn(MessagePortRouterId) -> bool,
    ) -> Option<(Asker, PortBacklog)> {
        match &mut self.state {
            TransferState::CompletionFailed(sent_to, buffer) if is_gone(*sent_to) => {
                self.state = TransferState::TransferInProgress(std::mem::take(buffer));
            },
            TransferState::CompletionRequested(asker, sent_to, buffer) => {
                let (asker, sent_to) = (asker.clone(), *sent_to);
                let buffer = std::mem::take(buffer);
                match (is_gone(asker.router), is_gone(sent_to)) {
                    (false, false) => {
                        self.state = TransferState::CompletionRequested(asker, sent_to, buffer);
                    },
                    (true, false) => {
                        self.state = TransferState::CompletionFailed(sent_to, buffer);
                    },
                    (false, true) => {
                        *self = Self::handed_over(asker.clone(), self.entangled_with);
                        return Some((asker, buffer));
                    },
                    (true, true) => self.state = TransferState::TransferInProgress(buffer),
                }
            },
            _ => {},
        }
        None
    }

    /// A message of `sent_off_by`, whose process is `keeper`, carries the port. If messages are
    /// kept for it from now on, notes both and says so. A port that already waits is left as its
    /// sending noted it. Also the router whose request is dropped, as in
    /// [`TransferState::shipped`].
    pub(crate) fn carried(
        &mut self,
        sent_off_by: Option<ScriptEventLoopId>,
        keeper: &Option<PortSender>,
    ) -> (bool, Option<MessagePortRouterId>) {
        let (starts_to_wait, dropped) = self.state.carried();
        if starts_to_wait {
            self.sent_off_by = sent_off_by;
            self.keeper = keeper.clone();
        }
        (starts_to_wait, dropped)
    }
}

/// Whether whoever held `initiator` may disentangle `other` with it: the two are entangled. A
/// sender is held to the first port (check 65) and may name any as the second.
pub(crate) fn may_disentangle(initiator: Option<&MessagePortInfo>, other: MessagePortId) -> bool {
    initiator.is_some_and(|info| info.entangled_with == Some(other))
}

/// A global that asks to take a port, and what is noted of it once it is sent what waited.
#[derive(Clone, Debug)]
pub(crate) struct Asker {
    pub(crate) router: MessagePortRouterId,
    /// Its event loop, which the port ends with from then on.
    pub(crate) event_loop: Option<ScriptEventLoopId>,
    /// Its process, which the messages that are kept are counted against from then on.
    pub(crate) keeper: Option<PortSender>,
}

#[derive(Debug)]
/// The state used by MessagePortInfo to represent the various states the port can be in.
pub(crate) enum TransferState {
    /// The port is currently managed by a given global,
    /// identified by its router id.
    Managed(MessagePortRouterId),
    /// The port is currently in-transfer,
    /// and incoming tasks should be buffered until it becomes managed again.
    TransferInProgress(PortBacklog),
    /// A global has requested the transfer to be completed,
    /// it's pending a confirmation of either failure or success to complete the transfer.
    /// What comes meanwhile is kept until then (#1760): a global that has not confirmed may
    /// have sent the port on, and would get it between the others.
    CompletionInProgress(MessagePortRouterId, PortBacklog),
    /// While a completion of a transfer was in progress, the port was shipped,
    /// hence the transfer failed to complete.
    /// We start buffering incoming messages,
    /// while awaiting the return of the previous buffer from the global
    /// that failed to complete the transfer, whose router this names.
    CompletionFailed(MessagePortRouterId, PortBacklog),
    /// While a completion failed, another global requested to complete the transfer.
    /// We are still buffering messages, and awaiting the return of the buffer from the global who failed.
    /// First the global that asks, then the router of the one who failed.
    CompletionRequested(Asker, MessagePortRouterId, PortBacklog),
}

/// As [`refuse_answer`], against the one of `records` that was given the namespace of
/// `router_id`, whatever page the message names. Says whether there is one.
#[cfg(feature = "multiprocess")]
pub(crate) fn refuse_answer_of(
    records: impl IntoIterator<Item = std::sync::Arc<ProcessRecord>>,
    router_id: MessagePortRouterId,
    port_id: MessagePortId,
) -> bool {
    let Some(record) = records
        .into_iter()
        .find(|record| record.was_given_namespace(router_id.namespace_id))
    else {
        return false;
    };
    refuse_answer(&record, port_id);
    true
}

/// Refuse an answer about `port_id` that [`TransferState::may_answer`] does not take. It is one
/// of the refusals that end a process (check 50): every message that changes a port's record is
/// held to its sender (check 65), so no other process can make an honest one's answer be refused.
#[cfg(feature = "multiprocess")]
pub(crate) fn refuse_answer(record: &ProcessRecord, port_id: MessagePortId) {
    record.refuse(
        preck_broker::constellation::CHANNEL,
        "MessagePortTransferResult",
        format!("it answered for {port_id:?}, which it was not sent"),
    );
}

impl TransferState {
    /// Whether messages are kept for the port.
    #[cfg(feature = "multiprocess")]
    pub(crate) fn is_waiting(&self) -> bool {
        matches!(
            self,
            TransferState::TransferInProgress(_) |
                TransferState::CompletionInProgress(..) |
                TransferState::CompletionFailed(..) |
                TransferState::CompletionRequested(..)
        )
    }

    /// Whether an answer from this router about how a transfer ended is taken.
    pub(crate) fn may_answer(&self, router: MessagePortRouterId) -> bool {
        self.sent_to() == Some(router)
    }

    /// The router that was sent what waited for the port, and has not answered for it: the only
    /// one that may say how that transfer ended.
    fn sent_to(&self) -> Option<MessagePortRouterId> {
        match self {
            TransferState::CompletionInProgress(router, _) |
            TransferState::CompletionFailed(router, _) |
            TransferState::CompletionRequested(_, router, _) => Some(*router),
            TransferState::Managed(_) | TransferState::TransferInProgress(_) => None,
        }
    }

    /// The global of `asker` asks to take the port. What waits for it, if it is to be sent
    /// now: else a global that was sent it has not answered yet, or nothing is to be done, and
    /// the state stays one in which the port is kept.
    fn asked(&mut self, asker: Asker) -> Option<PortBacklog> {
        let router = asker.router;
        match self {
            TransferState::TransferInProgress(buffer) => {
                let buffer = std::mem::take(buffer);
                *self = TransferState::CompletionInProgress(router, PortBacklog::default());
                return Some(buffer);
            },
            // Still awaiting the return of the buffer from the global that failed: note who
            // asks now.
            TransferState::CompletionFailed(sent_to, buffer) => {
                *self = TransferState::CompletionRequested(asker, *sent_to, std::mem::take(buffer));
            },
            TransferState::CompletionRequested(waiting, ..) => *waiting = asker,
            TransferState::Managed(_) | TransferState::CompletionInProgress(..) => {
                warn!("Unexpected complete port transfer message received");
            },
        }
        None
    }

    /// A message carries the port: whoever sends it has given the port up, whether or not it
    /// has said so ([`Self::shipped`]) and whatever it has asked since. An honest page has said
    /// so, and then nothing is left to do. Whether the port starts to wait with this, and the
    /// router whose request is dropped.
    pub(crate) fn carried(&mut self) -> (bool, Option<MessagePortRouterId>) {
        let starts_to_wait = matches!(
            self,
            TransferState::Managed(_) | TransferState::CompletionInProgress(..)
        );
        let dropped = self.shipped();
        (starts_to_wait, dropped)
    }

    /// The port has been sent off. A request to take it that waits is that of the one who sends
    /// it off: it is dropped, and its router, which is to be told, is returned.
    pub(crate) fn shipped(&mut self) -> Option<MessagePortRouterId> {
        match self {
            // If shipped while managed, note the start of a transfer.
            TransferState::Managed(_) => {
                *self = TransferState::TransferInProgress(PortBacklog::default());
            },
            // If shipped while completion of a transfer was in progress,
            // the completion failed.
            // This will be followed by a MessagePortTransferFailed message,
            // containing the buffer we previously sent.
            TransferState::CompletionInProgress(router, buffer) => {
                *self = TransferState::CompletionFailed(*router, std::mem::take(buffer));
            },
            // Sent on again by one that was still to take it: a page may do so in the
            // task in which it got the port. What waits stays.
            TransferState::TransferInProgress(_) | TransferState::CompletionFailed(..) => {},
            TransferState::CompletionRequested(asker, sent_to, buffer) => {
                let asker = asker.router;
                *self = TransferState::CompletionFailed(*sent_to, std::mem::take(buffer));
                return Some(asker);
            },
        }
        None
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "multiprocess")]
    use std::sync::Arc;

    use servo_base::id::{PipelineNamespace, PipelineNamespaceId};

    use super::*;

    fn asker(router: MessagePortRouterId) -> Asker {
        Asker {
            router,
            event_loop: None,
            keeper: None,
        }
    }

    #[test]
    fn only_the_router_that_was_sent_the_messages_answers_for_them() {
        PipelineNamespace::install(PipelineNamespaceId(1));
        let (first, second) = (MessagePortRouterId::new(), MessagePortRouterId::new());

        // No answer is out: none is taken, from whoever.
        for state in [
            TransferState::Managed(first),
            TransferState::TransferInProgress(PortBacklog::default()),
        ] {
            assert!(!state.may_answer(first), "{state:?}");
            assert!(!state.may_answer(second), "{state:?}");
        }

        // `first` was sent the messages. In the last state another global asks before `first`
        // has given them back.
        for state in [
            TransferState::CompletionInProgress(first, PortBacklog::default()),
            TransferState::CompletionFailed(first, PortBacklog::default()),
            TransferState::CompletionRequested(asker(second), first, PortBacklog::default()),
        ] {
            assert!(state.may_answer(first), "{state:?}");
            assert!(!state.may_answer(second), "{state:?}");
        }

        // Sending the port on does not change who was sent the messages.
        let mut state = TransferState::Managed(first);
        state.shipped();
        assert!(!state.may_answer(first));
        let mut state = TransferState::CompletionInProgress(first, PortBacklog::default());
        state.shipped();
        assert!(state.may_answer(first));
        assert!(!state.may_answer(second));
    }

    #[test]
    fn a_request_to_take_a_port_never_loses_its_state() {
        PipelineNamespace::install(PipelineNamespaceId(3));
        let (first, second) = (MessagePortRouterId::new(), MessagePortRouterId::new());

        // A port that a global has, or is being given, stays with it.
        for mut state in [
            TransferState::Managed(first),
            TransferState::CompletionInProgress(first, PortBacklog::default()),
        ] {
            let before = format!("{state:?}");
            assert!(state.asked(asker(second)).is_none());
            assert_eq!(format!("{state:?}"), before);
        }

        let mut state = TransferState::TransferInProgress(PortBacklog::default());
        assert!(state.asked(asker(first)).is_some());
        assert!(matches!(state, TransferState::CompletionInProgress(router, _) if router == first));

        let mut state = TransferState::CompletionFailed(first, PortBacklog::default());
        assert!(state.asked(asker(second)).is_none());
        assert!(matches!(
            state,
            TransferState::CompletionRequested(ref waiting, sent_to, _)
                if waiting.router == second && sent_to == first
        ));
        assert!(state.asked(asker(first)).is_none());
        assert!(matches!(
            state,
            TransferState::CompletionRequested(ref waiting, sent_to, _)
                if waiting.router == first && sent_to == first
        ));
    }

    #[test]
    fn a_port_that_is_carried_is_not_taken_by_who_carries_it() {
        PipelineNamespace::install(PipelineNamespaceId(4));
        let (first, second) = (MessagePortRouterId::new(), MessagePortRouterId::new());

        // Carried without a word, or taken again after the word: it is on its way.
        let mut state = TransferState::Managed(first);
        state.carried();
        assert!(matches!(state, TransferState::TransferInProgress(_)));
        let mut state = TransferState::CompletionInProgress(first, PortBacklog::default());
        state.carried();
        assert!(matches!(state, TransferState::CompletionFailed(sent_to, _) if sent_to == first));

        // A request that waits for another's answer is given up, and its router is named.
        for carried in [false, true] {
            let mut state =
                TransferState::CompletionRequested(asker(second), first, PortBacklog::default());
            let dropped = if carried {
                state.carried().1
            } else {
                state.shipped()
            };
            assert_eq!(dropped, Some(second));
            assert!(
                matches!(state, TransferState::CompletionFailed(sent_to, _) if sent_to == first)
            );
        }
        let mut state =
            TransferState::CompletionRequested(asker(second), first, PortBacklog::default());
        state.carried();
        assert!(matches!(state, TransferState::CompletionFailed(sent_to, _) if sent_to == first));

        // A port that was sent off as it should be stays as it is.
        for mut state in [
            TransferState::TransferInProgress(PortBacklog::default()),
            TransferState::CompletionFailed(first, PortBacklog::default()),
        ] {
            let before = format!("{state:?}");
            state.carried();
            assert_eq!(format!("{state:?}"), before);
        }
    }

    #[cfg(feature = "multiprocess")]
    #[test]
    fn a_refused_answer_counts_against_the_process_of_the_router() {
        PipelineNamespace::install(PipelineNamespaceId(7));
        let router = MessagePortRouterId::new();
        let port = MessagePortId::new();
        let (other, routers) = (ProcessRecord::new("other"), ProcessRecord::new("router's"));
        other.set_own_namespace(PipelineNamespaceId(8));
        routers.set_own_namespace(PipelineNamespaceId(7));

        assert!(refuse_answer_of(
            [other.clone(), routers.clone()],
            router,
            port
        ));
        assert_eq!((other.refused(), routers.refused()), (0, 1));
        assert!(!refuse_answer_of([other.clone()], router, port));
        assert_eq!(other.refused(), 0);
    }

    #[cfg(feature = "multiprocess")]
    #[test]
    fn a_port_that_starts_to_wait_when_it_is_carried_counts_against_who_carries_it() {
        PipelineNamespace::install(PipelineNamespaceId(5));
        let router = MessagePortRouterId::new();
        let (first, second) = (ScriptEventLoopId::new(), ScriptEventLoopId::new());
        let process = |name: &str| ProcessRecord::new(name);
        let (before, carrier) = (process("sent it before"), process("carries it"));
        let is_of = |keeper: &Option<PortSender>, record: &Arc<ProcessRecord>| matches!(keeper, Some(PortSender::Process(kept)) if Arc::ptr_eq(kept, record));
        let info = |state| MessagePortInfo {
            state,
            entangled_with: None,
            sent_off_by: None,
            keeper: None,
        };
        let keeper = Some(PortSender::Process(carrier.clone()));

        for state in [
            TransferState::Managed(router),
            TransferState::CompletionInProgress(router, PortBacklog::default()),
        ] {
            let mut info = info(state);
            assert!(info.carried(Some(first), &keeper).0, "{info:?}");
            assert_eq!(info.sent_off_by, Some(first));
            assert!(is_of(&info.keeper, &carrier));
        }

        // It waits already: it stays with who sent it off.
        let mut info = info(TransferState::TransferInProgress(PortBacklog::default()));
        info.sent_off_by = Some(second);
        info.keeper = Some(PortSender::Process(before.clone()));
        assert!(!info.carried(Some(first), &keeper).0);
        assert_eq!(info.sent_off_by, Some(second));
        assert!(is_of(&info.keeper, &before));
    }

    #[cfg(feature = "multiprocess")]
    #[test]
    fn who_asks_keeps_the_port_only_once_it_is_sent_what_waited() {
        PipelineNamespace::install(PipelineNamespaceId(6));
        let (first, second) = (MessagePortRouterId::new(), MessagePortRouterId::new());
        let (sender, receiver) = (ScriptEventLoopId::new(), ScriptEventLoopId::new());
        let (of_sender, of_receiver) = (
            ProcessRecord::new("sent it on"),
            ProcessRecord::new("asks for it"),
        );
        let is_of = |keeper: &Option<PortSender>, record: &Arc<ProcessRecord>| matches!(keeper, Some(PortSender::Process(kept)) if Arc::ptr_eq(kept, record));
        let asker = Asker {
            router: second,
            event_loop: Some(receiver),
            keeper: Some(PortSender::Process(of_receiver.clone())),
        };
        let info = |state| MessagePortInfo {
            state,
            entangled_with: None,
            sent_off_by: Some(sender),
            keeper: Some(PortSender::Process(of_sender.clone())),
        };

        // `first` has not answered: it is the one that holds the port up, however often the
        // other asks.
        let mut waiting = info(TransferState::CompletionFailed(
            first,
            PortBacklog::default(),
        ));
        for _ in 0..2 {
            assert!(waiting.asked(asker.clone()).is_none());
            assert_eq!(waiting.sent_off_by, Some(sender));
            assert!(is_of(&waiting.keeper, &of_sender));
        }

        let handed = MessagePortInfo::handed_over(asker.clone(), None);
        assert!(handed.state.may_answer(second));
        assert_eq!(handed.sent_off_by, Some(receiver));
        assert!(is_of(&handed.keeper, &of_receiver));

        // Nothing is out: what waits is sent at once.
        let mut at_once = info(TransferState::TransferInProgress(PortBacklog::default()));
        assert!(at_once.asked(asker).is_some());
        assert_eq!(at_once.sent_off_by, Some(receiver));
        assert!(is_of(&at_once.keeper, &of_receiver));
    }

    #[test]
    fn a_global_that_is_gone_is_not_waited_for() {
        PipelineNamespace::install(PipelineNamespaceId(7));
        let (first, second) = (MessagePortRouterId::new(), MessagePortRouterId::new());
        let after_removal = |state, router| {
            let mut info = MessagePortInfo {
                state,
                entangled_with: None,
                sent_off_by: Some(ScriptEventLoopId::new()),
                keeper: Some(PortSender::Unbounded),
            };
            info.router_removed(router);
            info
        };

        let info = after_removal(
            TransferState::CompletionInProgress(first, PortBacklog::default()),
            first,
        );
        assert!(matches!(info.state, TransferState::Managed(router) if router == first));
        assert!(info.sent_off_by.is_none() && info.keeper.is_none());

        let info = after_removal(
            TransferState::CompletionRequested(asker(second), first, PortBacklog::default()),
            second,
        );
        assert!(
            matches!(info.state, TransferState::CompletionFailed(router, _) if router == first)
        );
        assert!(info.keeper.is_some());

        // Another's removal changes nothing.
        let info = after_removal(
            TransferState::CompletionInProgress(first, PortBacklog::default()),
            second,
        );
        assert!(matches!(
            info.state,
            TransferState::CompletionInProgress(..)
        ));
        assert!(info.keeper.is_some());
    }

    #[test]
    fn a_port_sent_on_does_not_wait_for_a_global_that_is_gone() {
        PipelineNamespace::install(PipelineNamespaceId(8));
        let (first, second) = (MessagePortRouterId::new(), MessagePortRouterId::new());
        let (sender, receiver) = (ScriptEventLoopId::new(), ScriptEventLoopId::new());
        let asker = Asker {
            router: second,
            event_loop: Some(receiver),
            keeper: None,
        };
        let info = |state| MessagePortInfo {
            state,
            entangled_with: None,
            sent_off_by: Some(sender),
            keeper: None,
        };
        let failed = || TransferState::CompletionFailed(first, PortBacklog::default());
        let requested =
            || TransferState::CompletionRequested(asker.clone(), first, PortBacklog::default());

        // Nobody asks yet: whoever does is sent what waits.
        let mut port = info(failed());
        assert!(port.router_removed(first).is_none());
        assert!(matches!(port.state, TransferState::TransferInProgress(_)));
        assert_eq!(port.sent_off_by, Some(sender));

        // One asks: it is sent what waits now.
        let mut port = info(requested());
        let handed = port.router_removed(first);
        assert_eq!(handed.map(|(asker, _)| asker.router), Some(second));
        assert!(port.state.may_answer(second));
        assert_eq!(port.sent_off_by, Some(receiver));

        // As when the process of both ends, or of one of them.
        let mut port = info(requested());
        assert!(port.answerer_gone(|_| true).is_none());
        assert!(matches!(port.state, TransferState::TransferInProgress(_)));
        for mut port in [info(failed()), info(requested())] {
            assert!(port.answerer_gone(|router| router == second).is_none());
            assert!(
                matches!(port.state, TransferState::CompletionFailed(router, _) if router == first)
            );
        }
        // A port that a global was sent and has not sent on is left to end with its process.
        let mut port = info(TransferState::CompletionInProgress(
            first,
            PortBacklog::default(),
        ));
        assert!(port.answerer_gone(|_| true).is_none());
        assert!(matches!(
            port.state,
            TransferState::CompletionInProgress(..)
        ));
    }

    #[test]
    fn only_the_other_end_of_a_port_is_disentangled_with_it() {
        PipelineNamespace::install(PipelineNamespaceId(9));
        let (peer, stranger) = (MessagePortId::new(), MessagePortId::new());
        let info = |entangled_with| MessagePortInfo {
            state: TransferState::Managed(MessagePortRouterId::new()),
            entangled_with,
            sent_off_by: None,
            keeper: None,
        };
        assert!(may_disentangle(Some(&info(Some(peer))), peer));
        assert!(!may_disentangle(Some(&info(Some(peer))), stranger));
        assert!(!may_disentangle(Some(&info(None)), stranger));
        assert!(!may_disentangle(None, stranger));
    }

    #[cfg(feature = "multiprocess")]
    #[test]
    fn answers_for_ports_that_a_process_was_not_sent_end_it() {
        PipelineNamespace::install(PipelineNamespaceId(2));
        let port = MessagePortId::new();
        let record = ProcessRecord::new("answers for others");

        for _ in 0..preck_broker::MOST_REFUSALS_IN_WINDOW {
            refuse_answer(&record, port);
        }
        assert_eq!(record.refused(), preck_broker::MOST_REFUSALS_IN_WINDOW);
        assert!(record.why_to_end(std::time::Duration::ZERO).is_some());
    }
}
