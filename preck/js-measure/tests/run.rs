// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `preck-js-measure` as the measurement scripts use it: files in, one `RESULT` line each out.
//! The same tests run on whichever engine the binary was built with (Boa by default,
//! SpiderMonkey with `--no-default-features --features spidermonkey`).

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// The directory of the scripts that the measurement runs: `docs/measurements/boa-vs-spidermonkey`.
fn measurement_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/measurements/boa-vs-spidermonkey")
}

/// A scratch directory of this test, with `files` written into it, as `(name, text)`.
fn scratch(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("js-measure-{test}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    dir
}

/// The longest that one run of the program may take. A run that does not end is a failure of the
/// test and not a hang: a program whose limit does not work would otherwise run for hours.
const RUN_LIMIT: Duration = Duration::from_secs(60);

/// Runs the program with `arguments` and gives its lines, as the fields of each line.
fn run(arguments: &[&str]) -> Vec<Vec<String>> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_preck-js-measure"))
        .args(arguments)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = stderr.read_to_end(&mut text);
        text
    });
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = stdout.read_to_end(&mut text);
        let _ = sender.send(text);
    });
    let Ok(text) = receiver.recv_timeout(RUN_LIMIT) else {
        let _ = child.kill();
        let _ = child.wait();
        panic!("the program did not end within {RUN_LIMIT:?}");
    };
    let status = child.wait().unwrap();
    assert!(
        status.success(),
        "the program failed with {status}: {}",
        String::from_utf8_lossy(&errors.join().unwrap())
    );
    String::from_utf8(text)
        .unwrap()
        .lines()
        .map(|line| line.split('\t').map(str::to_owned).collect())
        .collect()
}

fn results(lines: &[Vec<String>]) -> Vec<(String, String)> {
    lines
        .iter()
        .filter(|line| line[0] == "RESULT")
        .map(|line| (line[1].clone(), line[2].clone()))
        .collect()
}

#[test]
fn a_file_is_ok_when_it_runs_and_threw_when_it_throws_or_does_not_parse() {
    let dir = scratch(
        "outcomes",
        &[
            ("1.js", "var x = 1 + 1;"),
            ("2.js", "null.property;"),
            ("3.js", "this is not javascript"),
            (
                "4.js",
                "var y = x + 1; if (y !== 3) { throw new Error('globals are shared by the files'); }",
            ),
        ],
    );
    let files: Vec<String> = (1..=4)
        .map(|n| dir.join(format!("{n}.js")).display().to_string())
        .collect();
    let arguments: Vec<&str> = files.iter().map(String::as_str).collect();
    let lines = run(&arguments);
    assert_eq!(lines[0][0], "ENGINE");
    assert_eq!(
        results(&lines),
        [
            ("1.js", "ok"),
            ("2.js", "threw"),
            ("3.js", "threw"),
            ("4.js", "ok")
        ]
        .map(|(name, kind)| (name.to_owned(), kind.to_owned()))
    );
}

#[test]
fn a_loop_that_does_not_end_is_stopped_and_the_next_file_still_runs() {
    let dir = scratch(
        "abort",
        &[("1.js", "while (true) {}"), ("2.js", "var after = 1;")],
    );
    let first = dir.join("1.js").display().to_string();
    let second = dir.join("2.js").display().to_string();
    // The small limits are for this test; the measurement uses the defaults.
    let lines = run(&[
        "--abort-ms",
        "300",
        "--loop-limit",
        "100000",
        &first,
        &second,
    ]);
    assert_eq!(
        results(&lines),
        [("1.js", "aborted"), ("2.js", "ok")]
            .map(|(name, kind)| (name.to_owned(), kind.to_owned()))
    );
}

#[test]
fn a_short_file_is_stopped_sooner_than_the_limits_say() {
    // Two files that never end. Both are stopped by the limits, but `short.js` is called short, so
    // its limits are divided by 1000 (2 ms, or 20,000 loop turns) and `long.js` keeps the whole
    // 2 s (or 20,000,000 turns). The test compares the two times that the program itself reports
    // for the two files, not a time on its own clock against a fixed bound, so that the speed or
    // the load of the machine does not decide it: both files are slowed down by the same load. A
    // stop that does not work makes `short.js` take as long as `long.js` (or the run does not end,
    // and `RUN_LIMIT` fails it).
    let dir = scratch(
        "short",
        &[
            ("short.js", "while (true) {}"),
            ("long.js", "while (true) {}"),
        ],
    );
    let short = dir.join("short.js").display().to_string();
    let long = dir.join("long.js").display().to_string();
    let lines = run(&[
        "--abort-ms",
        "2000",
        "--loop-limit",
        "20000000",
        "--short",
        "short.js",
        "--short-divisor",
        "1000",
        &short,
        &long,
    ]);
    assert_eq!(
        results(&lines),
        [("short.js", "aborted"), ("long.js", "aborted")]
            .map(|(name, kind)| (name.to_owned(), kind.to_owned()))
    );
    let milliseconds = |name: &str| -> f64 {
        let line = lines
            .iter()
            .find(|line| line[0] == "RESULT" && line[1] == name)
            .unwrap();
        line[3].parse().unwrap()
    };
    let (short, long) = (milliseconds("short.js"), milliseconds("long.js"));
    // The limits are a thousand times apart; a quarter is asked, so that a pause of the machine in
    // the middle of the short file (up to just under a quarter of what the long one takes) does not fail it.
    assert!(
        short * 4.0 < long,
        "short.js took {short} ms and long.js {long} ms: the short file was not stopped sooner"
    );
}

