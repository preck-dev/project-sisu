// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The scroll places and scroll restoration modes of the entries within pages.
//!
//! A document keeps them while it lives. Its copy here outlives it, for the next document of
//! the same page, after a reload or when history loads a left page again (issue #2691).

use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::id::PipelineId;
use servo_constellation_traits::{HistoryEntryKey, KeptEntryScroll};

type Entries = FxHashMap<Option<HistoryEntryKey>, KeptEntryScroll>;

/// What is kept for one web view, by the page that has the entries.
#[derive(Debug, Default)]
pub(crate) struct KeptEntryScrolls {
    pages: FxHashMap<PipelineId, Entries>,
    /// The entry that each page which history let go was on. The history names it only while
    /// it has another entry of that page.
    of_let_go: FxHashMap<PipelineId, Option<HistoryEntryKey>>,
}

impl KeptEntryScrolls {
    /// Keep what `page` says of an entry. A place that it does not say stays.
    pub(crate) fn keep(&mut self, page: PipelineId, mut kept: KeptEntryScroll) {
        let entries = self.pages.entry(page).or_default();
        if let Some(before) = entries.get(&kept.entry_key) {
            kept.place = kept.place.or(before.place);
        }
        entries.insert(kept.entry_key, kept);
    }

    /// `page` went on from the entry `before` to a new one, which has the same mode.
    pub(crate) fn new_entry(
        &mut self,
        page: PipelineId,
        before: Option<HistoryEntryKey>,
        entry_key: Option<HistoryEntryKey>,
    ) {
        if self.is_manual(page, before) {
            self.keep(
                page,
                KeptEntryScroll {
                    entry_key,
                    place: None,
                    manual: true,
                },
            );
        }
    }

    pub(crate) fn is_manual(&self, page: PipelineId, entry_key: Option<HistoryEntryKey>) -> bool {
        self.get(page, entry_key).is_some_and(|kept| kept.manual)
    }

    pub(crate) fn place(
        &self,
        page: PipelineId,
        entry_key: Option<HistoryEntryKey>,
    ) -> Option<(f32, f32)> {
        self.get(page, entry_key)?.place
    }

    fn get(
        &self,
        page: PipelineId,
        entry_key: Option<HistoryEntryKey>,
    ) -> Option<&KeptEntryScroll> {
        self.pages.get(&page)?.get(&entry_key)
    }

    /// `page`, which history lets go, is on `entry_key`.
    pub(crate) fn let_go(&mut self, page: PipelineId, entry_key: Option<HistoryEntryKey>) {
        self.of_let_go.insert(page, entry_key);
    }

    /// The entry that `page` is on, or was on when it was let go. `of_pipeline` is what its
    /// pipeline says, while it has one.
    pub(crate) fn left_on(
        &self,
        page: PipelineId,
        of_pipeline: Option<Option<HistoryEntryKey>>,
    ) -> Option<HistoryEntryKey> {
        of_pipeline.unwrap_or_else(|| self.of_let_go.get(&page).copied().flatten())
    }

    /// The document `new` takes the place of `old`. `names` are those of
    /// `JointSessionHistory::name_entries_of_new_document`: the entry that had the first one is
    /// `None` now, and the one that was `None` has the second. Without names the history has
    /// one entry of the page, `left_on`: that one is `None` now, and the others are cut.
    pub(crate) fn move_to_new_document(
        &mut self,
        old: PipelineId,
        new: PipelineId,
        names: Option<(Option<HistoryEntryKey>, HistoryEntryKey)>,
        left_on: Option<HistoryEntryKey>,
    ) {
        self.of_let_go.remove(&old);
        let Some(entries) = self.pages.remove(&old) else {
            return;
        };
        // What the new document has said already is newer.
        let of_new = self.pages.entry(new).or_default();
        for (_, mut kept) in entries {
            match names {
                Some((current, _)) if kept.entry_key == current => kept.entry_key = None,
                Some((_, first)) if kept.entry_key.is_none() => kept.entry_key = Some(first),
                Some(_) => {},
                None if kept.entry_key == left_on => kept.entry_key = None,
                None => continue,
            }
            let newer = of_new.entry(kept.entry_key).or_insert(kept);
            newer.place = newer.place.or(kept.place);
        }
    }

    /// `page` is lost, and each of its entries is a document of its own from now on, which is
    /// on that entry as `None`. `entries` has the new document of each and the name that the
    /// lost page had for it. One of them has the id of the lost page.
    pub(crate) fn split_lost_page(
        &mut self,
        page: PipelineId,
        entries: impl IntoIterator<Item = (PipelineId, Option<HistoryEntryKey>)>,
    ) {
        let Some(of_page) = self.pages.remove(&page) else {
            return;
        };
        for (new_page, entry_key) in entries {
            if let Some(&(mut kept)) = of_page.get(&entry_key) {
                kept.entry_key = None;
                self.pages.entry(new_page).or_default().insert(None, kept);
            }
        }
    }

