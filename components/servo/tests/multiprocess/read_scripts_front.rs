// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page in front may keep more of the scripts that it has read than what is bounded for each process, and gives
//! it back in the back, after a time without use and when memory is short (issue #2478). Private tabs take no part in
//! it (issue #2641). SpiderMonkey keeps nothing of the kind, so these tests run on Boa only.

use std::cell::Cell;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{JSValue, PrefValue, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{page_limit, spin_for_at_most, wait_for_title};

tests![
    test_the_room_goes_with_the_tab_in_front_in_one_process,
    test_the_room_goes_with_the_tab_in_front_in_several_processes,
    test_the_room_follows_the_focus_between_windows_in_one_process,
    test_the_room_follows_the_focus_between_windows_in_several_processes,
    test_a_tab_that_was_shown_already_does_not_get_the_room_in_one_process,
    test_a_tab_that_was_shown_already_does_not_get_the_room_in_several_processes,
    test_a_private_tab_does_not_get_the_room_in_one_process,
    test_a_private_tab_does_not_get_the_room_in_several_processes,
    test_a_private_tab_moves_nothing_for_the_others_in_one_process,
    test_a_private_tab_moves_nothing_for_the_others_in_several_processes,
    test_the_room_goes_back_after_a_time_without_use_in_one_process,
    test_the_room_goes_back_after_a_time_without_use_in_several_processes,
    test_the_room_goes_back_when_memory_is_short_in_one_process,
    test_the_room_goes_back_when_memory_is_short_in_several_processes,
    test_a_tab_in_the_back_keeps_its_scripts_when_another_one_loses_the_room,
    test_without_the_room_a_long_script_is_not_kept,
];

const MIB: f64 = 1024. * 1024.;

/// How many characters the function of the long script returns. The script and its finished code hold them once
/// each, a byte for each. Together that is more than the 16 MiB that a thread gets by itself.
const LONG: usize = 9_500_000;

/// The same of a script that has room without more.
const SMALL: usize = 2_000_000;

/// The bytes that the process of a page keeps. A script's text counts only when the page that read it is collected,
/// so each question asks for that too, for the next one.
const KEPT: &str = "TestUtils.gc(); TestUtils.keptScriptBytes()";

struct Browser {
    servo_test: ServoTest,
    _server: Server,
    base: Url,
}

impl Browser {
    /// `front_mib` is the room of the page in front. The browser looks at the memory each second.
    fn new(multiprocess: bool, front_mib: u64) -> Self {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = multiprocess;
            let mut preferences = servo::Preferences::default();
            preferences.network_proxy_mode = "none".into();
            preferences.dom_testutils_enabled = true;
            // A page that is left goes for good.
            preferences.session_history_max_kept_pages = 0;
            preferences.js_kept_scripts_front_mib = front_mib;
            preferences.js_kept_scripts_look_seconds = 1;
            // The machine of the test may have little memory left.
            preferences.js_kept_scripts_short_memory_percent = 0;
            builder.opts(opts).preferences(preferences)
        });
        let handler =
            move |request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                let script = |length: usize| {
                    let text = "-".repeat(length);
                    format!("long(); function long() {{ return '{text}'; }}")
                };
                let (kind, body) = match request.uri().path() {
                    "/long" => (
                        "text/html",
                        "<!DOCTYPE html><script src='/long.js'></script><title>long</title>"
                            .to_owned(),
                    ),
                    "/next" => ("text/html", "<!DOCTYPE html><title>next</title>".to_owned()),
                    "/small" => (
                        "text/html",
                        "<!DOCTYPE html><script src='/small.js'></script><title>small</title>"
                            .to_owned(),
                    ),
                    "/long.js" => ("text/javascript", script(LONG)),
                    "/small.js" => ("text/javascript", script(SMALL)),
                    _ => ("text/html", String::new()),
                };
                response
                    .headers_mut()
                    .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
                *response.body_mut() = make_body(body.into_bytes());
            };
        let (server, url) = make_server(handler);
        Browser {
            servo_test,
            _server: server,
            base: url.url().into_url(),
        }
    }

    /// A tab in which a page with the long script was left for another page of its site.
    fn tab(&self) -> WebView {
        self.tab_of("localhost", "long")
    }

    /// The same with the page `name` of `host`.
    fn tab_of(&self, host: &str, name: &str) -> WebView {
        let tab = self.open(host, name, false);
        self.leave(&tab);
        tab
    }

    /// A tab with the page `name` of `host`, in a private window or not.
    fn open(&self, host: &str, name: &str, private: bool) -> WebView {
        let mut url = self.base.join(name).unwrap();
        url.set_host(Some(host)).unwrap();
        let tab = WebViewBuilder::new(
            self.servo_test.servo(),
            self.servo_test.rendering_context.clone(),
        )
        .url(url)
        .private(private)
        .build();
        assert!(wait_for_title(&self.servo_test, &tab, name));
        tab
    }

    fn leave(&self, tab: &WebView) {
        // The page goes there itself: an address that the window loads can get another script thread.
        let left =
            evaluate_javascript(&self.servo_test, tab.clone(), "location.href = '/next'; ''");
        assert!(left.is_ok(), "{left:?}");
        assert!(wait_for_title(&self.servo_test, tab, "next"));
    }

    /// Waits until the bytes that the process of `tab` keeps are `right`, and says how many they are.
    fn wait_for_kept(&self, tab: &WebView, what: &str, right: impl Fn(f64) -> bool) -> f64 {
        let last = Cell::new(f64::NAN);
        let limit = page_limit(Duration::from_secs(10));
        spin_for_at_most(&self.servo_test, limit, || {
            let bytes = evaluate_javascript(&self.servo_test, tab.clone(), KEPT);
            if let Ok(JSValue::Number(bytes)) = bytes {
                last.set(bytes);
            }
            !right(last.get())
        });
        assert!(right(last.get()), "{what}: {}", last.get());
        last.get()
    }

    /// Goes to the page with the long script and leaves it.
    fn visit(&self, tab: &WebView) {
        let there =
            evaluate_javascript(&self.servo_test, tab.clone(), "location.href = '/long'; ''");
        assert!(there.is_ok(), "{there:?}");
        assert!(wait_for_title(&self.servo_test, tab, "long"));
        self.leave(tab);
    }

    /// The most bytes that the process of `tab` keeps in the next two seconds.
    fn most_kept(&self, tab: &WebView) -> f64 {
        let most = Cell::new(0.);
        spin_for_at_most(&self.servo_test, Duration::from_secs(2), || {
            let bytes = evaluate_javascript(&self.servo_test, tab.clone(), KEPT);
            if let Ok(JSValue::Number(bytes)) = bytes {
                most.set(bytes.max(most.get()));
            }
            true
        });
        most.get()
    }

    fn set(&self, preference: &str, value: u64) {
        self.servo_test
            .servo()
            .set_preference(preference, PrefValue::UInt(value));
    }
}

