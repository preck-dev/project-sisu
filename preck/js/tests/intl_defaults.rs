// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What `Intl` on Boa tells a page where the script names no locale and no time zone (issue #516, decision
//! record 0003 section 10; `preck/js/src/boa/intl.rs`).
//!
//! The locale and the time zone are what a page can read about the person without asking, so they are the
//! host's to choose. The test shows, in one process (the choice is process-wide, so there is one test):
//!
//! 1. Until the host chooses, `Intl` says `en-US` and `UTC`, **whatever the system's locale is**.
//! 2. What the host chooses is what `Intl.DateTimeFormat`, `Intl.NumberFormat` and the locale-sensitive methods
//!    of `String`, `Number` and `Date` use, and what `resolvedOptions` says.
//! 3. A choice that is not valid is refused and the earlier one stays.
//!
//! Boa only: with the feature `spidermonkey` the engine reads the system's.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::ffi::CString;
use std::ptr;
use std::sync::{Mutex, OnceLock, mpsc};

use js::context::JSContext;
use js::dom::testing;
use js::jsapi::OnNewGlobalHookOption;
use js::jsval::UndefinedValue;
use js::rooted;
use js::rust::wrappers2::{JS_ClearPendingException, JS_NewGlobalObject};
use js::rust::{
    CompileOptionsWrapper, JSEngine, JSEngineHandle, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS,
    evaluate_script,
};

/// A handle to the engine, which starts once in a process.
fn engine_handle() -> JSEngineHandle {
    static HANDLE: OnceLock<Mutex<JSEngineHandle>> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let engine = JSEngine::init().expect("the engine starts once in a process");
                sender.send(engine.handle()).expect("the test is waiting");
                loop {
                    std::thread::park();
                }
            });
            Mutex::new(receiver.recv().expect("the engine thread sends a handle"))
        })
        .lock()
        .expect("the handle is not poisoned")
        .clone()
}

/// Runs each of `checks` (`true` if the engine answers as it should) in a runtime that is made now, so that it
/// has the defaults that are set now; says which one gave `false` or threw.
#[track_caller]
fn all_true(checks: &'static [(&'static str, &'static str)]) {
    testing::on_a_thread_of_its_own(move || {
        let mut runtime = Runtime::new(engine_handle());
        let cx: &mut JSContext = runtime.cx();
        let options = RealmOptions::default();
        // SAFETY: the global is rooted at once.
        rooted!(&in(cx) let global = unsafe {
            JS_NewGlobalObject(
                cx,
                &SIMPLE_GLOBAL_CLASS,
                ptr::null_mut(),
                OnNewGlobalHookOption::FireOnNewGlobalHook,
                &*options,
            )
        });
        let mut failed = Vec::new();
        for (name, code) in checks {
            rooted!(&in(cx) let mut value = UndefinedValue());
            let options = CompileOptionsWrapper::new(cx, CString::new("intl").expect("no nul"), 1);
            if evaluate_script(cx, global.handle(), code, value.handle_mut(), options).is_err() {
                // SAFETY: a live context; the error is not wanted.
                unsafe { JS_ClearPendingException(cx) };
                failed.push(format!("{name}: threw"));
            } else if !(value.get().is_boolean() && value.get().to_boolean()) {
                failed.push(format!("{name}: not true"));
            }
        }
        assert!(failed.is_empty(), "checks that failed: {failed:#?}");
        drop(runtime);
    });
}