#[test]
fn a_counted_file_gives_the_same_lines() {
    let dir = scratch(
        "count",
        &[("1.js", "var x = 1;"), ("2.js", "x += 1; null.property;")],
    );
    let first = dir.join("1.js").display().to_string();
    let second = dir.join("2.js").display().to_string();
    let lines = run(&[
        "--count", "2.js", "--count", "after", "--after", "x", &first, &second,
    ]);
    assert_eq!(
        results(&lines),
        [("1.js", "ok"), ("2.js", "threw"), ("after", "ok")]
            .map(|(name, kind)| (name.to_owned(), kind.to_owned()))
    );
    assert_eq!(lines.last().unwrap(), &["PRINT", "2"]);
}

#[cfg(unix)]
#[test]
fn the_last_field_is_the_processor_time_of_the_file() {
    let dir = scratch(
        "cpu",
        &[
            ("1.js", "for (var i = 0; i < 300000; i++) {}"),
            ("2.js", "var x = 1;"),
        ],
    );
    let first = dir.join("1.js").display().to_string();
    let second = dir.join("2.js").display().to_string();
    let lines = run(&[&first, &second]);
    let processor = |name: &str| -> f64 {
        let line = lines
            .iter()
            .find(|line| line[0] == "RESULT" && line[1] == name)
            .unwrap();
        assert_eq!(line.len(), 7);
        line[6].parse().unwrap()
    };
    // Of the file alone, not of the process so far.
    assert!(processor("2.js") < processor("1.js"));
}

#[test]
fn promise_jobs_are_run_after_the_file_that_made_them() {
    let dir = scratch(
        "jobs",
        &[(
            "1.js",
            "var ran = false; Promise.resolve().then(function () { ran = true; });",
        )],
    );
    let file = dir.join("1.js").display().to_string();
    let lines = run(&["--after", "String(ran)", &file]);
    let printed: Vec<&str> = lines
        .iter()
        .filter(|l| l[0] == "PRINT")
        .map(|l| l[1].as_str())
        .collect();
    assert_eq!(printed, ["true"]);
}

#[test]
fn the_shim_lets_a_script_that_uses_the_page_run_to_its_end() {
    let dir = scratch(
        "shim",
        &[(
            "1.js",
            "var el = document.createElement('div'); el.setAttribute('id', 'a'); \
             document.body.appendChild(el); \
             var n = 0; for (var p = el; p = p.parentNode;) { n++; } \
             window.addEventListener('load', function () { window.loaded = n; }); \
             setTimeout(function () { window.timer = localStorage.getItem('nothing'); }, 10); \
             if (location.href.indexOf('example.org') < 0) { throw new Error('location'); }",
        )],
    );
    let site = scratch(
        "site",
        &[("site.js", "globalThis.__site = 'https://example.org/';")],
    );
    let shim = measurement_dir().join("shim.js").display().to_string();
    let prelude = site.join("site.js").display().to_string();
    let file = dir.join("1.js").display().to_string();
    let lines = run(&[
        "--prelude",
        &prelude,
        "--prelude",
        &shim,
        "--after",
        "__drain() + ' ' + window.loaded + ' ' + window.timer",
        &file,
    ]);
    assert_eq!(
        results(&lines),
        [
            ("1.js".to_owned(), "ok".to_owned()),
            ("after".to_owned(), "ok".to_owned())
        ]
    );
    let printed: Vec<&str> = lines
        .iter()
        .filter(|l| l[0] == "PRINT")
        .map(|l| l[1].as_str())
        .collect();
    // One listener and one timer ran, without an error; the walk up the tree ended after one step.
    assert_eq!(
        printed,
        ["callbacks=2 listeners=1 timers_left=0 errors=0 1 null"]
    );
}