/// More than a thread gets by itself, and no more than two of them would take.
fn is_long(bytes: f64) -> bool {
    bytes > 16. * MIB && bytes < 32. * MIB
}

/// What a thread gets by itself.
fn is_short(bytes: f64) -> bool {
    bytes <= 16. * MIB
}

fn test_the_room_goes_with_the_tab_in_front(multiprocess: bool) {
    let browser = Browser::new(multiprocess, 64);
    let one = browser.tab();
    browser.wait_for_kept(&one, "in front", is_long);
    one.hide();
    browser.wait_for_kept(&one, "in the back", is_short);
    // In one process the bytes are those of both tabs. Only one of them has the room, and the other one keeps what
    // it can without it.
    let two = browser.tab();
    let in_front = browser.wait_for_kept(&two, "the other tab in front", is_long);
    // Both are shown now, and nobody said that this one has no focus.
    one.show();
    browser.wait_for_kept(&two, "the other tab in the back", |bytes| {
        bytes < in_front - 0.9 * LONG as f64
    });
}

fn test_the_room_goes_with_the_tab_in_front_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_the_room_goes_with_the_tab_in_front(false);
    }
}

fn test_the_room_goes_with_the_tab_in_front_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_the_room_goes_with_the_tab_in_front(true);
    }
}

/// Two tabs that are both shown, as in two windows.
fn test_the_room_follows_the_focus_between_windows(multiprocess: bool) {
    let browser = Browser::new(multiprocess, 64);
    let one = browser.tab();
    browser.wait_for_kept(&one, "the only tab", is_long);
    one.set_focused(false);
    browser.wait_for_kept(&one, "no window has the focus", is_long);

    // A new tab has the focus until the window says otherwise.
    let two = browser.tab();
    two.set_focused(false);
    two.set_focused(true);
    // It has the room now, so it can keep what it reads from here on.
    browser.visit(&two);
    // The pages that were left go with the first questions, and only then all is counted.
    let mut in_front = 0.;
    for _ in 0..3 {
        in_front = browser.wait_for_kept(&two, "the window with the focus", is_long);
    }

    // The questions go the same way as what the windows say, so an answer comes after the room has moved.
    let still_there = |what: &str| {
        for _ in 0..3 {
            let bytes = evaluate_javascript(&browser.servo_test, two.clone(), KEPT);
            let Ok(JSValue::Number(bytes)) = bytes else {
                panic!("{what}: {bytes:?}");
            };
            assert!(bytes > in_front - 0.5 * LONG as f64, "{what}: {bytes}");
        }
    };
    one.hide();
    one.show();
    still_there("the other tab was shown without the focus");
    two.set_focused(false);
    still_there("the focus went to another program");

    one.set_focused(true);
    browser.wait_for_kept(&two, "the other window has the focus", |bytes| {
        bytes < in_front - 0.9 * LONG as f64
    });
}

