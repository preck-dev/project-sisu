// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The questions for a page as a PDF that are not answered, and the page that was asked. Each is
//! answered once: by that page, or by the constellation when the page is gone.

use embedder_traits::PdfRequestId;
use rustc_hash::FxHashMap;
use servo_base::id::PipelineId;

pub(crate) struct PendingPdfs<Page = PipelineId>(FxHashMap<PdfRequestId, Page>);

impl<Page> Default for PendingPdfs<Page> {
    fn default() -> Self {
        Self(Default::default())
    }
}

impl<Page: Copy + PartialEq> PendingPdfs<Page> {
    /// `page` was sent the question `request`.
    pub(crate) fn ask(&mut self, request: PdfRequestId, page: Page) {
        self.0.insert(request, page);
    }

    /// The page that has still to answer `request`.
    pub(crate) fn asked(&self, request: PdfRequestId) -> Option<Page> {
        self.0.get(&request).copied()
    }

    /// `source` answers `request`. Whether the answer counts: only that of the page that was
    /// asked, and only the first.
    pub(crate) fn answered_by(&mut self, request: PdfRequestId, source: Page) -> bool {
        let counts = self.asked(request) == Some(source);
        if counts {
            self.0.remove(&request);
        }
        counts
    }

    /// `page` is gone. The questions that it has not answered, which are then no longer pending.
    pub(crate) fn page_gone(&mut self, page: Page) -> Vec<PdfRequestId> {
        self.0
            .extract_if(|_, asked| *asked == page)
            .map(|(request, _)| request)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked_of_two_pages() -> PendingPdfs<u8> {
        let mut pending = PendingPdfs::default();
        pending.ask(PdfRequestId(1), 1);
        pending.ask(PdfRequestId(2), 1);
        pending.ask(PdfRequestId(3), 2);
        pending
    }

    #[test]
    fn the_first_answer_of_the_page_that_was_asked_counts_and_no_second() {
        let mut pending = asked_of_two_pages();
        assert!(pending.answered_by(PdfRequestId(1), 1));
        assert!(!pending.answered_by(PdfRequestId(1), 1));
        assert_eq!(pending.asked(PdfRequestId(1)), None);
        assert_eq!(pending.asked(PdfRequestId(2)), Some(1));
    }

    #[test]
    fn another_pages_answer_does_not_count() {
        let mut pending = asked_of_two_pages();
        assert!(!pending.answered_by(PdfRequestId(1), 2));
        assert!(!pending.answered_by(PdfRequestId(4), 1));
        assert!(pending.answered_by(PdfRequestId(1), 1));
    }

    #[test]
    fn the_questions_of_a_page_that_is_gone_come_back_once() {
        let mut pending = asked_of_two_pages();
        let mut unanswered = pending.page_gone(1);
        unanswered.sort_by_key(|request| request.0);
        assert_eq!(unanswered, [PdfRequestId(1), PdfRequestId(2)]);
        assert_eq!(pending.page_gone(1), []);
        assert!(!pending.answered_by(PdfRequestId(1), 1));
        assert!(pending.answered_by(PdfRequestId(3), 2));
    }
}
