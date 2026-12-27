// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The stored data of a `history.state` goes with the last entry that names it (issue #1463):
//! of a tab and of a frame, also when the tab is closed, and in private tabs.

use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::trail;
use servo::{LoadStatus, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{reported_bytes, spin_for_at_most};

tests![
    test_removed_history_states_are_deleted_in_one_process,
    test_removed_history_states_are_deleted_in_several_processes,
];

/// The characters of a state, far more than what is stored with them.
const STATE_SIZE: usize = 100_000;

const FRAME: &str = "document.querySelector('iframe').contentWindow";

/// How many states of this kind of tab are stored.
fn stored(servo_test: &ServoTest, private: bool) -> usize {
    let kind = if private { "private" } else { "public" };
    let bytes = reported_bytes(servo_test, ["history-states", kind]);
    (bytes + STATE_SIZE / 2) / STATE_SIZE
}

#[track_caller]
fn wait_for_stored(servo_test: &ServoTest, private: bool, wanted: usize) {
    let mut last = stored(servo_test, private);
    for _ in 0..500 {
        if last == wanted {
            return;
        }
        spin_for_at_most(servo_test, Duration::from_millis(10), || true);
        last = stored(servo_test, private);
    }
    assert_eq!(last, wanted, "stored states, private: {private}");
}

struct Tab<'a> {
    servo_test: &'a ServoTest,
    webview: WebView,
    window: &'static str,
}

impl<'a> Tab<'a> {
    fn open(servo_test: &'a ServoTest, url: url::Url, window: &'static str, private: bool) -> Self {
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(url)
            .private(private)
            .build();
        spin_for_at_most(servo_test, Duration::from_secs(15), || {
            webview.load_status() != LoadStatus::Complete
        });
        let tab = Tab {
            servo_test,
            webview,
            window,
        };
        tab.wait_for("/page");
        tab
    }

    fn run(&self, script: &str) {
        let script = format!("{{ const w = {}; {script}; }} null", self.window);
        evaluate_javascript(self.servo_test, self.webview.clone(), script).expect("it runs");
    }

    /// Wait until a loaded document of the window is at `place`: its path and fragment.
    #[track_caller]
    fn wait_for(&self, place: &str) {
        let script = format!(
            "(() => {{ const w = {}; return w.document.readyState === 'complete' && \
             w.location.pathname + w.location.hash === '{place}'; }})()",
            self.window
        );
        assert!(
            crate::comes_true(self.servo_test, &self.webview, &script),
            "not at {place}"
        );
    }

    #[track_caller]
    fn wait_until(&self, condition: &str) {
        let script = format!(
            "(() => {{ const w = {}; return {condition}; }})()",
            self.window
        );
        assert!(
            crate::comes_true(self.servo_test, &self.webview, &script),
            "never: {condition}"
        );
    }

    fn push(&self, path: &str) {
        self.run(&format!(
            "w.history.pushState('x'.repeat({STATE_SIZE}), '', '{path}')"
        ));
        self.wait_for(path);
    }

    fn back(&self, place: &str) {
        self.run("w.history.back()");
        self.wait_for(place);
    }
}

/// A `replaceState` that runs when the history has already left the entry, before the
/// document heard of it, is for the entry it was called on. The entry arrived at keeps its
/// state.
fn replace_while_going_back(tab: &Tab, wait: &dyn Fn(usize)) {
    tab.push("/one");
    tab.push("/two");
    tab.run(&format!(
        "w.addEventListener('popstate', e => \
             w.document.body.dataset.popped = String(e.state)[0]); \
         w.history.back(); \
         w.history.replaceState('y'.repeat({STATE_SIZE}), '')"
    ));
    tab.wait_for("/one");
    tab.wait_until("w.document.body.dataset.popped === 'x'");
    wait(2);
    tab.run("w.history.forward()");
    tab.wait_for("/two");
    tab.wait_until("w.history.state[0] === 'y'");
    tab.back("/one");
    tab.wait_until("w.history.state[0] === 'x'");
}

/// A tab that is closed runs `pagehide` when its web view is gone already. What it stores
/// there goes too: over the state it has, and as its first one. `kept` is another tab of the
/// same kind, through which the test hears that the handler has run.
fn replace_from_pagehide_of_a_closed_tab(
    kept: &Tab,
    tab: Tab,
    over_its_own: bool,
    wait: &dyn Fn(usize),
) {
    kept.run("w.localStorage.removeItem('gone')");
    if over_its_own {
        tab.push("/last");
    }
    tab.run(&format!(
        "w.addEventListener('pagehide', () => {{ \
             w.history.replaceState('z'.repeat({STATE_SIZE}), ''); \
             w.localStorage.setItem('gone', 'yes') }})"
    ));
    drop(tab);
    kept.wait_until("w.localStorage.getItem('gone') === 'yes'");
    // What the handler sent is on its way still.
    spin_for_at_most(kept.servo_test, Duration::from_millis(500), || true);
    wait(0);
}

