// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The first process's side of [`crate::WebView::save_as_pdf`] (`docs/design/printing.md`).

use embedder_traits::{PaperSize, PdfError, PdfRequestId};
use rustc_hash::FxHashMap;
use servo_base::id::WebViewId;
use servo_constellation_traits::EmbedderToConstellationMessage;

use crate::proxies::ConstellationProxy;

type Callback = Box<dyn FnOnce(Result<Vec<u8>, PdfError>)>;

pub(crate) struct PdfSaver {
    current_id: PdfRequestId,
    constellation_proxy: ConstellationProxy,
    pending: FxHashMap<PdfRequestId, Callback>,
}

impl PdfSaver {
    pub(crate) fn new(constellation_proxy: ConstellationProxy) -> Self {
        Self {
            current_id: PdfRequestId(0),
            constellation_proxy,
            pending: Default::default(),
        }
    }

    pub(crate) fn save(&mut self, webview_id: WebViewId, paper: PaperSize, callback: Callback) {
        self.current_id.0 += 1;
        self.pending.insert(self.current_id, callback);
        self.constellation_proxy
            .send(EmbedderToConstellationMessage::SaveAsPdf(
                webview_id,
                self.current_id,
                paper,
            ));
    }

    /// What waits for the answer to `request`.
    pub(crate) fn take(&mut self, request: PdfRequestId) -> Option<Callback> {
        self.pending.remove(&request)
    }
}

/// The bytes are a stranger's: a process that a page has taken over sends what it likes. They are
/// copied out of the memory that it can still write to, then looked at, and no further than the
/// beginning.
pub(crate) fn the_pdf_of(bytes: &[u8]) -> Result<Vec<u8>, PdfError> {
    let mut copy = room_for(bytes.len())?;
    copy.extend_from_slice(bytes);
    if !copy.starts_with(b"%PDF-") {
        return Err(PdfError::NotAPdf);
    }
    Ok(copy)
}

/// A buffer for `length` bytes. The stranger chooses the length, and an allocation that fails
/// by itself would end this process.
fn room_for(length: usize) -> Result<Vec<u8>, PdfError> {
    let mut room = Vec::new();
    room.try_reserve_exact(length)
        .map_err(|_| PdfError::Failed)?;
    Ok(room)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_begins_as_a_pdf_is_given_on() {
        assert_eq!(the_pdf_of(b"%PDF-1.7\n"), Ok(b"%PDF-1.7\n".to_vec()));
        assert_eq!(the_pdf_of(b"<html>"), Err(PdfError::NotAPdf));
        assert_eq!(the_pdf_of(b" %PDF-1.7"), Err(PdfError::NotAPdf));
        assert_eq!(the_pdf_of(b""), Err(PdfError::NotAPdf));
    }

    #[test]
    fn without_the_memory_for_the_copy_the_answer_is_that_it_failed() {
        assert_eq!(room_for(usize::MAX), Err(PdfError::Failed));
        assert!(room_for(8).is_ok_and(|room| room.capacity() >= 8));
    }
}
