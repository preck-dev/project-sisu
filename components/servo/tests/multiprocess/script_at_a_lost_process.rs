// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A script is answered wherever the end of the page's content process falls: before the script
//! is sent, while it is sent, and after the process has it (issue #1483).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use servo::{JSValue, JavaScriptEvaluationError, WebView, WebViewBuilder};
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, comes_true, content_processes, kill, page, spin_for_at_most,
    wait_for_title, write_down,
};

tests![
    test_a_reused_process_id_is_listed_last,
    test_a_script_is_answered_wherever_its_process_ends,
];

/// The system gives the id of a process that has ended to a later one, Windows soon. The later
/// one is still the last in the list, which is how a test knows the process of its new tab.
fn test_a_reused_process_id_is_listed_last() {
    let list = tempfile::tempdir().expect("A directory for the list");
    for pid in [1, 2, 1] {
        write_down(list.path(), pid);
        // Apart by more than the step of the system's clock.
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(content_processes(list.path()).last(), Some(&1));
}

type Answer = Rc<RefCell<Option<Result<JSValue, JavaScriptEvaluationError>>>>;

/// Sends `script` to the page and returns where its answer will be.
fn ask(webview: &WebView, script: &str) -> Answer {
    let answer = Answer::default();
    let kept = answer.clone();
    webview.evaluate_javascript(script, move |result| *kept.borrow_mut() = Some(result));
    answer
}

fn answered(
    servo_test: &ServoTest,
    answer: &Answer,
) -> Option<Result<JSValue, JavaScriptEvaluationError>> {
    spin_for_at_most(servo_test, Duration::from_secs(10), || {
        answer.borrow().is_none()
    });
    answer.borrow().clone()
}

/// A tab with a content process of its own, and the number of that process.
fn tab(servo_test: &ServoTest, list: &PathBuf, title: &str) -> (WebView, u32) {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(page(title))
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    assert!(wait_for_title(servo_test, &webview, title));
    let process = *content_processes(list)
        .last()
        .expect("The tab should have a content process");
    (webview, process)
}

fn test_a_script_is_answered_wherever_its_process_ends() {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    let lost = Err(JavaScriptEvaluationError::InternalError);

    // Before: the process is dead when the script is sent. The constellation may know that or
    // not, so either the crash page runs the script or the answer is that the page is gone.
    // Several tabs, as the two come at the same time.
    for round in 0..5 {
        let (webview, process) = tab(&servo_test, &list, &format!("before{round}"));
        kill(process);
        let answer = answered(&servo_test, &ask(&webview, "1"));
        assert!(
            answer == Some(lost.clone()) || answer == Some(Ok(JSValue::Number(1.))),
            "before, round {round}: {answer:?}"
        );
        // The crash page has its process before the next tab gets one.
        assert!(comes_true(&servo_test, &webview, "true"), "no crash page");
    }

    // While: a stopped process reads nothing, and the script is far larger than what the
    // channel to the process holds, so it is part of the way there when the process ends.
    // Windows has no signal that stops a process.
    #[cfg(unix)]
    {
        let (webview, process) = tab(&servo_test, &list, "while");
        let stopped = std::process::Command::new("kill")
            .args(["-STOP", &process.to_string()])
            .status();
        assert!(stopped.is_ok_and(|status| status.success()));
        let answer = ask(&webview, &format!("/*{}*/ 1", "x".repeat(8 * 1024 * 1024)));
        spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
        assert_eq!(
            *answer.borrow(),
            None,
            "while: answered by a stopped process"
        );
        kill(process);
        assert_eq!(answered(&servo_test, &answer), Some(lost.clone()), "while");
        assert!(comes_true(&servo_test, &webview, "true"), "no crash page");
    }

    // After: the process has the script, which never ends.
    let (webview, process) = tab(&servo_test, &list, "after");
    let answer = ask(&webview, "for (;;) {}");
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    assert_eq!(*answer.borrow(), None);
    kill(process);
    assert_eq!(answered(&servo_test, &answer), Some(lost), "after");
}
