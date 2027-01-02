/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::RefCell;
use std::cmp::PartialEq;
use std::fmt;
use std::rc::Rc;

use embedder_traits::ViewportDetails;
use log::debug;
use malloc_size_of::{MallocConditionalSizeOf, MallocSizeOf, MallocSizeOfOps};
use rustc_hash::FxHashSet;
use servo_base::id::{BrowsingContextId, HistoryStateId, PipelineId, WebViewId};
use servo_constellation_traits::{HistoryEntryKey, LoadData};
use servo_url::ServoUrl;

use crate::browsingcontext::NewBrowsingContextInfo;
use crate::constellation::BrowsingContextGroup;

/// Represents the joint session history
/// <https://html.spec.whatwg.org/multipage/#joint-session-history>
#[derive(Debug)]
pub struct JointSessionHistory {
    /// Diffs used to traverse to past entries. The most recent entries are at the back,
    /// the oldest entries are at the front.
    pub past: Vec<SessionHistoryDiff>,

    /// Diffs used to traverse to future entries. Oldest entries are at the back,
    /// the most recent entries are at the front.
    pub future: Vec<SessionHistoryDiff>,
}

impl JointSessionHistory {
    pub fn new() -> JointSessionHistory {
        JointSessionHistory {
            past: Vec::new(),
            future: Vec::new(),
        }
    }

    pub fn history_length(&self) -> usize {
        self.past.len() + 1 + self.future.len()
    }

    /// The bytes of the entries, for the memory report: the lists, and what each discarded
    /// document is loaded again from. It is not the whole of a `LoadData`: its addresses, body,
    /// headers and source, which are what can be large.
    pub(crate) fn size(&self, ops: &mut MallocSizeOfOps) -> usize {
        let lists =
            (self.past.capacity() + self.future.capacity()) * size_of::<SessionHistoryDiff>();
        let mut load = |reloader: &NeedsToReload| match reloader {
            NeedsToReload::No(_) => 0,
            NeedsToReload::Yes(_, load_data) => {
                load_data.url.size_of(ops) +
                    load_data.about_base_url.size_of(ops) +
                    load_data.srcdoc.capacity() +
                    load_data
                        .policy_container
                        .as_ref()
                        .map_or(0, |policy| policy.conditional_size_of(ops)) +
                    load_data
                        .headers
                        .iter()
                        .map(|(name, value)| name.as_str().len() + value.len())
                        .sum::<usize>() +
                    load_data
                        .form_post
                        .as_ref()
                        .map_or(0, |form| form.body.len())
            },
        };
        lists +
            self.past
                .iter()
                .chain(&self.future)
                .map(|diff| match diff {
                    SessionHistoryDiff::BrowsingContext {
                        old_reloader,
                        new_reloader,
                        ..
                    } => load(old_reloader) + load(new_reloader),
                    SessionHistoryDiff::Pipeline {
                        pipeline_reloader, ..
                    } |
                    SessionHistoryDiff::Hash {
                        pipeline_reloader, ..
                    } => load(pipeline_reloader),
                })
                .sum::<usize>()
    }

    /// Forget the oldest entries until there are at most `most`, the current one counted.
    /// Returns what led from one forgotten entry to the next.
    pub(crate) fn drop_oldest(&mut self, most: usize) -> Vec<SessionHistoryDiff> {
        let excess = self.history_length().saturating_sub(most.max(1));
        self.past.drain(..excess.min(self.past.len())).collect()
    }

    pub fn push_diff(&mut self, diff: SessionHistoryDiff) -> Vec<SessionHistoryDiff> {
        debug!("pushing a past entry; removing future");
        self.past.push(diff);
        std::mem::take(&mut self.future)
    }

    /// Add an entry after the one of the documents that are shown, while the history is
    /// `behind` entries before that one. It stays where it is, one entry further from there.
    pub fn push_diff_ahead(
        &mut self,
        mut diff: SessionHistoryDiff,
        behind: usize,
    ) -> Vec<SessionHistoryDiff> {
        let current = self.past.len();
        for _ in 0..behind {
            self.past.extend(self.future.pop());
        }
        diff.follow(&self.past[current..]);
        let removed = self.push_diff(diff);
        while self.past.len() > current {
            self.future.extend(self.past.pop());
        }
        removed
    }

    /// What the frame `context_id` shows on the current entry, if an entry says.
    pub fn document_of(&self, context_id: BrowsingContextId) -> Option<NeedsToReload> {
        let in_future = self.future.iter().rev().find_map(|diff| match diff {
            SessionHistoryDiff::BrowsingContext {
                browsing_context_id,
                old_reloader,
                ..
            } if *browsing_context_id == context_id => Some(old_reloader.clone()),
            _ => None,
        });
        in_future.or_else(|| {
            self.past.iter().rev().find_map(|diff| match diff {
                SessionHistoryDiff::BrowsingContext {
                    browsing_context_id,
                    new_reloader,
                    ..
                } if *browsing_context_id == context_id => Some(new_reloader.clone()),
                _ => None,
            })
        })
    }

    /// The name of the entry of the document of `pipeline_id`, discarded or not, that the
    /// history is at. `None` if the history has no entries of its own for the document.
    pub(crate) fn entry_key_of(&self, pipeline_id: PipelineId) -> Option<Option<HistoryEntryKey>> {
        let behind = self.past.iter().rev().find_map(|diff| {
            diff.entry_keys(pipeline_id)
                .map(|[_, new_entry_key]| new_entry_key)
        });
        behind.or_else(|| {
            self.future.iter().rev().find_map(|diff| {
                diff.entry_keys(pipeline_id)
                    .map(|[old_entry_key, _]| old_entry_key)
            })
        })
    }

    /// The names of the entries of the page `pipeline_id`, discarded or not.
    pub(crate) fn entry_keys_of(&self, pipeline_id: PipelineId) -> FxHashSet<HistoryEntryKey> {
        self.past
            .iter()
            .chain(&self.future)
            .filter_map(|diff| diff.entry_keys(pipeline_id))
            .flatten()
            .flatten()
            .collect()
    }

