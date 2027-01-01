// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the constellation keeps of the history states that documents have stored.
//!
//! It knows each of them, so that the data of one that nothing can lead to any more is deleted
//! (issue #1463). A page that history loads again did not store its states, so it is sent them,
//! and only if its origin is the one of the document that stored them (issue #1454).

use content_security_policy::sandboxing_directive::SandboxingFlagSet;
use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::id::{BrowsingContextId, HistoryStateId, PipelineId};
use servo_url::ImmutableOrigin;

use crate::session_history::JointSessionHistory;

/// The origin to keep with a state that a document stores, if any document may be sent the state
/// later. A sandboxed document's origin is one that no other document has.
pub(crate) fn origin_to_keep(
    flags: SandboxingFlagSet,
    origin: Option<&ImmutableOrigin>,
) -> Option<ImmutableOrigin> {
    if flags.contains(SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG) {
        return None;
    }
    origin.filter(|origin| origin.is_tuple()).cloned()
}

/// The history states of one web view. It holds no more than the entries of its history and
/// the pages there are name.
#[derive(Debug, Default)]
pub(crate) struct KeptHistoryStates {
    /// Each stored state, with the frame or tab of the document that stored it, and that
    /// document's origin. A state without an origin is sent to no document.
    stored: FxHashMap<HistoryStateId, (BrowsingContextId, Option<ImmutableOrigin>)>,
    /// The state that each page which history let go had then.
    of_let_go: FxHashMap<PipelineId, HistoryStateId>,
}

impl KeptHistoryStates {
    pub(crate) fn stored(
        &mut self,
        id: HistoryStateId,
        context: BrowsingContextId,
        origin: Option<ImmutableOrigin>,
    ) {
        self.stored.insert(id, (context, origin));
    }

    /// Drop the states of a frame that is closed, and return them. Its entries from
    /// `pushState` and fragment navigation stay in the history and still name them, but no
    /// document is shown in that frame again.
    #[must_use]
    pub(crate) fn drop_frame(&mut self, frame: BrowsingContextId) -> Vec<HistoryStateId> {
        let gone: Vec<_> = self
            .stored
            .iter()
            .filter_map(|(state, (context, _))| (*context == frame).then_some(*state))
            .collect();
        for state in &gone {
            self.stored.remove(state);
        }
        gone
    }

    pub(crate) fn has(&self, id: HistoryStateId) -> bool {
        self.stored.contains_key(&id)
    }

    /// All the states there are, for a web view that is closed.
    pub(crate) fn all(&self) -> Vec<HistoryStateId> {
        self.stored.keys().copied().collect()
    }

    pub(crate) fn let_go(&mut self, pipeline_id: PipelineId, state: HistoryStateId) {
        self.of_let_go.insert(pipeline_id, state);
    }

    pub(crate) fn of_let_go(&self, pipeline_id: PipelineId) -> Option<HistoryStateId> {
        self.of_let_go.get(&pipeline_id).copied()
    }

    /// The origin that goes with the state `id` to a page with the sandbox flags `flags`, or
    /// `None` if that page is not to have the state.
    pub(crate) fn origin_to_send(
        &self,
        id: HistoryStateId,
        flags: SandboxingFlagSet,
    ) -> Option<&ImmutableOrigin> {
        if flags.contains(SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG) {
            return None;
        }
        self.stored.get(&id)?.1.as_ref()
    }

    /// Keep only what `history` can still lead to, and the states `shown` of the pages there
    /// are. Returns the states that are gone: their data is to be deleted.
    #[must_use]
    pub(crate) fn retain(
        &mut self,
        history: &JointSessionHistory,
        shown: Vec<HistoryStateId>,
    ) -> Vec<HistoryStateId> {
        if self.stored.is_empty() && self.of_let_go.is_empty() {
            return Vec::new();
        }
        let (discarded, mut named) = history.names();
        self.of_let_go.retain(|page, _| discarded.contains(page));
        named.extend(shown);
        named.extend(self.of_let_go.values().copied());
        let named: FxHashSet<_> = named;
        let mut gone = Vec::new();
        self.stored.retain(|state, _| {
            let stays = named.contains(state);
            if !stays {
                gone.push(*state);
            }
            stays
        });
        gone
    }
}

#[cfg(test)]
mod tests {
    use servo_base::id::{BrowsingContextId, Index, PipelineNamespaceId};
    use servo_constellation_traits::LoadData;
    use servo_url::ServoUrl;

    use super::*;
    use crate::session_history::{NeedsToReload, SessionHistoryDiff};

    fn url() -> ServoUrl {
        ServoUrl::parse("https://example.org/").unwrap()
    }

    fn page(index: u32) -> PipelineId {
        PipelineId {
            namespace_id: PipelineNamespaceId(2),
            index: Index::new(index).expect("an index"),
        }
    }

