// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The embedder hears what became of an input event also when the frame that got it is removed
//! (issue #1987): WebDriver waits for that answer before it takes its next command.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use servo::{
    InputEvent, InputEventId, InputEventResult, Key, KeyState, KeyboardEvent, MouseButton,
    MouseButtonAction, MouseButtonEvent, NamedKey, WebResourceLoad, WebResourceResponse, WebView,
    WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{ServoTest, wait_for_webview_scene_to_be_up_to_date};
use crate::{page_limit, spin_for_at_most, wait_for_title};

tests![
    test_click_that_removes_its_frame_in_one_process,
    test_click_that_removes_its_frame_in_several_processes,
    test_key_in_a_removed_frame_not_yet_drawn_in_one_process,
    test_key_in_a_removed_frame_not_yet_drawn_in_several_processes,
];

/// The host whose loads are never answered. It does not exist.
const HELD_HOST: &str = "held.invalid";

#[derive(Default)]
struct Delegate {
    answered: RefCell<Vec<InputEventId>>,
    /// The loads that were intercepted and are never finished.
    held: RefCell<Vec<Box<dyn Any>>>,
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn notify_input_event_handled(
        &self,
        _webview: WebView,
        event: InputEventId,
        _result: InputEventResult,
    ) {
        self.answered.borrow_mut().push(event);
    }

    fn load_web_resource(&self, _webview: WebView, load: WebResourceLoad) {
        let url = load.request.url.clone().into_url();
        if url.host_str() == Some(HELD_HOST) {
            self.held
                .borrow_mut()
                .push(Box::new(load.intercept(WebResourceResponse::new(url))));
        }
    }
}

fn open(multiprocess: bool, page: &str) -> (ServoTest, Rc<Delegate>, WebView) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    });
    let delegate = Rc::new(Delegate::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(&format!("data:text/html,<!DOCTYPE html>{page}")).expect("an address"))
        .build();
    (servo_test, delegate, webview)
}

fn all_answered(servo_test: &ServoTest, delegate: &Delegate, events: &[InputEventId]) -> bool {
    !spin_for_at_most(servo_test, page_limit(Duration::from_secs(10)), || {
        !events
            .iter()
            .all(|event| delegate.answered.borrow().contains(event))
    })
}

/// A button in a frame, as in a consent dialog, removes the frame when it is pressed.
fn click_that_removes_its_frame(multiprocess: bool) {
    let (servo_test, delegate, webview) = open(
        multiprocess,
        "<title>loading</title><body onload=\"document.title = 'loaded'\">\
         <iframe style='position:fixed;inset:0;width:100%;height:100%;border:0' \
         srcdoc=\"<button style='position:fixed;inset:0;width:100%' \
         onclick='frameElement.remove()'>Accept</button>\"></iframe>",
    );
    assert!(wait_for_title(&servo_test, &webview, "loaded"));
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    let point = DevicePoint::new(50., 50.).into();
    let events = [MouseButtonAction::Down, MouseButtonAction::Up].map(|action| {
        webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
            action,
            MouseButton::Primary,
            point,
        )))
    });
    assert!(
        all_answered(&servo_test, &delegate, &events),
        "the click got no answer"
    );
}

/// A key press reaches a frame that still waits for its style sheet, so it is not dispatched
/// yet when the frame is removed.
fn key_in_a_removed_frame_not_yet_drawn(multiprocess: bool) {
    let (servo_test, delegate, webview) = open(
        multiprocess,
        &format!(
            "<iframe srcdoc=\"<link rel=stylesheet href='http://{HELD_HOST}/sheet'>\
             <p>a frame</p>\"></iframe>"
        ),
    );
    let limit = page_limit(Duration::from_secs(10));
    assert!(
        !spin_for_at_most(&servo_test, limit, || delegate.held.borrow().is_empty()),
        "the frame did not ask for its style sheet"
    );
    let run = |script: &str| {
        let done = Rc::new(RefCell::new(false));
        let callback_done = done.clone();
        webview.evaluate_javascript(script, move |_| *callback_done.borrow_mut() = true);
        assert!(
            !spin_for_at_most(&servo_test, limit, || !*done.borrow()),
            "the script did not run"
        );
    };
    run("document.querySelector('iframe').focus()");

    let event = webview.notify_input_event(InputEvent::Keyboard(
        KeyboardEvent::from_state_and_key(KeyState::Down, Key::Named(NamedKey::Shift)),
    ));
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    assert!(
        !delegate.answered.borrow().contains(&event),
        "the frame was not held back, so this shows nothing"
    );

    run("document.querySelector('iframe').remove()");
    assert!(
        all_answered(&servo_test, &delegate, &[event]),
        "the key press got no answer"
    );
}

fn test_click_that_removes_its_frame_in_one_process() {
    click_that_removes_its_frame(false);
}

fn test_click_that_removes_its_frame_in_several_processes() {
    click_that_removes_its_frame(true);
}

fn test_key_in_a_removed_frame_not_yet_drawn_in_one_process() {
    key_in_a_removed_frame_not_yet_drawn(false);
}

fn test_key_in_a_removed_frame_not_yet_drawn_in_several_processes() {
    key_in_a_removed_frame_not_yet_drawn(true);
}