    /// What is kept of the entries of `page` that its new document is not on.
    pub(crate) fn of_other_entries(&self, page: PipelineId) -> Vec<KeptEntryScroll> {
        self.pages.get(&page).map_or_else(Vec::new, |entries| {
            entries
                .values()
                .filter(|kept| kept.entry_key.is_some())
                .copied()
                .collect()
        })
    }

    /// Keep what can still be led to: `named` gives the names of the entries of a page that is
    /// there, or that history can load again, and `None` for any other.
    pub(crate) fn retain(
        &mut self,
        named: impl Fn(PipelineId) -> Option<FxHashSet<HistoryEntryKey>>,
    ) {
        self.of_let_go.retain(|page, _| named(*page).is_some());
        let of_let_go = &self.of_let_go;
        self.pages.retain(|page, entries| {
            let Some(keys) = named(*page) else {
                return false;
            };
            let left_on = of_let_go.get(page).copied().flatten();
            entries.retain(|entry_key, _| {
                *entry_key == left_on || entry_key.is_none_or(|key| keys.contains(&key))
            });
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use servo_base::id::{Index, PipelineNamespaceId};

    use super::*;

    fn page(index: u32) -> PipelineId {
        PipelineId {
            namespace_id: PipelineNamespaceId(2),
            index: Index::new(index).expect("an index"),
        }
    }

    fn at(entry_key: Option<HistoryEntryKey>, place: f32) -> KeptEntryScroll {
        KeptEntryScroll {
            entry_key,
            place: Some((0., place)),
            manual: false,
        }
    }

    #[test]
    fn a_new_document_gets_the_entries_of_the_page_before_it_and_of_no_other() {
        let (current, other, first) = (
            HistoryEntryKey::new(),
            HistoryEntryKey::new(),
            HistoryEntryKey::new(),
        );
        let mut kept = KeptEntryScrolls::default();
        kept.keep(page(1), at(None, 100.));
        kept.keep(page(1), at(Some(current), 200.));
        kept.keep(page(1), at(Some(other), 300.));
        kept.keep(page(2), at(Some(HistoryEntryKey::new()), 400.));

        kept.move_to_new_document(
            page(1),
            page(3),
            Some((Some(current), first)),
            Some(current),
        );

        assert_eq!(kept.place(page(3), None), Some((0., 200.)));
        assert_eq!(kept.place(page(3), Some(first)), Some((0., 100.)));
        assert_eq!(kept.place(page(3), Some(other)), Some((0., 300.)));
        assert_eq!(kept.of_other_entries(page(3)).len(), 2);
        assert_eq!(kept.of_other_entries(page(2)).len(), 1);
        assert_eq!(kept.place(page(1), None), None);
    }

    /// The history has one entry of the page left: the one it was let go on.
    #[test]
    fn a_new_document_gets_the_entry_a_page_was_let_go_on() {
        let (left_on, cut) = (HistoryEntryKey::new(), HistoryEntryKey::new());
        let mut kept = KeptEntryScrolls::default();
        kept.keep(page(1), at(None, 100.));
        kept.keep(page(1), at(Some(left_on), 200.));
        kept.keep(page(1), at(Some(cut), 300.));
        kept.let_go(page(1), Some(left_on));
        kept.retain(|_| Some(Default::default()));
        assert_eq!(kept.left_on(page(1), None), Some(left_on));

        kept.move_to_new_document(page(1), page(2), None, Some(left_on));

        assert_eq!(kept.place(page(2), None), Some((0., 200.)));
        assert!(kept.of_other_entries(page(2)).is_empty());
        assert_eq!(kept.left_on(page(1), None), None);
    }

    #[test]
    fn what_no_entry_names_is_dropped() {
        let (named, cut) = (HistoryEntryKey::new(), HistoryEntryKey::new());
        let mut kept = KeptEntryScrolls::default();
        kept.keep(page(1), at(Some(named), 100.));
        kept.keep(page(1), at(Some(cut), 200.));
        kept.keep(page(2), at(None, 300.));

        kept.retain(|id| (id == page(1)).then(|| [named].into_iter().collect()));

        assert_eq!(kept.place(page(1), Some(named)), Some((0., 100.)));
        assert_eq!(kept.place(page(1), Some(cut)), None);
        assert_eq!(kept.place(page(2), None), None);
    }
}
