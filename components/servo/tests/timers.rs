// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How often the timers of a page run.
mod common;

use std::rc::Rc;
use std::time::{Duration, Instant};

use servo::{JSValue, WebViewBuilder};

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

/// <https://html.spec.whatwg.org/multipage/#timer-initialisation-steps>: a repeat of an interval is
/// set up by the task of the run before, so from the sixth on it waits 4 ms at least.
#[test]
fn test_an_interval_of_no_time_waits_four_milliseconds() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .build();
    let result = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "window.runs = 0; window.began = performance.now(); setInterval(() => runs++, 0); true",
    );
    assert_eq!(result, Ok(JSValue::Boolean(true)));

    let began = Instant::now();
    servo_test.spin(move || began.elapsed() < Duration::from_secs(1));

    // The first runs do not wait, hence the 10. A slow machine only runs it less often.
    let result = evaluate_javascript(
        &servo_test,
        webview,
        "runs > 10 && runs <= (performance.now() - began) / 4 + 10 ? 'ok' : \
         `${runs} runs in ${performance.now() - began} ms`",
    );
    assert_eq!(result, Ok(JSValue::String("ok".into())));
}