fn test_the_room_follows_the_focus_between_windows_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_the_room_follows_the_focus_between_windows(false);
    }
}

fn test_the_room_follows_the_focus_between_windows_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_the_room_follows_the_focus_between_windows(true);
    }
}

/// A page that is shown in a window without the focus could tell by time that it got the room, and so that the tab in
/// front of another window was hidden or closed.
fn test_a_tab_that_was_shown_already_does_not_get_the_room(multiprocess: bool) {
    let browser = Browser::new(multiprocess, 64);
    let one = browser.tab();
    browser.wait_for_kept(&one, "the tab in front", is_long);
    let two = browser.tab();
    two.set_focused(false);

    // Without the room a tab keeps the text of the long script, and with it the code too. A tab that loses the room
    // keeps neither, so in one process the first tab adds nothing.
    let without_room = 1.5 * LONG as f64;
    one.hide();
    browser.wait_for_kept(&two, "no tab in front", |bytes| bytes < without_room);
    browser.visit(&two);
    let most = browser.most_kept(&two);
    assert!(most < without_room, "the other tab was hidden: {most}");

    // With the focus it gets the room, so the question above can tell.
    two.set_focused(true);
    browser.visit(&two);
    browser.wait_for_kept(&two, "with the focus", |bytes| bytes > without_room);

    two.set_focused(false);
    // Nobody said that this one has no focus, so it is in front again.
    one.show();
    browser.wait_for_kept(&two, "the other tab in front", |bytes| bytes < without_room);
    drop(one);
    browser.wait_for_kept(&two, "the only tab", |bytes| bytes < without_room);
    browser.visit(&two);
    let most = browser.most_kept(&two);
    assert!(most < without_room, "the other tab was closed: {most}");
}

fn test_a_tab_that_was_shown_already_does_not_get_the_room_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_a_tab_that_was_shown_already_does_not_get_the_room(false);
    }
}

fn test_a_tab_that_was_shown_already_does_not_get_the_room_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_a_tab_that_was_shown_already_does_not_get_the_room(true);
    }
}

fn test_a_private_tab_does_not_get_the_room(multiprocess: bool) {
    let browser = Browser::new(multiprocess, 64);
    let private = browser.open("localhost", "long", true);
    browser.leave(&private);
    // As in the test above: the text of the long script without the room, and the code too with it.
    let without_room = 1.5 * LONG as f64;
    let check = |what: &str| {
        let most = browser.most_kept(&private);
        // The text is kept, so the pages were collected and the question can tell.
        assert!(most > LONG as f64 && most < without_room, "{what}: {most}");
    };
    check("the only tab");
    private.set_focused(false);
    private.set_focused(true);
    browser.visit(&private);
    check("with the focus");
    private.hide();
    private.show();
    browser.visit(&private);
    check("shown again");
}

fn test_a_private_tab_does_not_get_the_room_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_a_private_tab_does_not_get_the_room(false);
    }
}

fn test_a_private_tab_does_not_get_the_room_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_a_private_tab_does_not_get_the_room(true);
    }
}

/// A page could tell by time that it got or lost the room, and so that a private window is there.
fn test_a_private_tab_moves_nothing_for_the_others(multiprocess: bool) {
    let browser = Browser::new(multiprocess, 64);
    // Its page has no script, so that in one process the bytes are those of the other tab alone.
    let private = browser.open("localhost", "next", true);
    private.set_focused(false);
    private.set_focused(true);

    // A new tab does not take the room from a tab in front that is shown, but the private one is none.
    let tab = browser.tab();
    tab.set_focused(false);
    let mut in_front = 0.;
    for _ in 0..3 {
        in_front = browser.wait_for_kept(&tab, "a new tab beside the private one", is_long);
    }

    // The questions go the same way as what the windows say, so an answer comes after the room has moved.
    let still_there = |what: &str| {
        for _ in 0..3 {
            let bytes = evaluate_javascript(&browser.servo_test, tab.clone(), KEPT);
            let Ok(JSValue::Number(bytes)) = bytes else {
                panic!("{what}: {bytes:?}");
            };
            assert!(bytes > in_front - 0.5 * LONG as f64, "{what}: {bytes}");
        }
    };
    private.set_focused(false);
    private.set_focused(true);
    still_there("the private window got the focus");
    private.hide();
    still_there("the private tab was hidden");
    private.show();
    still_there("the private tab was shown with the focus");
    let another = browser.open("localhost", "next", true);
    still_there("another private tab was opened");
    drop(another);
    drop(private);
    still_there("the private tabs were closed");

    // With the tab in front hidden, a private one that is shown does not come in its place.
    tab.hide();
    browser.wait_for_kept(&tab, "hidden", |bytes| bytes < in_front - 0.9 * LONG as f64);
    let private = browser.open("localhost", "next", true);
    private.set_focused(false);
    private.set_focused(true);
    tab.show();
    browser.visit(&tab);
    browser.wait_for_kept(&tab, "shown again beside the private one", is_long);
}

