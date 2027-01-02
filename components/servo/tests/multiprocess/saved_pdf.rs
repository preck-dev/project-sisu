// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `WebView::save_as_pdf` when the page is in a content process (issue #2724).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use servo::{PaperSize, PdfError, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, content_processes, kill, page, spin_for_at_most, wait_for_title,
};

tests![test_a_page_of_a_content_process_is_saved_as_a_pdf];

type Answer = Rc<RefCell<Option<Result<Vec<u8>, PdfError>>>>;

fn ask(webview: &WebView) -> Answer {
    let answer = Answer::default();
    let kept = answer.clone();
    webview.save_as_pdf(PaperSize::A4, move |result| {
        *kept.borrow_mut() = Some(result)
    });
    answer
}

fn test_a_page_of_a_content_process_is_saved_as_a_pdf() {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(page("saved"))
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    assert!(wait_for_title(&servo_test, &tab, "saved"));
    let process = *content_processes(&list)
        .last()
        .expect("The tab should have a content process");

    let answer = ask(&tab);
    spin_for_at_most(&servo_test, Duration::from_secs(10), || {
        answer.borrow().is_none()
    });
    let pdf = answer.take().expect("an answer").expect("a PDF");
    assert!(pdf.starts_with(b"%PDF-"));
    let pdf = String::from_utf8_lossy(&pdf);
    assert!(pdf.contains("/MediaBox[0 0 595.276 841.89]"), "{pdf}");
    assert!(pdf.contains("(saved)"), "{pdf}");
    // The page's text, in a font that the locked process was sent.
    assert!(pdf.contains("/ToUnicode"), "{pdf}");

    // A question that waits behind a script that never ends is answered when the process ends.
    tab.evaluate_javascript("for (;;) {}", |_| {});
    let answer = ask(&tab);
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    assert_eq!(*answer.borrow(), None);
    kill(process);
    spin_for_at_most(&servo_test, Duration::from_secs(10), || {
        answer.borrow().is_none()
    });
    assert_eq!(answer.take(), Some(Err(PdfError::Failed)));
}
