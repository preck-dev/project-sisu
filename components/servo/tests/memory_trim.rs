// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Freed memory is given back some seconds after a page has loaded, and after a page has gone.

#![cfg(all(target_os = "linux", target_env = "gnu"))]

use std::time::Duration;

use servo::WebViewBuilder;
use servo_allocator::free_memory_waits_to_be_given_back;
use url::Url;

use crate::common::ServoTest;

#[test]
fn a_load_and_a_page_that_goes_ask_for_freed_memory_to_be_given_back() {
    let servo_test = ServoTest::new();
    servo_test.set_deadline(Duration::from_secs(100));
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(Url::parse("data:text/html,<p>A page").unwrap())
        .build();

    servo_test.spin_for(
        || "the load to ask".to_owned(),
        || !free_memory_waits_to_be_given_back(),
    );
    servo_test.spin_for(
        || "the memory to be given back".to_owned(),
        free_memory_waits_to_be_given_back,
    );

    drop(webview);
    servo_test.spin_for(
        || "the page that goes to ask".to_owned(),
        || !free_memory_waits_to_be_given_back(),
    );
}