    /// The document of `pipeline_id` is a new one for the entry that the history is at, and
    /// calls that one `None`. The entries were named by the document before it, which may have
    /// called another one so. Returns the name that the entry had, and the one that the entry
    /// which was called `None` has now, if the history has entries for the document.
    pub(crate) fn name_entries_of_new_document(
        &mut self,
        pipeline_id: PipelineId,
    ) -> Option<(Option<HistoryEntryKey>, HistoryEntryKey)> {
        let current = self.entry_key_of(pipeline_id)?;
        let first = HistoryEntryKey::new();
        for diff in self.past.iter_mut().chain(self.future.iter_mut()) {
            if !diff.changes_document(pipeline_id) {
                continue;
            }
            if let SessionHistoryDiff::Pipeline {
                old_entry_key,
                new_entry_key,
                ..
            } |
            SessionHistoryDiff::Hash {
                old_entry_key,
                new_entry_key,
                ..
            } = diff
            {
                for key in [old_entry_key, new_entry_key] {
                    if *key == current {
                        *key = None;
                    } else if key.is_none() {
                        *key = Some(first);
                    }
                }
            }
        }
        Some((current, first))
    }

    pub fn replace_reloader(&mut self, old_reloader: NeedsToReload, new_reloader: NeedsToReload) {
        for diff in self.past.iter_mut().chain(self.future.iter_mut()) {
            diff.replace_reloader(&old_reloader, &new_reloader);
        }
    }

    /// The discarded pages that the entries load again, and the history states that they name.
    pub(crate) fn names(&self) -> (FxHashSet<PipelineId>, FxHashSet<HistoryStateId>) {
        let mut discarded = FxHashSet::default();
        let mut states = FxHashSet::default();
        let mut note = |reloader: &NeedsToReload| {
            if let NeedsToReload::Yes(pipeline_id, _) = reloader {
                discarded.insert(*pipeline_id);
            }
        };
        for diff in self.past.iter().chain(&self.future) {
            match diff {
                SessionHistoryDiff::BrowsingContext {
                    old_reloader,
                    new_reloader,
                    ..
                } => {
                    note(old_reloader);
                    note(new_reloader);
                },
                SessionHistoryDiff::Pipeline {
                    pipeline_reloader,
                    old_history_state_id,
                    new_history_state_id,
                    ..
                } |
                SessionHistoryDiff::Hash {
                    pipeline_reloader,
                    old_history_state_id,
                    new_history_state_id,
                    ..
                } => {
                    note(pipeline_reloader);
                    states.extend(*old_history_state_id);
                    states.extend(*new_history_state_id);
                },
            }
        }
        (discarded, states)
    }

