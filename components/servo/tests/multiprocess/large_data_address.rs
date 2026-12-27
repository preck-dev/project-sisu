// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An answer of more than 32 MiB reaches its page (issue #1617): a `data:` address that the page
//! fetches. The first process sends it back in two messages of more than 32 MiB each. What the
//! first process cannot keep ends in an error for the page, not in a wait.

use std::rc::Rc;
use std::time::{Duration, Instant};

use servo::{JSValue, Preferences, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

tests![test_a_large_data_address_reaches_its_page];

// A debug build on Windows takes more than a minute over one address of 33 MiB, so three of
// 100 MiB are not fetched there.
#[cfg(not(windows))]
tests![test_a_large_data_address_fetched_three_times_ends_each_time];

const PAGE: &str = "data:text/html,<title>loading</title><script>\
    fetch('data:text/plain,' + 'x'.repeat(33 * 1024 * 1024))\
        .then(response => response.text())\
        .then(text => document.title = 'got ' + text.length, error => document.title = error);\
    </script>";

fn test_a_large_data_address_reaches_its_page() {
    wait_for_title(PAGE, Duration::from_secs(210), |title| {
        title == "got 34603008"
    });
}

/// Three answers of 100 MiB at once are more than the first process keeps for a process: those
/// that are dropped end in an error, and none waits for ever.
#[cfg(not(windows))]
const THREE: &str = "data:text/html,<title>loading</title><script>\
    Promise.allSettled([1, 2, 3].map(() =>\
        fetch('data:text/plain,' + 'x'.repeat(100 * 1024 * 1024))\
            .then(response => response.text())\
            .then(text => 'got ' + text.length)))\
        .then(all => document.title = all.map(one => one.value ?? one.reason.name).join());\
    </script>";

#[cfg(not(windows))]
fn test_a_large_data_address_fetched_three_times_ends_each_time() {
    wait_for_title(THREE, Duration::from_secs(540), |title| {
        let outcomes: Vec<_> = title.split(',').collect();
        outcomes.len() == 3 &&
            outcomes
                .iter()
                .all(|one| *one == "got 104857600" || *one == "TypeError")
    });
}

/// Load `page` and wait until its title is no longer "loading": it must then be one that is
/// `wanted`.
fn wait_for_title(page: &str, limit: Duration, wanted: impl Fn(&str) -> bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        builder.opts(opts).preferences(Preferences::default())
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate)
        .url(Url::parse(page).expect("A valid address"))
        .build();
    let start = Instant::now();
    loop {
        let title = evaluate_javascript(&servo_test, webview.clone(), "document.title");
        if let Ok(JSValue::String(title)) = &title &&
            title != "loading"
        {
            assert!(wanted(title), "the page's title is {title:?}");
            break;
        }
        assert!(start.elapsed() < limit, "a fetch has not ended: {title:?}");
        let step = Instant::now();
        servo_test.spin(move || step.elapsed() < Duration::from_millis(200));
    }
}