/// Every way in which entries go, from a history that starts at `/page`. `wait` waits until
/// the tab has so many states stored.
fn remove_entries(tab: &Tab, wait: &dyn Fn(usize)) {
    // `pushState` cuts the entries ahead. The state of the entry it is made from, which the
    // entry before it and the one after it both name, stays.
    tab.push("/a");
    tab.push("/b");
    tab.push("/c");
    wait(3);
    tab.back("/b");
    tab.back("/a");
    tab.push("/d");
    wait(2);

    // So does a navigation to a fragment.
    tab.back("/a");
    tab.run("w.location.hash = 'part'");
    tab.wait_for("/a#part");
    wait(1);

    // And a navigation to another document.
    tab.back("/a");
    tab.back("/page");
    tab.run("w.location.href = '/other'");
    tab.wait_for("/other");
    wait(0);

    // `location.replace` takes the place of the only entry that names a state.
    tab.push("/e");
    wait(1);
    tab.run("w.location.replace('/replaced')");
    tab.wait_for("/replaced");
    wait(0);

    // A page that is loaded again did not store the state of its entry, so its `replaceState`
    // stores another one, in the place of that.
    tab.push("/replaced#again");
    wait(1);
    tab.run("w.document.body.dataset.old = 'yes'; w.location.reload()");
    assert!(crate::comes_true(
        tab.servo_test,
        &tab.webview,
        &format!(
            "(() => {{ const w = {}; return w.document.readyState === 'complete' && \
             w.document.body.dataset.old === undefined; }})()",
            tab.window
        ),
    ));
    tab.run(&format!(
        "w.history.replaceState('y'.repeat({STATE_SIZE}), '')"
    ));
    wait(1);

    // A navigation to a fragment that replaces the entry leaves it without a state.
    // With the path: a lone fragment would resolve against the top page, also in the frame.
    tab.run("w.location.replace('/replaced#none')");
    tab.wait_for("/replaced#none");
    wait(0);
}

fn test_removed_history_states_are_deleted(multiprocess: bool) {
    trail::keep();
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/with-frame" => "<!DOCTYPE html><iframe src='/page'></iframe>",
                _ => "<!DOCTYPE html>",
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let url = url.url().into_url();
    let page = url.join("page").unwrap();
    let with_frame = url.join("with-frame").unwrap();

    for private in [false, true] {
        // Its state stays through all that follows. In private it also keeps the session.
        let kept = Tab::open(&servo_test, page.clone(), "window", private);
        kept.push("/kept");
        wait_for_stored(&servo_test, private, 1);
        let others = |wanted| wait_for_stored(&servo_test, private, wanted + 1);

        for (address, window) in [(&page, "window"), (&with_frame, FRAME)] {
            let tab = Tab::open(&servo_test, address.clone(), window, private);
            remove_entries(&tab, &others);

            // A frame that is removed takes its entries with it.
            if window == FRAME {
                tab.push("/f");
                tab.push("/g");
                others(2);
                evaluate_javascript(
                    &servo_test,
                    tab.webview.clone(),
                    "document.querySelector('iframe').remove(); null",
                )
                .expect("it runs");
                others(0);
            }
        }

        // A tab that is closed takes all its states with it.
        for (address, window) in [(&page, "window"), (&with_frame, FRAME)] {
            let tab = Tab::open(&servo_test, address.clone(), window, private);
            tab.push("/h");
            tab.push("/i");
            tab.back("/h");
            others(2);
            drop(tab);
            others(0);
        }

        let tab = Tab::open(&servo_test, page.clone(), "window", private);
        replace_while_going_back(&tab, &others);
        drop(tab);
        others(0);

        for over_its_own in [true, false] {
            let tab = Tab::open(&servo_test, page.clone(), "window", private);
            replace_from_pagehide_of_a_closed_tab(&kept, tab, over_its_own, &others);
        }
        drop(kept);
        wait_for_stored(&servo_test, private, 0);
    }
    assert_eq!(trail::refusals(), Vec::<String>::new());
}

fn test_removed_history_states_are_deleted_in_one_process() {
    test_removed_history_states_are_deleted(false);
}

fn test_removed_history_states_are_deleted_in_several_processes() {
    test_removed_history_states_are_deleted(true);
}