    /// The address and history state of the current entry of the discarded page `pipeline_id`,
    /// if it has entries of its own: the end of the last change within it behind the current
    /// entry, or else the start of the first one ahead.
    pub(crate) fn entry_of_discarded(
        &self,
        pipeline_id: PipelineId,
    ) -> Option<(&ServoUrl, Option<HistoryStateId>)> {
        type End<'a> = (&'a ServoUrl, Option<HistoryStateId>);
        fn ends(diff: &SessionHistoryDiff, pipeline_id: PipelineId) -> Option<[End<'_>; 2]> {
            match *diff {
                SessionHistoryDiff::Pipeline {
                    pipeline_reloader: NeedsToReload::Yes(id, _),
                    old_history_state_id,
                    ref old_url,
                    new_history_state_id,
                    ref new_url,
                    ..
                } |
                SessionHistoryDiff::Hash {
                    pipeline_reloader: NeedsToReload::Yes(id, _),
                    old_history_state_id,
                    ref old_url,
                    new_history_state_id,
                    ref new_url,
                    ..
                } if id == pipeline_id => Some([
                    (old_url, old_history_state_id),
                    (new_url, new_history_state_id),
                ]),
                _ => None,
            }
        }
        let behind = self
            .past
            .iter()
            .rev()
            .find_map(|diff| ends(diff, pipeline_id))
            .map(|[_, new]| new);
        behind.or_else(|| {
            self.future
                .iter()
                .rev()
                .find_map(|diff| ends(diff, pipeline_id))
                .map(|[old, _]| old)
        })
    }

    /// The history states of the entries of the page `pipeline_id`, discarded or not.
    pub(crate) fn states_of(&self, pipeline_id: PipelineId) -> FxHashSet<HistoryStateId> {
        self.past
            .iter()
            .chain(&self.future)
            .filter_map(|diff| match diff {
                SessionHistoryDiff::Pipeline {
                    pipeline_reloader,
                    old_history_state_id,
                    new_history_state_id,
                    ..
                } |
                SessionHistoryDiff::Hash {
                    pipeline_reloader,
                    old_history_state_id,
                    new_history_state_id,
                    ..
                } if match pipeline_reloader {
                    NeedsToReload::No(id) | NeedsToReload::Yes(id, _) => *id == pipeline_id,
                } =>
                {
                    Some([*old_history_state_id, *new_history_state_id])
                },
                _ => None,
            })
            .flatten()
            .flatten()
            .collect()
    }

    /// Another document takes the place of `replaced`, a page of `context_id`, on the current
    /// entry alone. The entries before and after it that `replaced` made stay its own: they
    /// load it again from `load_data`. The two sides get a page of their own each, `ids`,
    /// which lie one behind and one ahead of the new document. Returns the history state of
    /// each neighbour that has one, with the page that is to get it.
    pub(crate) fn leave_other_entries(
        &mut self,
        context_id: BrowsingContextId,
        replaced: &NeedsToReload,
        load_data: &LoadData,
        ids: (PipelineId, PipelineId),
    ) -> Vec<(PipelineId, HistoryStateId)> {
        let mut neighbour_states = Vec::new();
        // Both lists end next to the current entry, so the last difference of the document in
        // each is the one between that entry and its neighbour.
        for (diffs, id, is_past) in [
            (&mut self.past, ids.0, true),
            (&mut self.future, ids.1, false),
        ] {
            let Some((index, (url, state))) =
                diffs.iter().enumerate().rev().find_map(|(index, diff)| {
                    let [old, new] = diff.ends_in(replaced)?;
                    let (url, state) = if is_past { old } else { new };
                    Some((index, (url.clone(), state)))
                })
            else {
                continue;
            };
            neighbour_states.extend(state.map(|state| (id, state)));
            let mut load_data = load_data.clone();
            load_data.url = url;
            let left = NeedsToReload::Yes(id, load_data);
            for diff in &mut diffs[..=index] {
                diff.replace_reloader(replaced, &left);
            }
            // Between the neighbour and the current entry, the document changes now.
            let (old_reloader, new_reloader) = if is_past {
                (left, replaced.clone())
            } else {
                (replaced.clone(), left)
            };
            diffs[index] = SessionHistoryDiff::BrowsingContext {
                browsing_context_id: context_id,
                old_reloader,
                new_reloader,
            };
        }
        neighbour_states
    }

    /// Change what the discarded pages of `browsing_context_id` are loaded again from.
    pub(crate) fn change_discarded_load_data(
        &mut self,
        browsing_context_id: BrowsingContextId,
        change: impl Fn(&mut LoadData),
    ) {
        for diff in self.past.iter_mut().chain(self.future.iter_mut()) {
            if let SessionHistoryDiff::BrowsingContext {
                browsing_context_id: changed,
                old_reloader,
                new_reloader,
            } = diff &&
                *changed == browsing_context_id
            {
                for reloader in [old_reloader, new_reloader] {
                    if let NeedsToReload::Yes(_, load_data) = reloader {
                        change(load_data);
                    }
                }
            }
        }
    }

    /// The names of the entries of the page `pipeline_id` as they follow each other, the first
    /// one first: the order that [`Self::split_lost_document`] asks for their new ids in.
    /// Empty if no change leads from one entry of the page to another.
    pub(crate) fn entry_keys_in_order(
        &self,
        pipeline_id: PipelineId,
    ) -> Vec<Option<HistoryEntryKey>> {
        let mut keys = Vec::new();
        // The future is stored with the next entry last.
        for diff in self.past.iter().chain(self.future.iter().rev()) {
            if let Some([old_entry_key, new_entry_key]) = diff.entry_keys(pipeline_id) {
                if keys.is_empty() {
                    keys.push(old_entry_key);
                }
                keys.push(new_entry_key);
            }
        }
        keys
    }

    /// The process of the document of `pipeline_id` in `browsing_context_id` is gone: every
    /// entry that the document made loads it again. The entries that it added with `pushState`
    /// or by fragment navigation become documents of their own, each with its own address, so
    /// that a traversal between them loads too. `load_data` is how the document is loaded.
    /// Returns what stands for the entry that the history is at, if that one was the document's.
    pub fn split_lost_document(
        &mut self,
        browsing_context_id: BrowsingContextId,
        pipeline_id: PipelineId,
        load_data: LoadData,
        mut new_id: impl FnMut() -> PipelineId,
    ) -> NeedsToReload {
        let lost = NeedsToReload::No(pipeline_id);
        let first_url =
            self.past
                .iter()
                .chain(self.future.iter().rev())
                .find_map(|diff| match diff {
                    SessionHistoryDiff::Pipeline {
                        pipeline_reloader,
                        old_url,
                        ..
                    } |
                    SessionHistoryDiff::Hash {
                        pipeline_reloader,
                        old_url,
                        ..
                    } if *pipeline_reloader == lost => Some(old_url.clone()),
                    _ => None,
                });
        let load = |url: Option<&ServoUrl>| {
            let mut load_data = load_data.clone();
            if let Some(url) = url {
                load_data.url = url.clone();
            }
            load_data
        };

        let mut current = NeedsToReload::Yes(pipeline_id, load(first_url.as_ref()));
        let mut at_present = current.clone();
        let present = self.past.len();
        // The future is stored with the next entry last.
        let in_order = self.past.iter_mut().chain(self.future.iter_mut().rev());
        for (place, diff) in in_order.enumerate() {
            match diff {
                SessionHistoryDiff::BrowsingContext {
                    old_reloader,
                    new_reloader,
                    ..
                } => {
                    if *old_reloader == lost {
                        *old_reloader = current.clone();
                    }
                    if *new_reloader == lost {
                        *new_reloader = current.clone();
                    }
                },
                SessionHistoryDiff::Pipeline {
                    pipeline_reloader,
                    new_url,
                    ..
                } |
                SessionHistoryDiff::Hash {
                    pipeline_reloader,
                    new_url,
                    ..
                } if *pipeline_reloader == lost => {
                    let next = NeedsToReload::Yes(new_id(), load(Some(new_url)));
                    *diff = SessionHistoryDiff::BrowsingContext {
                        browsing_context_id,
                        old_reloader: std::mem::replace(&mut current, next.clone()),
                        new_reloader: next,
                    };
                },
                _ => {},
            }
            if place < present {
                at_present = current.clone();
            }
        }
        at_present
    }

    /// Whether an entry holds the document of this pipeline, alive.
    pub fn holds(&self, pipeline_id: PipelineId) -> bool {
        self.past.iter().chain(&self.future).any(|diff| match diff {
            SessionHistoryDiff::BrowsingContext {
                old_reloader,
                new_reloader,
                ..
            } => {
                old_reloader.alive_pipeline_id() == Some(pipeline_id) ||
                    new_reloader.alive_pipeline_id() == Some(pipeline_id)
            },
            SessionHistoryDiff::Pipeline {
                pipeline_reloader, ..
            } |
            SessionHistoryDiff::Hash {
                pipeline_reloader, ..
            } => pipeline_reloader.alive_pipeline_id() == Some(pipeline_id),
        })
    }

    /// Give the entries of `pipeline_id` that have the state `state` the address `url`.
    pub(crate) fn set_address_of_state(
        &mut self,
        pipeline_id: PipelineId,
        state: HistoryStateId,
        url: &ServoUrl,
    ) {
        for diff in self.past.iter_mut().chain(&mut self.future) {
            if !diff.changes_document(pipeline_id) {
                continue;
            }
            if let SessionHistoryDiff::Pipeline {
                old_history_state_id,
                old_url,
                new_history_state_id,
                new_url,
                ..
            } |
            SessionHistoryDiff::Hash {
                old_history_state_id,
                old_url,
                new_history_state_id,
                new_url,
                ..
            } = diff
            {
                if *old_history_state_id == Some(state) {
                    *old_url = url.clone();
                }
                if *new_history_state_id == Some(state) {
                    *new_url = url.clone();
                }
            }
        }
    }

    /// The document of `pipeline_id` replaced the state of the entry it is on. That entry is
    /// `behind` entries after the one the history is on.
    pub fn replace_history_state(
        &mut self,
        pipeline_id: PipelineId,
        history_state_id: Option<HistoryStateId>,
        url: ServoUrl,
        behind: usize,
    ) {
        let position = self.past.len() + behind.min(self.future.len());
        // All diffs, oldest first: the next future one is the last of its list.
        let mut diffs: Vec<_> = self
            .past
            .iter_mut()
            .chain(self.future.iter_mut().rev())
            .collect();
        let (before, after) = diffs.split_at_mut(position);

        // The last diff of this document before the entry leads to it, and the first one after
        // it leads from it.
        if let Some(
            SessionHistoryDiff::Pipeline {
                new_history_state_id,
                new_url,
                ..
            } |
            SessionHistoryDiff::Hash {
                new_history_state_id,
                new_url,
                ..
            },
        ) = before
            .iter_mut()
            .rev()
            .find(|diff| diff.changes_document(pipeline_id))
            .map(|diff| &mut **diff)
        {
            *new_history_state_id = history_state_id;
            *new_url = url.clone();
        }

        if let Some(
            SessionHistoryDiff::Pipeline {
                old_history_state_id,
                old_url,
                ..
            } |
            SessionHistoryDiff::Hash {
                old_history_state_id,
                old_url,
                ..
            },
        ) = after
            .iter_mut()
            .find(|diff| diff.changes_document(pipeline_id))
            .map(|diff| &mut **diff)
        {
            *old_history_state_id = history_state_id;
            *old_url = url;
        }
    }

    /// What is left of `distance` once the entries of `context_id` are gone. A distance below
    /// zero counts the future entries next to the current one, one above zero the past entries.
    pub fn distance_without(&self, distance: isize, context_id: BrowsingContextId) -> isize {
        let way = if distance < 0 {
            &self.future
        } else {
            &self.past
        };
        let gone = way
            .iter()
            .rev()
            .take(distance.unsigned_abs())
            .filter(|diff| {
                matches!(diff, SessionHistoryDiff::BrowsingContext { browsing_context_id, .. }
                    if *browsing_context_id == context_id)
            })
            .count();
        distance - distance.signum() * gone as isize
    }

    pub fn remove_entries_for_browsing_context(&mut self, context_id: BrowsingContextId) {
        debug!("{}: Removing entries for browsing context", context_id);
        self.past.retain(|diff| match diff {
            SessionHistoryDiff::BrowsingContext {
                browsing_context_id,
                ..
            } => *browsing_context_id != context_id,
            _ => true,
        });
        self.future.retain(|diff| match diff {
            SessionHistoryDiff::BrowsingContext {
                browsing_context_id,
                ..
            } => *browsing_context_id != context_id,
            _ => true,
        });
    }
}

