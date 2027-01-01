// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a colour field tells its page when its dialog ends, and typing into the fields for a
//! date and a time (issue #2684).

use std::rc::Rc;

use servo::{
    ColorPicker, EmbedderControl, InputEvent, Key, KeyState, KeyboardEvent, MouseButton, RgbColor,
    WebView, WebViewBuilder,
};
use servo_config::opts;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::comes_true;
use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

tests![
    test_a_page_hears_what_its_colour_dialog_chose_in_one_process,
    test_a_page_hears_what_its_colour_dialog_chose_in_several_processes,
    test_a_date_and_a_time_are_typed_with_the_keyboard,
];

const PAGE: &str = "data:text/html,<!DOCTYPE html><body>\
    <input type=color id=input value=%23336699 \
     style=\"position:fixed;left:0;top:0;width:200px;height:100px\">\
    <script>\
    window.heard = [];\
    for (const type of ['input', 'change', 'cancel'])\
        document.body.addEventListener(type, e => heard.push(\
            [e.type, e.bubbles, e.isTrusted, e.target.value].join()));\
    </script>";

const RED: RgbColor = RgbColor {
    red: 255,
    green: 0,
    blue: 0,
};

fn start(multiprocess: bool) -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    })
}

fn load(servo_test: &ServoTest, page: &str, ready: &str) -> (WebView, Rc<WebViewDelegateImpl>) {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(page).expect("a URL"))
        .build();
    assert!(comes_true(servo_test, &webview, ready));
    show_webview_and_wait_for_rendering_to_be_ready(servo_test, &webview, &delegate);
    (webview, delegate)
}

/// A real press on the field: the picker opens only for a person's action.
fn open(servo_test: &ServoTest, webview: &WebView, delegate: &WebViewDelegateImpl) -> ColorPicker {
    click_at_point(webview, DevicePoint::new(50., 50.), MouseButton::Primary);
    // The press also focuses the field, which may show other controls first.
    let found = || {
        let shown = delegate.controls_shown.borrow();
        shown
            .iter()
            .position(|control| matches!(control, EmbedderControl::ColorPicker(..)))
    };
    servo_test.spin(|| found().is_none());
    let at = found().expect("a colour picker");
    let EmbedderControl::ColorPicker(picker) = delegate.controls_shown.borrow_mut().remove(at)
    else {
        unreachable!("a colour picker");
    };
    assert!(
        picker.activation_reaching_asker().is_some(),
        "the press reaches the page that asks"
    );
    picker
}

fn choose(mut picker: ColorPicker, colour: Option<RgbColor>) {
    picker.select(colour);
    picker.submit();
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

fn a_page_hears_what_its_colour_dialog_chose(multiprocess: bool) {
    let servo_test = start(multiprocess);
    let (webview, delegate) = load(&servo_test, PAGE, "!!window.heard");

    let picker = open(&servo_test, &webview, &delegate);
    let current = picker.current_color();
    assert_eq!(
        current.map(|color| [color.red, color.green, color.blue]),
        Some([0x33, 0x66, 0x99])
    );
    choose(picker, Some(RED));
    heard(
        &servo_test,
        &webview,
        &["input,true,true,#ff0000", "change,true,true,#ff0000"],
    );

    // Closed with nothing chosen, dropped, and the colour that the field has: the page hears
    // nothing. What it hears next shows that nothing came in between.
    choose(open(&servo_test, &webview, &delegate), None);
    drop(open(&servo_test, &webview, &delegate));
    choose(open(&servo_test, &webview, &delegate), Some(RED));
    // A handler may change the field's type.
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "input.addEventListener('input', () => { input.type = 'text'; input.type = 'color'; }, \
         {once: true})",
    );
    let blue = RgbColor {
        red: 0,
        green: 0,
        blue: 255,
    };
    choose(open(&servo_test, &webview, &delegate), Some(blue));
    heard(
        &servo_test,
        &webview,
        &["input,true,true,#0000ff", "change,true,true,#0000ff"],
    );

    // A see-through colour, which the dialog is not told of: a dialog that chooses nothing
    // leaves it, and does not write the solid one over it.
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "input.alpha = true; input.value = 'rgb(0 255 0 / 50%)'; window.kept = input.value",
    );
    drop(open(&servo_test, &webview, &delegate));
    choose(open(&servo_test, &webview, &delegate), None);
    assert!(comes_true(
        &servo_test,
        &webview,
        "input.value === kept && heard.length === 0"
    ));
}

fn test_a_page_hears_what_its_colour_dialog_chose_in_one_process() {
    a_page_hears_what_its_colour_dialog_chose(false);
}

fn test_a_page_hears_what_its_colour_dialog_chose_in_several_processes() {
    a_page_hears_what_its_colour_dialog_chose(true);
}

fn type_text(webview: &WebView, text: &str) {
    for character in text.chars() {
        for state in [KeyState::Down, KeyState::Up] {
            webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
                state,
                Key::Character(character.to_string()),
            )));
        }
    }
}

fn test_a_date_and_a_time_are_typed_with_the_keyboard() {
    let servo_test = start(false);
    let (webview, _delegate) = load(
        &servo_test,
        "data:text/html,<!DOCTYPE html><body><input><script>\
         window.field = document.querySelector('input'); window.heard = [];\
         for (const type of ['input', 'change'])\
             field.addEventListener(type, e => heard.push(e.type));\
         </script>",
        "!!window.field",
    );
    for (kind, text) in [
        ("date", "2027-03-04"),
        ("time", "13:45"),
        ("month", "2027-03"),
        ("week", "2027-W09"),
        ("datetime-local", "2027-03-04T13:45"),
    ] {
        let _ = evaluate_javascript(
            &servo_test,
            webview.clone(),
            format!("field.type = '{kind}'; field.value = ''; field.focus(); heard.length = 0"),
        );
        type_text(&webview, text);
        let typed = format!(
            "field.value === '{text}' && heard.filter(e => e === 'input').length === {}",
            text.len()
        );
        let came = comes_true(&servo_test, &webview, &typed);
        let found = evaluate_javascript(
            &servo_test,
            webview.clone(),
            "field.value + ' ' + heard.join()",
        );
        assert!(came, "{kind}: {found:?}");
    }
}
