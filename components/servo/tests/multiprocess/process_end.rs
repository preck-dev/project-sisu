// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The end of a content process (issue #844).

use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use servo::{JSValue, JavaScriptEvaluationError, LoadStatus, Preferences, WebView, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, content_processes, page, spin_for_at_most, wait_for_title,
};

tests![
    test_a_content_process_of_a_removed_frame_is_ended_and_no_tab_crashes,
    test_a_content_process_busy_with_unload_ends_by_itself,
    test_a_page_that_is_refused_all_the_time_does_not_end_its_process,
    test_a_content_process_that_breaks_the_rules_is_ended_and_its_tab_loads_again,
];

/// Issue #1305: a process that breaks the rules 1,000 times is ended, its tab shows the crash
/// page, and loading the tab again gives it a new process. The other tab goes on.
fn test_a_content_process_that_breaks_the_rules_is_ended_and_its_tab_loads_again() {
    // `ServoTestUtils` is how the page gets an honest engine to break a rule.
    let tabs = TwoTabs::open_with("", |preferences| {
        preferences.dom_servo_helpers_enabled = true;
    });
    let tab_a = tabs.tab_a.clone().expect("tab A is open");
    let broke = evaluate_javascript(
        &tabs.servo_test,
        tab_a.clone(),
        "ServoTestUtils.speakForAnotherPage(2000)",
    );
    // The answer comes from the process that has just broken the rules, which is not listened to
    // any more (issue #1334), so it can be lost.
    assert!(
        matches!(
            broke,
            Ok(JSValue::Undefined) | Err(JavaScriptEvaluationError::InternalError)
        ),
        "{broke:?}"
    );
    assert!(
        !spin_for_at_most(&tabs.servo_test, Duration::from_secs(60), || {
            is_running(tabs.process_a) || tabs.delegate_a.crashes.get() == 0
        }),
        "the process was not ended"
    );

    // The embedder is told of the crash before the crash page is there, and what is asked of
    // the tab in between can be lost: a reload ends the crash page's load and leaves no page.
    assert!(
        !spin_for_at_most(&tabs.servo_test, Duration::from_secs(10), || {
            evaluate_javascript(
                &tabs.servo_test,
                tab_a.clone(),
                "document.body.textContent.includes('Servo crashed!')",
            ) != Ok(JSValue::Boolean(true))
        }),
        "the crash page did not come"
    );

    tab_a.load(page("tab A again"));
    assert!(wait_for_title(&tabs.servo_test, &tab_a, "tab A again"));
    assert_eq!(tabs.delegate_a.crashes.get(), 1);
    tabs.tab_b_goes_on();
}

/// Whether the system still has a process `pid`. One that ended and has not been collected counts.
pub(crate) fn is_running(pid: u32) -> bool {
    #[cfg(unix)]
    {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .output()
            .expect("`kill` should run")
            .status
            .success()
    }
    #[cfg(windows)]
    {
        let found = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .expect("`tasklist` should run")
            .stdout;
        String::from_utf8_lossy(&found)
            .split_whitespace()
            .any(|word| word == pid.to_string())
    }
}

/// Two tabs, each in a content process of its own: one that shows `page_a`, and one that goes on.
struct TwoTabs {
    servo_test: ServoTest,
    delegate_a: Rc<WebViewDelegateImpl>,
    tab_a: Option<WebView>,
    process_a: u32,
    delegate_b: Rc<WebViewDelegateImpl>,
    tab_b: WebView,
}

impl TwoTabs {
    fn open(page_a: &str) -> TwoTabs {
        TwoTabs::open_with(page_a, |_| {})
    }