/// Represents a pending change in a session history, that will be applied
/// once the new pipeline has loaded and completed initial layout / paint.
#[derive(Debug)]
pub struct SessionHistoryChange {
    /// The browsing context to change.
    pub browsing_context_id: BrowsingContextId,

    /// The top-level browsing context ancestor.
    pub webview_id: WebViewId,

    /// The pipeline for the document being loaded.
    pub new_pipeline_id: PipelineId,

    /// The old pipeline that the new pipeline should replace.
    pub replace: Option<NeedsToReload>,

    /// Holds data for not-yet constructed browsing contexts that are not
    /// easily available when they need to be constructed.
    pub new_browsing_context_info: Option<NewBrowsingContextInfo>,

    /// The size and hidpi scale factor of the viewport for the browsing context.
    pub viewport_details: ViewportDetails,

    /// How many entries the history is from the one of the documents that are shown: below
    /// zero after going back, above after going forward. Zero unless this change loads a document
    /// again for a traversal.
    pub history_distance: isize,

    /// Who asked for this change, which says what may replace it while it is pending.
    pub asked_by: LoadAskedBy,

    /// The new document is the crash page for a page that is gone. Stop and Reload do not end
    /// it: there is no page to stay on.
    pub in_place_of_lost_page: bool,

    /// Set if the person sent the tab to another site: the pages that the tab had a hold on, and
    /// those with a hold on it, lose it when the new page is there.
    pub(crate) cuts_ties: Option<TiesCut>,
}

/// See [`SessionHistoryChange::cuts_ties`].
#[derive(Debug)]
pub(crate) struct TiesCut {
    /// The browsing context group that the new page was made in. The tab moves to it if it has
    /// ties when the page is there.
    pub(crate) group: Rc<RefCell<BrowsingContextGroup>>,
}

/// Who asks for a load.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoadAskedBy {
    /// The person, through the embedder: an address, or Reload.
    Person,
    /// A page, by any of its ways to navigate, with the pipeline that asked if it is known.
    Page(Option<PipelineId>),
    /// A traversal of the history that loads a document again.
    History,
}