#[test]
fn intl_tells_a_page_what_the_host_chose_and_nothing_of_the_system() {
    // The system says German. Boa's own choice would be that (`sys-locale` reads this variable first).
    // SAFETY: nothing else in this process reads or writes the environment yet: the engine and the
    // threads of the checks are started after this.
    unsafe { std::env::set_var("LC_ALL", "de_DE.UTF-8") };
    // And it is in Stockholm: Boa's own offset for `Date` would be that (on Windows the system's setting).
    // SAFETY: as above.
    unsafe { std::env::set_var("TZ", "Europe/Stockholm") };

    // The names that the first process may give to the others (issue #1932).
    let long = "a".repeat(64 * 1024);
    for name in [
        "",
        "posix/",
        "CET-1CEST,M3.5.0,M10.5.0/3",
        "Nowhere/Nothing",
        "../../etc/passwd",
        "foo/../../bar",
        &long,
    ] {
        assert_eq!(js::intl::known_time_zone(name), None, "{name:.40}");
    }
    for name in [
        "Europe/Stockholm",
        "posix/Europe/Stockholm",
        "right/Europe/Stockholm",
    ] {
        assert_eq!(
            js::intl::known_time_zone(name),
            Some("Europe/Stockholm"),
            "{name}"
        );
    }

    // 1. The host has chosen nothing.
    assert_eq!(js::intl::intl_defaults(), ("en-US".into(), "UTC".into()));
    all_true(&[
        (
            "the locale of DateTimeFormat is not the system's",
            "new Intl.DateTimeFormat().resolvedOptions().locale === 'en-US'",
        ),
        (
            "the time zone is UTC",
            "new Intl.DateTimeFormat().resolvedOptions().timeZone === 'UTC'",
        ),
        (
            "the locale of NumberFormat",
            "new Intl.NumberFormat().resolvedOptions().locale === 'en-US'",
        ),
        (
            "toLocaleString of a number",
            "(1234.5).toLocaleString() === '1,234.5'",
        ),
        (
            "the offset of Date is UTC's in January and in July",
            "new Date(Date.UTC(2026, 0, 15)).getTimezoneOffset() === 0 && \
             new Date(Date.UTC(2026, 6, 15)).getTimezoneOffset() === 0",
        ),
        (
            "toLocaleString of a date, in UTC",
            "new Date(Date.UTC(2020, 0, 15, 12)).toLocaleTimeString().startsWith('12:00:00')",
        ),
        (
            "case mapping is the language's, not the system's",
            "'I'.toLocaleLowerCase() === 'i'",
        ),
        (
            "a locale that the script names wins",
            "new Intl.NumberFormat('de-DE').format(1234.5) === '1.234,5'",
        ),
        (
            "a time zone that the script names wins",
            "new Intl.DateTimeFormat('en-US', { timeZone: 'Asia/Tokyo' }).resolvedOptions().timeZone === 'Asia/Tokyo'",
        ),
    ]);

    // 2. The host chooses Swedish and Stockholm.
    js::intl::set_intl_defaults("sv-SE", "Europe/Stockholm").expect("both are valid");
    assert_eq!(
        js::intl::intl_defaults(),
        ("sv-SE".into(), "Europe/Stockholm".into())
    );
    all_true(&[
        (
            "the locale of DateTimeFormat",
            "new Intl.DateTimeFormat().resolvedOptions().locale.startsWith('sv')",
        ),
        (
            "the time zone",
            "new Intl.DateTimeFormat().resolvedOptions().timeZone === 'Europe/Stockholm'",
        ),
        (
            "toLocaleString of a number",
            "(1234.5).toLocaleString() === '1\\u00a0234,5'",
        ),
        (
            "toLocaleTimeString: 12:00 UTC is 13:00 in Stockholm in January",
            "new Date(Date.UTC(2020, 0, 15, 12)).toLocaleTimeString() === '13:00:00'",
        ),
        (
            "and 14:00 in July",
            "new Date(Date.UTC(2020, 6, 15, 12)).toLocaleTimeString() === '14:00:00'",
        ),
        (
            "ListFormat",
            "new Intl.ListFormat().format(['a', 'b', 'c']) === 'a, b och c'",
        ),
    ]);

    // `Date` takes its offset from the same zone, whatever the system's is (issue #1932).
    js::intl::set_intl_defaults("en-US", "Europe/Stockholm").expect("both are valid");
    all_true(&[
        (
            "the offset of Date in January and in July",
            "new Date(Date.UTC(2026, 0, 15)).getTimezoneOffset() === -60 && \
             new Date(Date.UTC(2026, 6, 15)).getTimezoneOffset() === -120",
        ),
        (
            "the text of a Date",
            "new Date(Date.UTC(2026, 6, 15, 12)).toString() === \
             'Wed Jul 15 2026 14:00:00 GMT+0200 (Central European Summer Time)'",
        ),
        (
            "a local time that the clock skipped",
            "new Date(2026, 2, 29, 2, 30).getTime() === Date.UTC(2026, 2, 29, 1, 30)",
        ),
        (
            "a local time that the clock showed twice",
            "new Date(2026, 9, 25, 2, 30).getTime() === Date.UTC(2026, 9, 25, 0, 30)",
        ),
        (
            "a local time just before the change",
            "new Date(2026, 2, 29, 1, 30).getTime() === Date.UTC(2026, 2, 29, 0, 30)",
        ),
    ]);
    js::intl::set_intl_defaults("sv-SE", "Europe/Stockholm").expect("both are valid");

    // 3. A choice that is not valid is refused, and the one before stays.
    assert!(js::intl::set_intl_defaults("not a locale!", "UTC").is_err());
    assert!(js::intl::set_intl_defaults("en-US", "Mars/Olympus").is_err());
    assert_eq!(
        js::intl::intl_defaults(),
        ("sv-SE".into(), "Europe/Stockholm".into())
    );

    // The case mapping follows the choice as well.
    js::intl::set_intl_defaults("tr-TR", "Europe/Istanbul").expect("both are valid");
    all_true(&[(
        "the case mapping of Turkish",
        "'I'.toLocaleLowerCase() === '\\u0131'",
    )]);
}
