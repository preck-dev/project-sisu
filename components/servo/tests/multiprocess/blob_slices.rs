// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A slice of a slice of a blob, and the size of a slice before and after it has a URL
//! (issue #1275). The blobs are held in memory or in a chosen file.

use std::rc::Rc;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::trail;
use servo::{Preferences, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::multiprocess::webdriver_file_upload::{element, name_file};
use crate::{BUSY_MACHINE_LIMIT, wait_for_title_within};

tests![
    test_slices_of_blobs_are_right_in_one_process,
    test_slices_of_blobs_are_right_in_several_processes,
];

/// The page of [`slices_of_blobs_are_right`]; `SELECT` stands for the page's choice of a file
/// that holds the same digits as the blob in memory, if the page makes it. Each case is the
/// arguments of one `slice()` after another and the text of what is left, as Chromium 156
/// answers.
const SLICES: &str = r#"<!DOCTYPE html><title>reading</title><input type="file"><script>
const cases = [
    [[[2, 8], [-3]], '567'],
    [[[2, 8], [-3, -1]], '56'],
    [[[2, 8], [1, -1]], '3456'],
    [[[2, 8], [-100]], '234567'],
    [[[2, 8], [0, -100]], ''],
    [[[2, 8], [3]], '567'],
    [[[2, 8], [0, 100]], '234567'],
    [[[2, 8], [100]], ''],
    [[[2, 8], [4, 2]], ''],
    [[[2, 8], [-2, 100]], '67'],
    [[[2], [-3]], '789'],
    [[[-6], [1, 3]], '56'],
    [[[-6, -2], [-3]], '567'],
    [[[0, 4], [2, 6]], '23'],
    [[[2, -2], [-2]], '67'],
    [[[2, 8], [1, 5], [-2]], '56'],
    [[[2, 8], [-4], [1, -1]], '56'],
    [[[2, 8], []], '234567'],
    [[[8, 100], [-5]], '89'],
    [[[5, 3], [-1]], ''],
    [[[2, 8], [-9e18, 9e18]], '234567'],
];

const failures = [];

// What a stream of the blob gives. It is read before the blob has a URL too.
const streamed = blob => new Response(blob.stream()).text();

async function check(what, blob, expected) {
    const seen = [blob.size, await streamed(blob)];
    const url = URL.createObjectURL(blob);
    seen.push(
        blob.size,
        await (await fetch(url)).text(),
        await blob.text(),
        await streamed(blob),
        // A slice of what has a URL by now.
        await blob.slice(1).text(),
        blob.slice(1).size,
    );
    const size = expected.length;
    const rest = expected.slice(1);
    const wanted = [size, expected, size, expected, expected, expected, rest, rest.length];
    if (JSON.stringify(seen) !== JSON.stringify(wanted)) {
        failures.push(`${what}: ${JSON.stringify(seen)}`);
    }
}

async function run() {
    const input = document.querySelector('input');
    SELECT
    while (!input.files.length) {
        await new Promise(resolve => setTimeout(resolve, 10));
    }
    const sources = {
        memory: () => new Blob(['0123456789']),
        file: () => input.files[0],
    };
    for (const [kind, source] of Object.entries(sources)) {
        for (const [chain, expected] of cases) {
            // Whether each blob on the way is given a URL before it is sliced again.
            for (const urls of [false, true]) {
                let blob = source();
                for (const args of chain) {
                    blob = blob.slice(...args);
                    if (urls) {
                        URL.createObjectURL(blob);
                    }
                }
                await check(`${kind} ${JSON.stringify(chain)} ${urls}`, blob, expected);
            }
        }
    }
}

run().then(
    () => document.title = failures.length ? failures.slice(0, 5).join('; ') : 'read',
    error => document.title = `error: ${error}`,
);
</script>"#;

/// Issue #1275: `slice()` of a slice counts within the slice, and a slice has the same size
/// before and after `createObjectURL`, the size of what a reader gets.
fn slices_of_blobs_are_right(multiprocess: bool) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let preferences = Preferences {
            dom_testing_html_input_element_select_files_enabled: true,
            ..Preferences::default()
        };
        builder.opts(opts).preferences(preferences)
    });
    let directory = tempfile::tempdir().expect("a directory");
    let file = directory.path().join("digits");
    std::fs::write(&file, "0123456789").expect("a file");
    // With several processes a page is given no file that it names itself: a session names it.
    let select = if multiprocess {
        String::new()
    } else {
        format!("input.selectFiles([{:?}]);", file.to_str().expect("a path"))
    };
    let page = SLICES.replace("SELECT", &select);
    let (server, url) = make_server(
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(page.clone().into_bytes());
        },
    );
    trail::keep();

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.join("/page").expect("a URL").into_url())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    if multiprocess {
        assert!(wait_for_title_within(
            &servo_test,
            &webview,
            "reading",
            BUSY_MACHINE_LIMIT
        ));
        let input = element(&servo_test, &webview, "input").expect("the input");
        name_file(&servo_test, &webview, input, &file);
    }
    // The page reads every case: in several processes that can be over 180 seconds on a busy
    // Windows machine (issue #1795). Elsewhere the test runner ends the test after 20 seconds.
    let limit = BUSY_MACHINE_LIMIT * if cfg!(windows) { 4 } else { 1 };
    let read = wait_for_title_within(&servo_test, &webview, "read", limit);
    let title = webview.page_title();
    let _ = server.close();

    assert!(read, "title: {title:?}");
    assert_eq!(trail::refusals(), Vec::<String>::new());
}

fn test_slices_of_blobs_are_right_in_one_process() {
    slices_of_blobs_are_right(false);
}

fn test_slices_of_blobs_are_right_in_several_processes() {
    slices_of_blobs_are_right(true);
}
