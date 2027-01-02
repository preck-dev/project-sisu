// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A file field whose dialog ends with nothing chosen tells its page (issue #2633), and
//! `document.onvisibilitychange` is called.

use std::rc::Rc;

use servo::{EmbedderControl, FilePicker, MouseButton, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::comes_true;
use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

tests![
    test_a_page_hears_that_its_file_dialog_was_closed_in_one_process,
    test_a_page_hears_that_its_file_dialog_was_closed_in_several_processes,
];

const PAGE: &str = "data:text/html,<!DOCTYPE html><body>\
    <input type=file id=input style=\"position:fixed;left:0;top:0;width:200px;height:100px\">\
    <script>\
    window.heard = [];\
    for (const type of ['input', 'change', 'cancel'])\
        document.body.addEventListener(type, e => heard.push(\
            [e.type, e.target.id, e.bubbles, e.cancelable, e.isTrusted].join()));\
    window.clicks = 0;\
    input.onclick = () => clicks++;\
    document.onvisibilitychange = () => window.seen = document.visibilityState;\
    </script>";

const CANCEL: &str = "cancel,input,true,false,true";

/// A real press on the field: the picker opens only for a person's action.
fn press(webview: &WebView) {
    click_at_point(webview, DevicePoint::new(50., 50.), MouseButton::Primary);
}

fn open(servo_test: &ServoTest, webview: &WebView, delegate: &WebViewDelegateImpl) -> FilePicker {
    let shown = delegate.number_of_controls_shown.get();
    press(webview);
    servo_test.spin(|| delegate.number_of_controls_shown.get() == shown);
    let control = delegate.controls_shown.borrow_mut().pop();
    let Some(EmbedderControl::FilePicker(picker)) = control else {
        panic!("not a file picker");
    };
    picker
}

/// Waits until the page has heard exactly `events` since the last call.
fn heard(servo_test: &ServoTest, webview: &WebView, events: &[&str]) {
    let expected = events.join(";");
    let same = format!("heard.join(';') === '{expected}'");
    let came = comes_true(servo_test, webview, &same);
    let found = evaluate_javascript(servo_test, webview.clone(), "heard.join(';')");
    assert!(came, "expected {expected:?}, found {found:?}");
    let _ = evaluate_javascript(servo_test, webview.clone(), "heard.length = 0");
}

fn a_page_hears_that_its_file_dialog_was_closed(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    });
    let directory = tempfile::tempdir().expect("a directory");
    let path = directory.path().join("chosen.txt");
    std::fs::write(&path, "chosen").expect("a file");

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(PAGE).expect("a URL"))
        .build();
    assert!(comes_true(&servo_test, &webview, "!!window.heard"));
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    // The person closes the dialog.
    open(&servo_test, &webview, &delegate).dismiss();
    heard(&servo_test, &webview, &[CANCEL]);

    // A file is chosen: no `cancel`.
    let mut picker = open(&servo_test, &webview, &delegate);
    picker.select(std::slice::from_ref(&path));
    picker.submit();
    heard(
        &servo_test,
        &webview,
        &[
            "input,input,true,false,true",
            "change,input,true,false,true",
        ],
    );

    // The browser drops the request. The file that was chosen before stays.
    drop(open(&servo_test, &webview, &delegate));
    heard(&servo_test, &webview, &[CANCEL]);
    assert!(comes_true(
        &servo_test,
        &webview,
        "input.files.length === 1 && input.files[0].name === 'chosen.txt'"
    ));

    // A second press while the dialog is open asks for nothing, so nothing is dropped.
    let picker = open(&servo_test, &webview, &delegate);
    let shown = delegate.number_of_controls_shown.get();
    let _ = evaluate_javascript(&servo_test, webview.clone(), "clicks = 0");
    press(&webview);
    // The field's activation has run when the page has seen the click.
    assert!(comes_true(&servo_test, &webview, "clicks === 1"));
    picker.dismiss();
    heard(&servo_test, &webview, &[CANCEL]);
    assert_eq!(delegate.number_of_controls_shown.get(), shown);
    // After the answer the field asks again.
    open(&servo_test, &webview, &delegate).dismiss();
    heard(&servo_test, &webview, &[CANCEL]);

    // A handler of the event may change the field's type, the old way to empty a file field.
    for event in ["cancel", "change"] {
        let _ = evaluate_javascript(
            &servo_test,
            webview.clone(),
            format!(
                "window.retyped = false; input.addEventListener('{event}', () => {{\
                 input.type = 'text'; input.type = 'file'; retyped = true; }}, {{once: true}})"
            ),
        );
        let mut picker = open(&servo_test, &webview, &delegate);
        if event == "cancel" {
            picker.dismiss();
            heard(&servo_test, &webview, &[CANCEL]);
        } else {
            picker.select(std::slice::from_ref(&path));
            picker.submit();
            heard(
                &servo_test,
                &webview,
                &[
                    "input,input,true,false,true",
                    "change,input,true,false,true",
                ],
            );
        }
        assert!(comes_true(
            &servo_test,
            &webview,
            "retyped && input.type === 'file' && input.files.length === 0"
        ));
        // The field still opens a dialog.
        open(&servo_test, &webview, &delegate).dismiss();
        heard(&servo_test, &webview, &[CANCEL]);
    }

    webview.hide();
    assert!(comes_true(
        &servo_test,
        &webview,
        "window.seen === 'hidden'"
    ));
}

fn test_a_page_hears_that_its_file_dialog_was_closed_in_one_process() {
    a_page_hears_that_its_file_dialog_was_closed(false);
}

fn test_a_page_hears_that_its_file_dialog_was_closed_in_several_processes() {
    a_page_hears_that_its_file_dialog_was_closed(true);
}