impl LoadAskedBy {
    /// Whether a load asked for by `self` may replace a pending one asked for by `pending`. The
    /// person's replaces anything. A page's replaces only what the same page asked for: it could
    /// otherwise cancel what the person asked for.
    pub fn may_replace(self, pending: LoadAskedBy) -> bool {
        match self {
            LoadAskedBy::Person => true,
            LoadAskedBy::Page(asker) => asker.is_some() && pending == LoadAskedBy::Page(asker),
            LoadAskedBy::History => false,
        }
    }
}

/// Represents a pipeline or discarded pipeline in a history entry.
// FIXME: https://github.com/servo/servo/issues/34591
#[expect(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum NeedsToReload {
    /// Represents a pipeline that has not been discarded
    No(PipelineId),
    /// Represents a pipeline that has been discarded and must be reloaded with the given `LoadData`
    /// if ever traversed to.
    Yes(PipelineId, LoadData),
}

impl fmt::Display for NeedsToReload {
    fn fmt(&self, fmt: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            NeedsToReload::No(pipeline_id) => write!(fmt, "Alive({})", pipeline_id),
            NeedsToReload::Yes(pipeline_id, ..) => write!(fmt, "Dead({})", pipeline_id),
        }
    }
}

impl NeedsToReload {
    pub fn alive_pipeline_id(&self) -> Option<PipelineId> {
        match *self {
            NeedsToReload::No(pipeline_id) => Some(pipeline_id),
            NeedsToReload::Yes(..) => None,
        }
    }
}

// Custom `PartialEq` that only compares the `PipelineId`s of the same variants while ignoring `LoadData`
impl PartialEq for NeedsToReload {
    fn eq(&self, other: &NeedsToReload) -> bool {
        match *self {
            NeedsToReload::No(pipeline_id) => match *other {
                NeedsToReload::No(other_pipeline_id) => pipeline_id == other_pipeline_id,
                _ => false,
            },
            NeedsToReload::Yes(pipeline_id, _) => match *other {
                NeedsToReload::Yes(other_pipeline_id, _) => pipeline_id == other_pipeline_id,
                _ => false,
            },
        }
    }
}

/// Represents a the difference between two adjacent session history entries.
// FIXME: https://github.com/servo/servo/issues/34591
#[expect(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum SessionHistoryDiff {
    /// Represents a diff where the active pipeline of an entry changed.
    BrowsingContext {
        /// The browsing context whose pipeline changed
        browsing_context_id: BrowsingContextId,
        /// The previous pipeline (used when traversing into the past)
        old_reloader: NeedsToReload,
        /// The next pipeline (used when traversing into the future)
        new_reloader: NeedsToReload,
    },
    /// Represents a diff where the active state of a pipeline changed.
    Pipeline {
        /// The pipeline whose history state changed.
        pipeline_reloader: NeedsToReload,
        /// The old history state id.
        old_history_state_id: Option<HistoryStateId>,
        /// The old url
        old_url: ServoUrl,
        /// Names the old entry for the document.
        old_entry_key: Option<HistoryEntryKey>,
        /// The new history state id. None after a fragment navigation that replaced the entry.
        new_history_state_id: Option<HistoryStateId>,
        /// The new url
        new_url: ServoUrl,
        /// Names the new entry for the document.
        new_entry_key: Option<HistoryEntryKey>,
    },
    /// Represents a navigation to a fragment. The entry it makes has no state until
    /// `replaceState` gives it one.
    Hash {
        pipeline_reloader: NeedsToReload,
        old_history_state_id: Option<HistoryStateId>,
        old_url: ServoUrl,
        /// Names the old entry for the document.
        old_entry_key: Option<HistoryEntryKey>,
        new_history_state_id: Option<HistoryStateId>,
        new_url: ServoUrl,
        /// Names the new entry for the document.
        new_entry_key: Option<HistoryEntryKey>,
    },
}

impl SessionHistoryDiff {
    /// Returns the old pipeline id if that pipeline is still alive, otherwise returns `None`
    pub fn alive_old_pipeline(&self) -> Option<PipelineId> {
        match *self {
            SessionHistoryDiff::BrowsingContext {
                ref old_reloader, ..
            } => match *old_reloader {
                NeedsToReload::No(pipeline_id) => Some(pipeline_id),
                NeedsToReload::Yes(..) => None,
            },
            _ => None,
        }
    }

    /// Returns the new pipeline id if that pipeline is still alive, otherwise returns `None`
    pub fn alive_new_pipeline(&self) -> Option<PipelineId> {
        match *self {
            SessionHistoryDiff::BrowsingContext {
                ref new_reloader, ..
            } => match *new_reloader {
                NeedsToReload::No(pipeline_id) => Some(pipeline_id),
                NeedsToReload::Yes(..) => None,
            },
            _ => None,
        }
    }

    /// The names of the old and of the new entry, if this is a change within the document of
    /// `pipeline_id`, discarded or not.
    fn entry_keys(&self, pipeline_id: PipelineId) -> Option<[Option<HistoryEntryKey>; 2]> {
        match self {
            SessionHistoryDiff::Pipeline {
                pipeline_reloader,
                old_entry_key,
                new_entry_key,
                ..
            } |
            SessionHistoryDiff::Hash {
                pipeline_reloader,
                old_entry_key,
                new_entry_key,
                ..
            } if match pipeline_reloader {
                NeedsToReload::No(id) | NeedsToReload::Yes(id, _) => *id == pipeline_id,
            } =>
            {
                Some([*old_entry_key, *new_entry_key])
            },
            _ => None,
        }
    }

    /// Whether this is a change within the document of `pipeline_id`, which is alive.
    fn changes_document(&self, pipeline_id: PipelineId) -> bool {
        match self {
            SessionHistoryDiff::Pipeline {
                pipeline_reloader, ..
            } |
            SessionHistoryDiff::Hash {
                pipeline_reloader, ..
            } => pipeline_reloader.alive_pipeline_id() == Some(pipeline_id),
            SessionHistoryDiff::BrowsingContext { .. } => false,
        }
    }