    fn frame() -> BrowsingContextId {
        BrowsingContextId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(1).expect("an index"),
        }
    }

    fn state(index: u32) -> HistoryStateId {
        HistoryStateId {
            namespace_id: PipelineNamespaceId(3),
            index: Index::new(index).expect("an index"),
        }
    }

    fn pushed(reloader: NeedsToReload, id: HistoryStateId) -> SessionHistoryDiff {
        SessionHistoryDiff::Pipeline {
            old_entry_key: None,
            new_entry_key: None,
            pipeline_reloader: reloader,
            old_history_state_id: None,
            old_url: url(),
            new_history_state_id: Some(id),
            new_url: url(),
        }
    }

    /// The entry that leads from the let-go page `from` of a frame to another of its pages.
    fn left(from: PipelineId) -> SessionHistoryDiff {
        SessionHistoryDiff::BrowsingContext {
            browsing_context_id: frame(),
            old_reloader: NeedsToReload::Yes(from, LoadData::new_for_new_unrelated_webview(url())),
            new_reloader: NeedsToReload::No(page(9)),
        }
    }

    fn kept(page: PipelineId, id: HistoryStateId) -> KeptHistoryStates {
        let mut states = KeptHistoryStates::default();
        states.stored(id, frame(), Some(url().origin()));
        states.let_go(page, id);
        states
    }

    fn holds(states: &KeptHistoryStates, page: PipelineId, id: HistoryStateId) -> (bool, bool) {
        (
            states.of_let_go(page).is_some(),
            states
                .origin_to_send(id, SandboxingFlagSet::empty())
                .is_some(),
        )
    }

    /// Nothing is left of the states of a frame that has been removed.
    #[test]
    fn test_states_of_a_removed_frame_are_dropped() {
        let id = state(1);
        let mut history = JointSessionHistory::new();
        history.push_diff(left(page(1)));
        let mut states = kept(page(1), id);
        let _ = states.retain(&history, vec![]);
        assert_eq!(holds(&states, page(1), id), (true, true));

        history.remove_entries_for_browsing_context(frame());
        let _ = states.retain(&history, vec![]);
        assert_eq!(holds(&states, page(1), id), (false, false));
    }

    /// Nor of those of a let-go page whose entries a new navigation has cut.
    #[test]
    fn test_states_of_cut_entries_are_dropped() {
        let id = state(1);
        let mut history = JointSessionHistory::new();
        history.future.push(left(page(1)));
        let mut states = kept(page(1), id);
        let _ = states.retain(&history, vec![]);
        assert_eq!(holds(&states, page(1), id), (true, true));

        history.push_diff(left(page(2)));
        let _ = states.retain(&history, vec![]);
        assert_eq!(holds(&states, page(1), id), (false, false));
    }

    /// An entry keeps its state, and so does a page that shows one.
    #[test]
    fn test_states_that_are_named_stay() {
        let (entry, shown) = (state(1), state(2));
        let mut history = JointSessionHistory::new();
        history.push_diff(pushed(NeedsToReload::No(page(1)), entry));
        let mut states = KeptHistoryStates::default();
        states.stored(entry, frame(), Some(url().origin()));
        states.stored(shown, frame(), Some(url().origin()));
        let _ = states.retain(&history, vec![shown]);
        for id in [entry, shown] {
            assert!(
                states
                    .origin_to_send(id, SandboxingFlagSet::empty())
                    .is_some()
            );
        }
    }

    /// Each state that goes is named once, also one that no document may be sent.
    #[test]
    fn test_states_that_are_gone_are_returned() {
        let (entry, unnamed) = (state(1), state(2));
        let mut history = JointSessionHistory::new();
        history.push_diff(pushed(NeedsToReload::No(page(1)), entry));
        let mut states = KeptHistoryStates::default();
        states.stored(entry, frame(), None);
        states.stored(unnamed, frame(), None);
        assert_eq!(states.retain(&history, vec![]), vec![unnamed]);
        assert_eq!(states.retain(&history, vec![]), vec![]);
        assert_eq!(states.all(), vec![entry]);
    }

    /// A closed frame takes its states, also those that its entries still name.
    #[test]
    fn test_states_of_a_closed_frame_are_returned() {
        let (of_frame, of_tab) = (state(1), state(2));
        let tab = BrowsingContextId {
            index: Index::new(2).expect("an index"),
            ..frame()
        };
        let mut states = KeptHistoryStates::default();
        states.stored(of_frame, frame(), None);
        states.stored(of_tab, tab, None);
        assert_eq!(states.drop_frame(frame()), vec![of_frame]);
        assert_eq!(states.all(), vec![of_tab]);
    }

    #[test]
    fn test_no_state_goes_from_or_to_a_sandboxed_document() {
        let sandboxed = SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG;
        let origin = url().origin();
        assert!(origin_to_keep(sandboxed, Some(&origin)).is_none());
        assert!(origin_to_keep(SandboxingFlagSet::empty(), None).is_none());
        let opaque = ImmutableOrigin::new_opaque();
        assert!(origin_to_keep(SandboxingFlagSet::empty(), Some(&opaque)).is_none());

        let id = state(1);
        let states = kept(page(1), id);
        assert!(states.origin_to_send(id, sandboxed).is_none());
        assert_eq!(
            states.origin_to_send(id, SandboxingFlagSet::empty()),
            Some(&origin)
        );
    }
}
