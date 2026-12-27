// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The texts that `Date.parse` reads and refuses, on both engines (issue #1919).
//!
//! The specification fixes one format and what `toString` and `toUTCString` write; the rest is what browsers agree
//! on. Boa read none of it, so a script that gave it `2026/12/26` went on with `NaN`. The forms below are those that
//! SpiderMonkey's own tests of `Date` have (`js/src/tests/non262/Date`), with dates of ours. The fork's topic is
//! `date-forms`, with a longer list in `core/engine/tests/date_forms.rs`.

use std::ffi::CString;

use js::context::JSContext;
use js::jsval::UndefinedValue;
use js::realm::CurrentRealm;
use js::rooted;
use js::rust::{CompileOptionsWrapper, HandleObject, evaluate_script};

/// Each text, and the same time in the format of the specification (without a zone: local time).
const READ: &[(&str, &str)] = &[
    // The issue's.
    ("2026/12/26", "2026-12-26T00:00:00"),
    ("2026/12/26 10:00:00-05:00", "2026-12-26T15:00:00Z"),
    ("12/26/2026", "2026-12-26T00:00:00"),
    ("December 26, 2026 10:00:00", "2026-12-26T10:00:00"),
    ("2026-12-26 10:00:00", "2026-12-26T10:00:00"),
    ("2026-12-26T10:00:00-0500", "2026-12-26T15:00:00Z"),
    ("2026-12-26T10:00+0000", "2026-12-26T10:00:00Z"),
    // A month's name and dashes.
    ("26-Dec-2026", "2026-12-26T00:00:00"),
    ("26-Dec-26", "2026-12-26T00:00:00"),
    ("Dec-26-2026", "2026-12-26T00:00:00"),
    ("2026-Dec-26", "2026-12-26T00:00:00"),
    ("26-Dec-2026(Sat)10:11:12", "2026-12-26T10:11:12"),
    ("26-Dec-2026-04:30", "2026-12-26T04:30:00"),
    ("26-Dec-2026GMT-04:30", "2026-12-26T04:30:00Z"),
    ("26-Dec -2026", "-002026-12-26T00:00:00"),
    ("026-Dec-2026", "-002026-12-26T00:00:00"),
    // Numbers.
    ("2026-2-6", "2026-02-06T00:00:00"),
    ("1-9-26", "2026-01-09T00:00:00"),
    ("32-9-12", "2032-09-12T00:00:00"),
    ("50-09-12", "1950-09-12T00:00:00"),
    ("2026-12-26 12:34:56 AM +00:00", "2026-12-26T00:34:56Z"),
    ("2026-02-30", "2026-03-02T00:00:00Z"),
    ("2026.12.26.10:11:12", "2026-12-26T10:11:12"),
    ("12/26/2026, 10:11:12 PM", "2026-12-26T22:11:12"),
    ("0", "2000-01-01T00:00:00"),
    ("12", "2001-12-01T00:00:00"),
    ("999", "0999-01-01T00:00:00"),
    // Words.
    ("Saturday, December 26, 2026", "2026-12-26T00:00:00"),
    ("foo bar 26 Dec 2026", "2026-12-26T00:00:00"),
    ("Decfoo 26 2026", "2026-12-26T00:00:00"),
    ("26DEC2026", "2026-12-26T00:00:00"),
    ("Jan 26 2026 dec", "2026-12-26T00:00:00"),
    // Times and zones.
    ("Dec 26 2026 10:00\\u202FPM", "2026-12-26T22:00:00"),
    ("Dec 26 2026 10:11:12.7899", "2026-12-26T10:11:12.789"),
    ("Dec 26, 10:11(comment) 126", "0126-12-26T10:11:00"),
    ("Dec 26 2026 EST", "2026-12-26T05:00:00Z"),
    ("Dec 26 2026 PDT", "2026-12-26T07:00:00Z"),
    ("Dec 26 2026 00:00 z+0530", "2026-12-25T18:30:00Z"),
    ("Sat Dec 26 10:00:00 GMT-0800 2026", "2026-12-26T18:00:00Z"),
    ("26-Dec GMT-0800 -2026", "-002026-12-26T08:00:00Z"),
    ("Sat, 26 Dec -0217 10:11:12 GMT", "-000217-12-26T10:11:12Z"),
    ("2026-12-26T10:11:12.78999Z", "2026-12-26T10:11:12.789Z"),
];

const REFUSED: &[&str] = &[
    "nope",
    "Dec",
    "13",
    "5C",
    "2026-12-26T10:00+05",
    "2026-12-26T10:00 +0500",
    "2026-12-32",
    "13-09-12",
    "32-09-2026",
    "2026/13/12",
    "12/26/2026Z",
    // A year of four digits is that year, also when it is small enough for a day.
    "36-Dec-0026",
    "Dec 32 0026",
    "26-Dec-2026T10:11:12",
    "26-Dec-2026+10:11:12",
    "26-Dec-2026 Sat 10:11:12",
    "Dec 26 foo 2026",
    "foo_12",
    "Dex 26 2026",
    "Dec 26 2026 ES",
    "Dec 26 2026 13:00 pm",
    "2026-12-26 -04:30",
    "Dec 26 2026 10:00 EST-0500",
    "2026/12/26 10:11:12PST",
    "Dec 26 2026 10:11:12.",
    "2026+/12/26",
    "\\uFF202026-12-26",
    "13-Sep-275760 00:00:01 GMT",
];

/// The text of a date names the zone, and is read again. Only UTC has a name that every machine agrees on; what
/// tests run on has UTC.
const TEXT: &str = "(() => { const d = new Date(Date.UTC(2026, 11, 26, 10)); \
    return Date.parse(d.toString()) === d.getTime() && Date.parse(d.toUTCString()) === d.getTime() && \
    (d.getTimezoneOffset() !== 0 || !Intl.DateTimeFormat().resolvedOptions().timeZone.endsWith('UTC') || \
     d.toString() === 'Sat Dec 26 2026 10:00:00 GMT+0000 (Coordinated Universal Time)'); })()";

fn is_true(cx: &mut JSContext, global: HandleObject, code: &str) -> bool {
    rooted!(&in(cx) let mut value = UndefinedValue());
    let options = CompileOptionsWrapper::new(cx, CString::new("date").expect("no nul"), 1);
    if evaluate_script(cx, global, code, value.handle_mut(), options).is_err() {
        // SAFETY: a live context; the error is not wanted.
        unsafe { js::rust::wrappers2::JS_ClearPendingException(cx) };
        return false;
    }
    let value = value.get();
    value.is_boolean() && value.to_boolean()
}

fn date_forms(cx: &mut JSContext) {
    let current = CurrentRealm::assert(cx).global().get();
    rooted!(&in(cx) let global = current);
    let mut failed = Vec::new();
    for (text, same) in READ {
        // `NaN` is not equal to itself, so both have to be dates.
        let code = format!("Date.parse('{text}') === new Date('{same}').getTime()");
        if !is_true(cx, global.handle(), &code) {
            failed.push(format!("{text}: not {same}"));
        }
    }
    for text in REFUSED {
        if !is_true(cx, global.handle(), &format!("isNaN(new Date('{text}'))")) {
            failed.push(format!("{text}: read"));
        }
    }
    if !is_true(cx, global.handle(), TEXT) {
        failed.push("the text of a date".to_owned());
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn the_date_forms_that_browsers_read() {
    preck_js_check::run(date_forms);
}