    /// The address and the history state of the old and of the new entry, if this is a change
    /// within the document `reloader`.
    fn ends_in(
        &self,
        reloader: &NeedsToReload,
    ) -> Option<[(&ServoUrl, Option<HistoryStateId>); 2]> {
        match self {
            SessionHistoryDiff::Pipeline {
                pipeline_reloader,
                old_history_state_id,
                old_url,
                new_history_state_id,
                new_url,
                ..
            } |
            SessionHistoryDiff::Hash {
                pipeline_reloader,
                old_history_state_id,
                old_url,
                new_history_state_id,
                new_url,
                ..
            } if pipeline_reloader == reloader => Some([
                (old_url, *old_history_state_id),
                (new_url, *new_history_state_id),
            ]),
            _ => None,
        }
    }

    /// Start this difference where the ones of `before`, oldest first, left the same frame or
    /// the same document. A traversal that has not arrived may have moved it elsewhere.
    fn follow(&mut self, before: &[SessionHistoryDiff]) {
        match self {
            SessionHistoryDiff::BrowsingContext {
                browsing_context_id,
                old_reloader,
                ..
            } => {
                for diff in before {
                    if let SessionHistoryDiff::BrowsingContext {
                        browsing_context_id: id,
                        new_reloader,
                        ..
                    } = diff &&
                        id == browsing_context_id
                    {
                        *old_reloader = new_reloader.clone();
                    }
                }
            },
            SessionHistoryDiff::Pipeline {
                pipeline_reloader,
                old_history_state_id,
                old_url,
                old_entry_key,
                ..
            } |
            SessionHistoryDiff::Hash {
                pipeline_reloader,
                old_history_state_id,
                old_url,
                old_entry_key,
                ..
            } => {
                for diff in before {
                    match diff {
                        SessionHistoryDiff::Pipeline {
                            pipeline_reloader: reloader,
                            new_history_state_id,
                            new_url,
                            new_entry_key,
                            ..
                        } |
                        SessionHistoryDiff::Hash {
                            pipeline_reloader: reloader,
                            new_history_state_id,
                            new_url,
                            new_entry_key,
                            ..
                        } if reloader == pipeline_reloader => {
                            *old_history_state_id = *new_history_state_id;
                            *old_url = new_url.clone();
                            *old_entry_key = *new_entry_key;
                        },
                        _ => {},
                    }
                }
            },
        }
    }

    /// Replaces all occurances of the replaced pipeline with a new pipeline
    pub fn replace_reloader(
        &mut self,
        replaced_reloader: &NeedsToReload,
        reloader: &NeedsToReload,
    ) {
        match *self {
            SessionHistoryDiff::BrowsingContext {
                ref mut old_reloader,
                ref mut new_reloader,
                ..
            } => {
                if *old_reloader == *replaced_reloader {
                    *old_reloader = reloader.clone();
                }
                if *new_reloader == *replaced_reloader {
                    *new_reloader = reloader.clone();
                }
            },
            SessionHistoryDiff::Pipeline {
                ref mut pipeline_reloader,
                ..
            } => {
                if *pipeline_reloader == *replaced_reloader {
                    *pipeline_reloader = reloader.clone();
                }
            },
            SessionHistoryDiff::Hash {
                ref mut pipeline_reloader,
                ..
            } => {
                if *pipeline_reloader == *replaced_reloader {
                    *pipeline_reloader = reloader.clone();
                }
            },
        }
    }
}

/// The address of the entry that a document leaves for `new_url`. `told` is the one that is
/// known here, `said` the one that the document's process names. `document.open()` gives a
/// blank document another address and says nothing of it: only then, where `told` cannot be
/// rewritten to `new_url` and `said` can, it is `said`.
pub(crate) fn address_before(told: ServoUrl, said: ServoUrl, new_url: &ServoUrl) -> ServoUrl {
    if !told.can_be_rewritten_to(new_url) && said.can_be_rewritten_to(new_url) {
        said
    } else {
        told
    }
}

#[cfg(test)]
mod tests {
    use servo_base::id::{Index, PipelineNamespace, PipelineNamespaceId, TEST_PIPELINE_ID};

    use super::*;