fn test_a_private_tab_moves_nothing_for_the_others_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_a_private_tab_moves_nothing_for_the_others(false);
    }
}

fn test_a_private_tab_moves_nothing_for_the_others_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_a_private_tab_moves_nothing_for_the_others(true);
    }
}

fn test_the_room_goes_back_after_a_time_without_use(multiprocess: bool) {
    let browser = Browser::new(multiprocess, 64);
    let tab = browser.tab();
    browser.wait_for_kept(&tab, "just used", is_long);
    browser.set("js_kept_scripts_idle_seconds", 2);
    browser.wait_for_kept(&tab, "without use", is_short);
    // The next page has it again at once, not only when the browser looks the next time.
    browser.set("js_kept_scripts_look_seconds", 1000);
    let started = Instant::now();
    browser
        .servo_test
        .spin(|| started.elapsed() < Duration::from_millis(1500));
    browser.visit(&tab);
    browser.wait_for_kept(&tab, "used again", is_long);
}

fn test_the_room_goes_back_after_a_time_without_use_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_the_room_goes_back_after_a_time_without_use(false);
    }
}

fn test_the_room_goes_back_after_a_time_without_use_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_the_room_goes_back_after_a_time_without_use(true);
    }
}

fn test_the_room_goes_back_when_memory_is_short(multiprocess: bool) {
    let browser = Browser::new(multiprocess, 64);
    let tab = browser.tab();
    browser.wait_for_kept(&tab, "enough memory", is_long);
    // No system has all of its memory available.
    browser.set("js_kept_scripts_short_memory_percent", 100);
    browser.wait_for_kept(&tab, "memory is short", is_short);
}

fn test_the_room_goes_back_when_memory_is_short_in_one_process() {
    if !cfg!(feature = "spidermonkey") {
        test_the_room_goes_back_when_memory_is_short(false);
    }
}

fn test_the_room_goes_back_when_memory_is_short_in_several_processes() {
    if !cfg!(feature = "spidermonkey") {
        test_the_room_goes_back_when_memory_is_short(true);
    }
}

/// A tab that keeps little keeps all of it in the back, also when the next tab loses the room. One process, in which
/// the bytes are those of both tabs.
fn test_a_tab_in_the_back_keeps_its_scripts_when_another_one_loses_the_room() {
    if cfg!(feature = "spidermonkey") {
        return;
    }
    let browser = Browser::new(false, 64);
    let small = 2. * SMALL as f64;
    let long = 2. * LONG as f64;
    let is_about = |wanted: f64| move |bytes: f64| (wanted..wanted + 0.5 * MIB).contains(&bytes);
    // Another site, so another thread.
    let back = browser.tab_of("127.0.0.1", "small");
    browser.wait_for_kept(&back, "the first tab", is_about(small));
    // A new tab takes the room only from one that is hidden.
    back.hide();
    let front = browser.tab();
    browser.wait_for_kept(&front, "both tabs", is_about(small + long));
    front.hide();
    // The long script's text may stay, but not its code too.
    browser.wait_for_kept(&front, "without the room", |bytes| {
        bytes >= small && bytes < small + 0.6 * long
    });
    // What is left without the second tab is the first one's: that one tidies here, and still has all of it.
    drop(front);
    browser.wait_for_kept(&back, "the first tab again", is_about(small));
}

/// So the other tests measure the room and not the bound of the process.
fn test_without_the_room_a_long_script_is_not_kept() {
    if cfg!(feature = "spidermonkey") {
        return;
    }
    let browser = Browser::new(false, 0);
    let tab = browser.tab();
    let most = browser.most_kept(&tab);
    // The text is kept, so the pages were collected, and there was no room for the function's code.
    assert!(most > LONG as f64 && is_short(most), "{most}");
}
