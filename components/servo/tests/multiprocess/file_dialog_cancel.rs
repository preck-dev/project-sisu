// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A page goes on when the handler of its file field changes the field's type, the old way to
//! empty one (issue #2633).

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
    test_a_file_field_is_reset_by_its_own_handler_in_one_process,
    test_a_file_field_is_reset_by_its_own_handler_in_several_processes,
];

const PAGE: &str = "data:text/html,<!DOCTYPE html><body>\
    <input type=file id=input style=\"position:fixed;left:0;top:0;width:200px;height:100px\">\
    <script>\
    window.heard = [];\
    for (const type of ['input', 'change'])\
        document.body.addEventListener(type, e => heard.push(\
            [e.type, e.target.id, e.bubbles, e.cancelable, e.isTrusted].join()));\
    </script>";

/// A real press on the field: the picker opens only for a person's action.
fn open(servo_test: &ServoTest, webview: &WebView, delegate: &WebViewDelegateImpl) -> FilePicker {
    let shown = delegate.number_of_controls_shown.get();
    click_at_point(webview, DevicePoint::new(50., 50.), MouseButton::Primary);
    servo_test.spin(|| delegate.number_of_controls_shown.get() == shown);
    let control = delegate.controls_shown.borrow_mut().pop();
    let Some(EmbedderControl::FilePicker(picker)) = control else {
        panic!("not a file picker");
    };
    picker
}

fn a_file_field_is_reset_by_its_own_handler(multiprocess: bool) {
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

    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "window.retyped = false; input.addEventListener('change', () => {\
         input.type = 'text'; input.type = 'file'; retyped = true; }, {once: true})",
    );
    let mut picker = open(&servo_test, &webview, &delegate);
    picker.select(std::slice::from_ref(&path));
    picker.submit();
    assert!(comes_true(
        &servo_test,
        &webview,
        "heard.join(';') === 'input,input,true,false,true;change,input,true,false,true'"
    ));
    assert!(comes_true(
        &servo_test,
        &webview,
        "retyped && input.type === 'file' && input.files.length === 0"
    ));

    // The field still opens a dialog and takes a file.
    let mut picker = open(&servo_test, &webview, &delegate);
    picker.select(std::slice::from_ref(&path));
    picker.submit();
    assert!(comes_true(
        &servo_test,
        &webview,
        "input.files.length === 1 && input.files[0].name === 'chosen.txt'"
    ));
}

fn test_a_file_field_is_reset_by_its_own_handler_in_one_process() {
    a_file_field_is_reset_by_its_own_handler(false);
}

fn test_a_file_field_is_reset_by_its_own_handler_in_several_processes() {
    a_file_field_is_reset_by_its_own_handler(true);
}