    fn frame(index: u32) -> BrowsingContextId {
        BrowsingContextId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(index).expect("an index"),
        }
    }

    #[test]
    fn the_names_of_a_pages_entries_come_in_their_order() {
        let url = ServoUrl::parse("https://example.org/").unwrap();
        let id = |index| PipelineId {
            namespace_id: PipelineNamespaceId(2),
            index: Index::new(index).expect("an index"),
        };
        PipelineNamespace::install(PipelineNamespaceId(4));
        let keys = [
            HistoryEntryKey::new(),
            HistoryEntryKey::new(),
            HistoryEntryKey::new(),
        ];
        let added = |old: usize, new: usize| SessionHistoryDiff::Hash {
            old_entry_key: Some(keys[old]),
            new_entry_key: Some(keys[new]),
            pipeline_reloader: NeedsToReload::No(id(1)),
            old_history_state_id: None,
            old_url: url.clone(),
            new_history_state_id: None,
            new_url: url.clone(),
        };
        // The history is at the second of three entries.
        let history = JointSessionHistory {
            past: vec![added(0, 1)],
            future: vec![added(1, 2)],
        };
        assert_eq!(history.entry_keys_in_order(id(1)), keys.map(Some));
        assert!(history.entry_keys_in_order(id(2)).is_empty());
    }

    /// The entries of a lost document load it again, each at its own address, and the one the
    /// history is at is given back.
    #[test]
    fn test_split_lost_document() {
        let url = |name: &str| ServoUrl::parse(&format!("https://example.org/{name}")).unwrap();
        let id = |index| PipelineId {
            namespace_id: PipelineNamespaceId(2),
            index: Index::new(index).expect("an index"),
        };
        let lost = NeedsToReload::No(id(1));
        let pushed = |old: &str, new: &str| SessionHistoryDiff::Pipeline {
            old_entry_key: None,
            new_entry_key: None,
            pipeline_reloader: lost.clone(),
            old_history_state_id: None,
            old_url: url(old),
            new_history_state_id: Some(HistoryStateId::new()),
            new_url: url(new),
        };
        PipelineNamespace::install(PipelineNamespaceId(3));
        // a, b and c are one document; the history is at b.
        let mut history = JointSessionHistory {
            past: vec![
                SessionHistoryDiff::BrowsingContext {
                    browsing_context_id: frame(1),
                    old_reloader: NeedsToReload::No(id(9)),
                    new_reloader: lost.clone(),
                },
                pushed("a", "b"),
            ],
            future: vec![
                SessionHistoryDiff::BrowsingContext {
                    browsing_context_id: frame(1),
                    old_reloader: lost.clone(),
                    new_reloader: NeedsToReload::No(id(8)),
                },
                SessionHistoryDiff::Hash {
                    old_entry_key: None,
                    new_entry_key: None,
                    pipeline_reloader: lost.clone(),
                    old_history_state_id: None,
                    old_url: url("b"),
                    new_history_state_id: None,
                    new_url: url("c"),
                },
            ],
        };
        let mut next = 1;
        let present = history.split_lost_document(
            frame(1),
            id(1),
            LoadData::new_for_new_unrelated_webview(url("b")),
            || {
                next += 1;
                id(next)
            },
        );

        let loads = |reloader: &NeedsToReload| match reloader {
            NeedsToReload::No(pipeline_id) => (*pipeline_id, None),
            NeedsToReload::Yes(pipeline_id, load_data) => {
                (*pipeline_id, Some(load_data.url.clone()))
            },
        };
        let entries: Vec<_> = history
            .past
            .iter()
            .chain(history.future.iter().rev())
            .map(|diff| match diff {
                SessionHistoryDiff::BrowsingContext {
                    old_reloader,
                    new_reloader,
                    ..
                } => (loads(old_reloader), loads(new_reloader)),
                diff => panic!("an entry that loads nothing: {diff:?}"),
            })
            .collect();
        let a = (id(1), Some(url("a")));
        let b = (id(2), Some(url("b")));
        let c = (id(3), Some(url("c")));
        assert_eq!(
            entries,
            vec![
                ((id(9), None), a.clone()),
                (a, b.clone()),
                (b.clone(), c.clone()),
                (c, (id(8), None)),
            ]
        );
        assert_eq!(loads(&present), b);
    }

    fn entry_of(index: u32) -> SessionHistoryDiff {
        SessionHistoryDiff::BrowsingContext {
            browsing_context_id: frame(index),
            old_reloader: NeedsToReload::No(TEST_PIPELINE_ID),
            new_reloader: NeedsToReload::No(TEST_PIPELINE_ID),
        }
    }

    fn state(index: u32) -> HistoryStateId {
        HistoryStateId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(index).expect("an index"),
        }
    }

    fn address(path: &str) -> ServoUrl {
        ServoUrl::parse(&format!("https://example.org/{path}")).expect("an address")
    }

    fn pushed(old: u32, new: u32) -> SessionHistoryDiff {
        SessionHistoryDiff::Pipeline {
            old_entry_key: None,
            new_entry_key: None,
            pipeline_reloader: NeedsToReload::No(TEST_PIPELINE_ID),
            old_history_state_id: Some(state(old)),
            old_url: address(&old.to_string()),
            new_history_state_id: Some(state(new)),
            new_url: address(&new.to_string()),
        }
    }

    fn fragment(old: &str, new: &str) -> SessionHistoryDiff {
        SessionHistoryDiff::Hash {
            old_entry_key: None,
            new_entry_key: None,
            pipeline_reloader: NeedsToReload::No(TEST_PIPELINE_ID),
            old_history_state_id: None,
            old_url: address(old),
            new_history_state_id: None,
            new_url: address(new),
        }
    }

    /// The old and the new end of a diff: the path of the address, and the index of the state.
    fn ends(diff: &SessionHistoryDiff) -> [(&str, Option<u32>); 2] {
        match diff {
            SessionHistoryDiff::Pipeline {
                old_history_state_id,
                old_url,
                new_history_state_id,
                new_url,
                ..
            } |
            SessionHistoryDiff::Hash {
                old_history_state_id,
                old_url,
                new_history_state_id,
                new_url,
                ..
            } => [
                (
                    old_url.path(),
                    old_history_state_id.map(|id| id.index.0.get()),
                ),
                (
                    new_url.path(),
                    new_history_state_id.map(|id| id.index.0.get()),
                ),
            ],
            SessionHistoryDiff::BrowsingContext { .. } => unreachable!(),
        }
    }

    /// The entry of a discarded page follows the place of the history among its entries.
    #[test]
    fn test_entry_of_a_discarded_page() {
        let left = NeedsToReload::Yes(
            TEST_PIPELINE_ID,
            LoadData::new_for_new_unrelated_webview(address("3")),
        );
        let entry = |old, new| {
            let mut diff = pushed(old, new);
            diff.replace_reloader(&NeedsToReload::No(TEST_PIPELINE_ID), &left);
            diff
        };
        let mut history = JointSessionHistory {
            past: Vec::new(),
            future: vec![entry(2, 3), entry(1, 2)],
        };
        let at = |history: &JointSessionHistory| {
            history
                .entry_of_discarded(TEST_PIPELINE_ID)
                .map(|(url, state)| (url.clone(), state))
        };
        for (path, index) in [("1", 1), ("2", 2), ("3", 3)] {
            assert_eq!(at(&history), Some((address(path), Some(state(index)))));
            history.past.extend(history.future.pop());
        }
        assert_eq!(
            at(&JointSessionHistory {
                past: vec![entry_of(1)],
                future: vec![pushed(1, 2)],
            }),
            None
        );
    }

    #[test]
    fn test_address_before_is_the_known_one_unless_the_document_left_it() {
        let url = |address: &str| ServoUrl::parse(address).unwrap();
        let new = url("https://site.example/pushed");
        let before = |told, said| super::address_before(url(told), url(said), &new);
        let page = "https://site.example/page?q";
        assert_eq!(before("https://site.example/a", page).path(), "/a");
        assert_eq!(before("about:blank", page), url(page));
        assert_eq!(
            before("about:blank", "https://other.example/page"),
            url("about:blank")
        );
    }

    /// The entry shown is between `past` and `future`, whose last diffs are the ones next to it.
    #[test]
    fn test_replace_history_state_changes_the_entry_shown() {
        // On entry 3 of 1 to 5. The future entries are listed from the farthest.
        let mut history = JointSessionHistory {
            past: vec![pushed(1, 2), pushed(2, 3), entry_of(2)],
            future: vec![pushed(4, 5), pushed(3, 4), entry_of(2)],
        };
        history.replace_history_state(TEST_PIPELINE_ID, Some(state(9)), address("9"), 0);
        assert_eq!(ends(&history.past[0]), [("/1", Some(1)), ("/2", Some(2))]);
        assert_eq!(ends(&history.past[1]), [("/2", Some(2)), ("/9", Some(9))]);
        assert_eq!(ends(&history.future[1]), [("/9", Some(9)), ("/4", Some(4))]);
        assert_eq!(ends(&history.future[0]), [("/4", Some(4)), ("/5", Some(5))]);
    }

    /// The entry of a fragment is the one changed, not the pushed one before or after it.
    #[test]
    fn test_replace_history_state_on_the_entry_of_a_fragment() {
        let mut history = JointSessionHistory {
            past: vec![pushed(1, 2), fragment("2", "a")],
            future: vec![pushed(3, 4), fragment("a", "b")],
        };
        history.replace_history_state(TEST_PIPELINE_ID, Some(state(9)), address("9"), 0);
        assert_eq!(ends(&history.past[0]), [("/1", Some(1)), ("/2", Some(2))]);
        assert_eq!(ends(&history.past[1]), [("/2", None), ("/9", Some(9))]);
        assert_eq!(ends(&history.future[1]), [("/9", Some(9)), ("/b", None)]);
        assert_eq!(ends(&history.future[0]), [("/3", Some(3)), ("/4", Some(4))]);
    }

    /// A document that history loaded again calls the entry it is loaded at `None`, and no other
    /// one so. An entry added while the history is behind follows the name too.
    #[test]
    fn test_entries_of_a_document_loaded_again_are_named_for_it() {
        let named = |old, new, old_key, new_key| {
            let mut diff = pushed(old, new);
            if let SessionHistoryDiff::Pipeline {
                old_entry_key,
                new_entry_key,
                ..
            } = &mut diff
            {
                *old_entry_key = old_key;
                *new_entry_key = new_key;
            }
            diff
        };
        let (second, third) = (HistoryEntryKey::new(), HistoryEntryKey::new());
        // The history is on entry 2 of 1 to 3, and the document before called entry 1 `None`.
        let mut history = JointSessionHistory {
            past: vec![named(1, 2, None, Some(second))],
            future: vec![named(2, 3, Some(second), Some(third))],
        };
        history.name_entries_of_new_document(TEST_PIPELINE_ID);
        let keys = |diff: &SessionHistoryDiff| diff.entry_keys(TEST_PIPELINE_ID).expect("keys");
        let [first, current] = keys(&history.past[0]);
        assert!(first.is_some() && first != Some(second));
        assert_eq!(current, None);
        assert_eq!(keys(&history.future[0]), [None, Some(third)]);

        history.past.clear();
        history.future = vec![named(1, 2, None, Some(third))];
        history.push_diff_ahead(named(9, 4, None, Some(second)), 1);
        assert_eq!(keys(&history.future[0]), [Some(third), Some(second)]);
    }

    /// While the history loads an earlier entry, the one shown is after the one it is on.
    #[test]
    fn test_replace_history_state_while_the_history_is_behind() {
        // The history is on entry 1 and the document on entry 3 of 1 to 4.
        let mut history = JointSessionHistory {
            past: vec![],
            future: vec![pushed(3, 4), pushed(2, 3), pushed(1, 2)],
        };
        history.replace_history_state(TEST_PIPELINE_ID, Some(state(9)), address("9"), 2);
        assert_eq!(ends(&history.future[2]), [("/1", Some(1)), ("/2", Some(2))]);
        assert_eq!(ends(&history.future[1]), [("/2", Some(2)), ("/9", Some(9))]);
        assert_eq!(ends(&history.future[0]), [("/9", Some(9)), ("/4", Some(4))]);
    }

    /// An entry added while the history is behind starts with the state of the fragment's entry.
    #[test]
    fn test_push_diff_ahead_follows_the_state_of_a_fragment_entry() {
        let mut history = JointSessionHistory {
            past: Vec::new(),
            future: vec![fragment("1", "a")],
        };
        if let SessionHistoryDiff::Hash {
            new_history_state_id,
            ..
        } = &mut history.future[0]
        {
            *new_history_state_id = Some(state(7));
        }
        history.push_diff_ahead(pushed(1, 2), 1);
        assert_eq!(ends(&history.future[0]), [("/a", Some(7)), ("/2", Some(2))]);
    }

    /// Only the entries between the current place and the documents that are shown count, on
    /// the side that the distance points to.
    #[test]
    fn test_distance_without_the_entries_of_a_frame() {
        let history = JointSessionHistory {
            past: vec![entry_of(2), entry_of(1), entry_of(2)],
            future: vec![entry_of(1), entry_of(1), entry_of(2)],
        };
        assert_eq!(history.distance_without(0, frame(2)), 0);
        // Back: the future entries next to the current one are the last of the list.
        assert_eq!(history.distance_without(-1, frame(2)), 0);
        assert_eq!(history.distance_without(-2, frame(2)), -1);
        assert_eq!(history.distance_without(-3, frame(1)), -1);
        // Forward: the same of the past entries.
        assert_eq!(history.distance_without(2, frame(2)), 1);
        assert_eq!(history.distance_without(3, frame(1)), 2);
    }
}