    fn open_with(page_a: &str, set: impl FnOnce(&mut Preferences)) -> TwoTabs {
        let list = PathBuf::from(
            std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
                .expect("The test program should have been started with a list of processes"),
        );
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = true;
            opts.hard_fail = false;
            let mut preferences = Preferences::default();
            preferences.network_proxy_mode = "none".into();
            set(&mut preferences);
            builder.opts(opts).preferences(preferences)
        });
        let open = |url: Url| {
            let delegate = Rc::new(WebViewDelegateImpl::default());
            let webview =
                WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
                    .url(url)
                    .delegate(delegate.clone())
                    .build();
            (delegate, webview)
        };

        let (delegate_b, tab_b) = open(page("tab B"));
        assert!(wait_for_title(&servo_test, &tab_b, "tab B"));
        let before = content_processes(&list);
        let url = Url::parse(&format!("data:text/html,<title>tab A</title>{page_a}"))
            .expect("The URL of the page should be valid");
        let (delegate_a, tab_a) = open(url);
        assert!(
            !spin_for_at_most(&servo_test, Duration::from_secs(10), || {
                tab_a.load_status() != LoadStatus::Complete
            }),
            "tab A should load"
        );
        let after = content_processes(&list);
        assert!(after.len() > before.len(), "{before:?} then {after:?}");
        let process_a = *after.last().expect("Tab A should have a content process");

        TwoTabs {
            servo_test,
            delegate_a,
            tab_a: Some(tab_a),
            process_a,
            delegate_b,
            tab_b,
        }
    }

    /// Close tab A and wait until its process is gone. Returns how long that took.
    fn close_a(&mut self) -> Duration {
        let start = Instant::now();
        drop(self.tab_a.take());
        let process = self.process_a;
        assert!(
            !spin_for_at_most(&self.servo_test, Duration::from_secs(60), || {
                is_running(process)
            }),
            "the process of the closed tab is still there"
        );
        start.elapsed()
    }

    fn tab_b_goes_on(&self) {
        let result = evaluate_javascript(&self.servo_test, self.tab_b.clone(), "document.title");
        assert_eq!(result, Ok(JSValue::String("tab B".into())));
        assert_eq!(self.delegate_b.crashes.get(), 0);
    }
}

/// Issue #844: the process of a removed frame whose script never returns is told to end, does not,
/// and is ended. The tab that had the frame, which stays open, shows no crash page. (The script of
/// a closed tab is ended by the engine after 3 seconds, issue #855; that of a removed frame is not.)
fn test_a_content_process_of_a_removed_frame_is_ended_and_no_tab_crashes() {
    // A `data:` URL has no site, so the frame has a process of its own, started after the tab's.
    let tabs = TwoTabs::open(
        "<iframe src='data:text/html,<script>setTimeout(() => { for (;;) {} }, 500)</script>'>\
         </iframe>",
    );
    let frame_process = tabs.process_a;
    spin_for_at_most(&tabs.servo_test, Duration::from_secs(2), || true);
    let tab_a = tabs.tab_a.clone().expect("tab A is open");
    let removed = evaluate_javascript(
        &tabs.servo_test,
        tab_a.clone(),
        "document.querySelector('iframe').remove()",
    );
    assert_eq!(removed, Ok(JSValue::Undefined));
    let start = Instant::now();
    assert!(
        !spin_for_at_most(&tabs.servo_test, Duration::from_secs(60), || {
            is_running(frame_process)
        }),
        "the process of the removed frame is still there"
    );
    let took = start.elapsed();
    println!("A process that ignores its end was gone after {took:?}");
    assert!(
        took >= Duration::from_secs(25),
        "it had {took:?} to end by itself"
    );
    // The constellation hears of the lost process after it is gone.
    spin_for_at_most(&tabs.servo_test, Duration::from_secs(2), || true);
    assert_eq!(tabs.delegate_a.crashes.get(), 0);
    let result = evaluate_javascript(&tabs.servo_test, tab_a, "document.title");
    assert_eq!(result, Ok(JSValue::String("tab A".into())));
    tabs.tab_b_goes_on();
}

/// Issue #844: a process whose page is busy with `unload` when its tab is closed is left to end
/// by itself. The engine ends the scripts of a closed tab after 3 seconds (issue #855), so the
/// `unload` here takes less.
fn test_a_content_process_busy_with_unload_ends_by_itself() {
    let mut tabs = TwoTabs::open(
        "<script>onunload = () => { const until = Date.now() + 2000; \
         while (Date.now() < until) {} }</script>",
    );
    let took = tabs.close_a();
    println!("A process with 2 seconds of `unload` was gone after {took:?}");
    assert!(
        took >= Duration::from_secs(2),
        "`unload` did not run to its end: {took:?}"
    );
    assert!(took < Duration::from_secs(25), "it was {took:?}");
    tabs.tab_b_goes_on();
}

/// Issue #844: a page that asks for ever for what it may not is refused, and its process, which it
/// shares with other pages of its site, is not ended for that.
fn test_a_page_that_is_refused_all_the_time_does_not_end_its_process() {
    let tabs = TwoTabs::open(
        "<script>setInterval(() => { for (let i = 0; i < 200; i++) \
         fetch('file:///preck-no-such-file').catch(() => {}); }, 100)</script>",
    );
    assert!(
        spin_for_at_most(&tabs.servo_test, Duration::from_secs(20), || {
            tabs.delegate_a.crashes.get() == 0
        }),
        "the process of a page that is only refused was ended"
    );
    assert!(is_running(tabs.process_a));
    let tab_a = tabs.tab_a.as_ref().expect("tab A is open");
    assert!(wait_for_title(&tabs.servo_test, tab_a, "tab A"));
    tabs.tab_b_goes_on();
}
