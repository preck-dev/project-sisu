// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a task or another thread held of a page can be collected once that has ended, also when nothing else happens
//! in the page (issue #2609) or in its worker (issue #2624). With Boa the thread has to let go of it: the collector does
//! not ask for it.

use std::cell::Cell;
use std::time::Duration;

use servo::{JSValue, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{page_limit, spin_for_at_most};

tests![
    test_an_element_goes_after_its_last_task_in_one_process,
    test_an_element_goes_after_its_last_task_in_several_processes,
    test_promises_go_after_another_thread_dropped_them_in_one_process,
    test_promises_go_after_another_thread_dropped_them_in_several_processes,
    test_a_worker_lets_go_of_an_object_after_its_last_task_in_one_process,
    test_a_worker_lets_go_of_an_object_after_its_last_task_in_several_processes,
    test_a_worker_lets_go_of_a_promise_that_another_thread_dropped_in_one_process,
    test_a_worker_lets_go_of_a_promise_that_another_thread_dropped_in_several_processes,
];

/// The event `select` is sent by a task, which holds the field. Nothing in the page needs the field after that.
const MAKE: &str = "window.field = (() => {
    const field = document.createElement('input');
    field.value = 'text';
    field.onselect = () => { window.sent = true; };
    field.select();
    return new WeakRef(field);
})(); ''";

/// A frame asks for more modules than the two threads that compile have done when it goes. They drop what still waits,
/// and with it the last reference to its promise, after the frame has been closed.
const COMPILE_AND_LEAVE: &str = "window.promises = (() => {
    const leb = n => {
        const out = [];
        for (; n > 127; n >>>= 7) out.push(n & 127 | 128);
        return [...out, n];
    };
    // One function: two million times `i32.const 0`, `drop`.
    const body = new Uint8Array(3 * 2000000 + 2);
    body.set([0x41, 0, 0x1a], 1);
    for (let done = 3; done < body.length; done *= 2) body.copyWithin(1 + done, 1, 1 + done);
    body[body.length - 1] = 0x0b;
    const size = leb(body.length);
    const head = [0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 0x60, 0, 0, 3, 2, 1, 0,
        10, ...leb(1 + size.length + body.length), 1, ...size];
    const bytes = new Uint8Array(head.length + body.length);
    bytes.set(head);
    bytes.set(body, head.length);
    const frame = document.querySelector('iframe');
    const refs = [];
    for (let i = 0; i < 10; i++) {
        const promise = frame.contentWindow.WebAssembly.compile(bytes);
        promise.catch(() => {});
        refs.push(new WeakRef(promise));
    }
    frame.remove();
    return refs;
})(); ''";

/// The promise is settled by a task, which holds the picture. Nothing in the worker makes a `Trusted` after that, which
/// would let go of the picture as well.
const MAKE_A_PICTURE: &str =
    "createImageBitmap(new ImageData(1, 1)).then(picture => new WeakRef(picture))";

/// One promise only: the table lets go of such promises by itself when it is full.
const DROP_A_PROMISE: &str = "new WeakRef(TestUtils.promiseDroppedElsewhere())";

/// A worker runs `make`, which gives a `WeakRef` or a promise of one, and waits until its object is collected. It does
/// that alone: a message from the page could be what makes it let go.
fn test_a_worker_lets_go(multiprocess: bool, make: &str) {
    // The functions are apart so that no frame that waits holds the object.
    let worker = format!(
        "const make = async () => {make};
        const isGone = ref => ref.deref() === undefined;
        (async () => {{
            const ref = await make();
            for (let turn = 0; turn < 50; turn++) {{
                await TestUtils.gc();
                if (isGone(ref)) return 'collected';
            }}
            return 'still there';
        }})().then(said => postMessage(said), error => postMessage(String(error)));"
    );
    let start = format!(
        "window.worker = new Worker('data:text/javascript,' + encodeURIComponent(`{worker}`));
        window.worker.onmessage = event => {{ window.said = event.data; }}; ''"
    );
    wait_for_each(
        multiprocess,
        "data:text/html,<!DOCTYPE html>",
        &start,
        &[
            ("the worker answered", "window.said !== undefined"),
            (
                "the worker's object was collected",
                "window.said === 'collected'",
            ),
        ],
    );
}

/// Loads `page`, runs `make` in it, and waits for each condition in turn.
fn wait_for_each(multiprocess: bool, page: &str, make: &str, conditions: &[(&str, &str)]) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_testutils_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(Url::parse(page).unwrap())
        .build();
    let run = |script: &str| evaluate_javascript(&servo_test, tab.clone(), script).expect(script);
    let wait = |what: &str, condition: &str| {
        let is_so = Cell::new(false);
        spin_for_at_most(&servo_test, page_limit(Duration::from_secs(10)), || {
            is_so.set(run(condition) == JSValue::Boolean(true));
            !is_so.get()
        });
        assert!(is_so.get(), "{what}");
    };
    run(make);
    for (what, condition) in conditions {
        wait(what, condition);
    }
}

fn test_an_element_goes_after_its_last_task(multiprocess: bool) {
    wait_for_each(
        multiprocess,
        "data:text/html,<!DOCTYPE html>",
        MAKE,
        &[
            ("the event was sent", "window.sent === true"),
            (
                "the field was collected",
                "TestUtils.gc(); window.field.deref() === undefined",
            ),
        ],
    );
}

fn test_promises_go_after_another_thread_dropped_them(multiprocess: bool) {
    wait_for_each(
        multiprocess,
        "data:text/html,<!DOCTYPE html><iframe></iframe>",
        COMPILE_AND_LEAVE,
        &[(
            "the promises were collected",
            "TestUtils.gc(); window.promises.every(promise => promise.deref() === undefined)",
        )],
    );
}

fn test_an_element_goes_after_its_last_task_in_one_process() {
    test_an_element_goes_after_its_last_task(false);
}

fn test_an_element_goes_after_its_last_task_in_several_processes() {
    test_an_element_goes_after_its_last_task(true);
}

fn test_promises_go_after_another_thread_dropped_them_in_one_process() {
    test_promises_go_after_another_thread_dropped_them(false);
}

fn test_promises_go_after_another_thread_dropped_them_in_several_processes() {
    test_promises_go_after_another_thread_dropped_them(true);
}

fn test_a_worker_lets_go_of_an_object_after_its_last_task_in_one_process() {
    test_a_worker_lets_go(false, MAKE_A_PICTURE);
}

fn test_a_worker_lets_go_of_an_object_after_its_last_task_in_several_processes() {
    test_a_worker_lets_go(true, MAKE_A_PICTURE);
}

fn test_a_worker_lets_go_of_a_promise_that_another_thread_dropped_in_one_process() {
    test_a_worker_lets_go(false, DROP_A_PROMISE);
}

fn test_a_worker_lets_go_of_a_promise_that_another_thread_dropped_in_several_processes() {
    test_a_worker_lets_go(true, DROP_A_PROMISE);
}
