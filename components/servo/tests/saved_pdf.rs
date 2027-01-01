// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `WebView::save_as_pdf` in one process (`multiprocess/saved_pdf.rs` has it in several).

use std::cell::RefCell;
use std::rc::Rc;

use servo::{LoadStatus, PaperSize, PdfError, WebView, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};

type Answer = Rc<RefCell<Option<Result<Vec<u8>, PdfError>>>>;

fn ask(webview: &WebView, paper: PaperSize) -> Answer {
    let answer = Answer::default();
    let kept = answer.clone();
    webview.save_as_pdf(paper, move |result| {
        assert!(
            kept.borrow_mut().replace(result).is_none(),
            "answered twice"
        );
    });
    answer
}

#[test]
fn test_a_page_is_saved_as_a_pdf_of_one_sheet_with_its_title() {
    let servo_test = ServoTest::new();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(
            Url::parse("data:text/html,<html lang=de><title>Saved page</title><p>Text</p>")
                .expect("The URL of the page should be valid"),
        )
        .build();
    let loading = webview.clone();
    servo_test.spin(move || loading.load_status() != LoadStatus::Complete);

    // Three at once: each gets its own answer.
    let a4 = ask(&webview, PaperSize::A4);
    let letter = ask(&webview, PaperSize::LETTER);
    let no_paper = ask(
        &webview,
        PaperSize {
            width: 0.,
            height: 100.,
        },
    );
    let waiting = [a4.clone(), letter.clone(), no_paper.clone()];
    servo_test.spin(move || waiting.iter().any(|answer| answer.borrow().is_none()));

    for (answer, media_box) in [
        (a4, "/MediaBox [0 0 595.276 841.89]"),
        (letter, "/MediaBox [0 0 612 792]"),
    ] {
        let pdf = answer.take().expect("an answer").expect("a PDF");
        assert!(pdf.starts_with(b"%PDF-"));
        let pdf = String::from_utf8_lossy(&pdf);
        assert!(pdf.contains(media_box), "{pdf}");
        assert!(pdf.contains("/Count 1"), "{pdf}");
        assert!(pdf.contains("(Saved page)"), "{pdf}");
        assert!(pdf.contains("/Lang (de)"), "{pdf}");
        assert!(!pdf.contains("data:text"), "{pdf}");
    }
    assert_eq!(no_paper.take(), Some(Err(PdfError::PaperSize)));
}
