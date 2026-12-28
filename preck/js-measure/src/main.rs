// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Runs JavaScript files one after another in one fresh global object, on Boa or on SpiderMonkey,
//! and prints how long each took. No page, no DOM: whatever the files need from a page comes from
//! the prelude files, which are the same text for both engines.
//!
//! ```text
//! preck-js-measure [--no-jit] [--abort-ms N] [--loop-limit N] [--recursion-limit N] [--stack-limit N]
//!                  [--error-chars N] [--prelude FILE]... [--after EXPR] [--count NAME]... FILE...
//! ```
//!
//! - `--prelude FILE`: run before the timed files, not timed (the stand-in for the page).
//! - `FILE`: a classic script, timed from the start of its compilation to the end of its running
//!   and of the promise jobs it left (`RunJobs` on SpiderMonkey, `run_jobs` on Boa).
//! - `--after EXPR`: one more timed step after the files, called `after`; its result, as text, is
//!   printed line by line as `PRINT`.
//! - `--no-jit`: SpiderMonkey with every compiler off, as Servo's preference `js_disable_jit`
//!   sets it (`DisableJitBackend`). Boa has no compiler, so the flag changes nothing there.
//! - `--abort-ms N`: SpiderMonkey stops a file that runs longer than N milliseconds (default
//!   10,000). `--loop-limit N`: Boa stops a file that runs more than N loop iterations (default
//!   10,000,000). Boa 0.22 has no way to stop on time. A file stopped by either is `aborted`.
//! - `--recursion-limit N` and `--stack-limit N` (Boa only): how deep calls may nest, and how many values
//!   the value stack may hold, before Boa throws a `RangeError`. Without them Boa's own defaults apply.
//! - `--error-chars N` (default 100): how many characters of an error are printed on the `RESULT` line.
//! - `--short NAME` (repeatable) and `--short-divisor N` (default 20): the file called NAME gets
//!   both limits divided by N. For repeating a measurement, so that a file that an earlier pass
//!   stopped on every engine is stopped again without waiting as long.
//! - `--count NAME` (repeatable): the step called NAME is run through the function `counted_step`, so that
//!   `valgrind --tool=callgrind --toggle-collect='*counted_step*'` counts the instructions of these steps and
//!   of nothing else (`docs/measurements/boa-speed/bench.py`). Without Valgrind it changes nothing.
//!
//! Output, one tab-separated line each:
//!
//! ```text
//! ENGINE  <engine>  <jit|nojit|nojit-flag-ignored>
//! RESULT  <file>  <ok|threw|aborted>  <milliseconds>  <parse milliseconds or ->  <error, 100 characters>  <processor milliseconds or ->
//! PRINT   <line>
//! ```
//!
//! The process ends with `std::process::exit` as soon as the last line is written: shutting an
//! engine down is not what is measured. Only on Windows `main` returns; its end says why.

use std::io::Write as _;
use std::time::Duration;

// Linked for the global allocator that it sets, the browser's own.
use servo_allocator as _;

#[cfg(all(feature = "boa", feature = "spidermonkey"))]
compile_error!(
    "build with one engine, not both: --features boa (the default), or --no-default-features --features spidermonkey"
);
#[cfg(not(any(feature = "boa", feature = "spidermonkey")))]
compile_error!(
    "build with one engine: --features boa (the default), or --no-default-features --features spidermonkey"
);

#[cfg(feature = "boa")]
mod boa_host;
#[cfg(feature = "spidermonkey")]
mod spidermonkey_host;

#[cfg(feature = "boa")]
use boa_host as host;
#[cfg(feature = "spidermonkey")]
use spidermonkey_host as host;

/// How a file ended.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// It ran to its end.
    Ok,
    /// It did not parse, or it threw.
    Threw,
    /// The engine stopped it at the limit.
    Aborted,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Ok => "ok",
            Kind::Threw => "threw",
            Kind::Aborted => "aborted",
        }
    }
}

/// What running one file gave.
pub struct Outcome {
    pub kind: Kind,
    pub total: Duration,
    /// Time to parse, where the engine lets it be told apart from running (Boa).
    pub parse: Option<Duration>,
    /// The error, or the value of the file as text when it was asked for.
    pub text: String,
}

/// What the command line asked for.
pub struct Config {
    pub no_jit: bool,
    pub abort_ms: u64,
    pub loop_limit: u64,
    /// Boa's limit of nested calls; `None` leaves the engine's own default (issue #495).
    pub recursion_limit: Option<usize>,
    /// Boa's limit of the size of the VM stack, in values; `None` leaves the default.
    pub stack_limit: Option<usize>,
    /// How many characters of an error are printed (default 100).
    pub error_chars: usize,
    /// Files (by name) that get the limits divided by `short_divisor`.
    pub short: Vec<String>,
    pub short_divisor: u64,
}

/// Runs `step`. A function of its own, never inlined, because Callgrind finds it by its name (`--count`).
#[inline(never)]
fn counted_step(step: impl FnOnce() -> Outcome) -> Outcome {
    step()
}

/// The processor time that all threads of this process have used so far. Unlike the clock, it does not
/// run on while another program has the processor.
#[cfg(unix)]
fn processor_time() -> Option<Duration> {
    nix::time::clock_gettime(nix::time::ClockId::CLOCK_PROCESS_CPUTIME_ID)
        .ok()
        .map(Duration::from)
}

#[cfg(not(unix))]
fn processor_time() -> Option<Duration> {
    None
}

fn read_text(path: &str) -> String {
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => {
            eprintln!("preck-js-measure: cannot read {path}: {error}");
            std::process::exit(2);
        },
    }
}

fn clean(text: &str, limit: usize) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(limit)
        .collect()
}

fn main() {
    let mut config = Config {
        no_jit: false,
        abort_ms: 10_000,
        loop_limit: 10_000_000,
        recursion_limit: None,
        stack_limit: None,
        error_chars: 100,
        short: Vec::new(),
        short_divisor: 20,
    };
    let mut preludes = Vec::new();
    let mut after = None;
    let mut files = Vec::new();
    let mut counted = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        let mut value = |name: &str| {
            args.next().unwrap_or_else(|| {
                eprintln!("preck-js-measure: {name} needs a value");
                std::process::exit(2);
            })
        };
        match argument.as_str() {
            "--no-jit" => config.no_jit = true,
            "--abort-ms" => config.abort_ms = value("--abort-ms").parse().expect("a number"),
            "--loop-limit" => config.loop_limit = value("--loop-limit").parse().expect("a number"),
            "--recursion-limit" => {
                config.recursion_limit = Some(value("--recursion-limit").parse().expect("a number"))
            },
            "--stack-limit" => {
                config.stack_limit = Some(value("--stack-limit").parse().expect("a number"))
            },
            "--error-chars" => {
                config.error_chars = value("--error-chars").parse().expect("a number")
            },
            "--short" => config.short.push(value("--short")),
            "--short-divisor" => {
                config.short_divisor = value("--short-divisor").parse().expect("a number")
            },
            "--count" => counted.push(value("--count")),
            "--prelude" => preludes.push(value("--prelude")),
            "--after" => after = Some(value("--after")),
            flag if flag.starts_with("--") => {
                eprintln!("preck-js-measure: unknown option {flag}");
                std::process::exit(2);
            },
            file => files.push(file.to_owned()),
        }
    }
    // Read everything first, so that no disk access falls between two timings.
    let preludes: Vec<(String, String)> = preludes
        .into_iter()
        .map(|path| {
            let text = read_text(&path);
            (path, text)
        })
        .collect();
    let files: Vec<(String, String)> = files
        .into_iter()
        .map(|path| {
            let text = read_text(&path);
            let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
            (name, text)
        })
        .collect();

    host::run(&config, |engine| {
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        let jit = match (config.no_jit, host::HAS_JIT) {
            (false, _) => "jit",
            (true, true) => "nojit",
            (true, false) => "nojit-flag-ignored",
        };
        let _ = writeln!(out, "ENGINE\t{}\t{jit}", host::NAME);
        for (path, text) in &preludes {
            let outcome = engine.eval("prelude", text, false);
            if outcome.kind != Kind::Ok {
                eprintln!(
                    "preck-js-measure: the prelude {path} failed: {}",
                    outcome.text
                );
                std::process::exit(2);
            }
        }
        let mut step = |name: &str, text: &str, want_value: bool| {
            // A file that an earlier pass stopped on every engine is stopped sooner: it is known not to end.
            let divisor = if config.short.iter().any(|short| short == name) {
                config.short_divisor.max(1)
            } else {
                1
            };
            engine.set_limit_divisor(divisor);
            let cpu_before = processor_time();
            let outcome = if counted.iter().any(|count| count == name) {
                counted_step(|| engine.eval(name, text, want_value))
            } else {
                engine.eval(name, text, want_value)
            };
            let milliseconds = |time: Option<Duration>| {
                time.map_or_else(
                    || "-".to_owned(),
                    |d| format!("{:.3}", d.as_secs_f64() * 1000.0),
                )
            };
            let cpu = milliseconds(
                processor_time()
                    .zip(cpu_before)
                    .map(|(after, before)| after.saturating_sub(before)),
            );
            let parse = milliseconds(outcome.parse);
            let error = if want_value || outcome.kind == Kind::Ok {
                String::new()
            } else {
                clean(&outcome.text, config.error_chars)
            };
            let _ = writeln!(
                out,
                "RESULT\t{name}\t{}\t{:.3}\t{parse}\t{error}\t{cpu}",
                outcome.kind.name(),
                outcome.total.as_secs_f64() * 1000.0
            );
            if want_value {
                for line in outcome.text.lines() {
                    let _ = writeln!(out, "PRINT\t{}", clean(line, 400));
                }
            }
            let _ = out.flush();
        };
        for (name, text) in &files {
            step(name, text, false);
        }
        if let Some(expression) = &after {
            step("after", expression, true);
        }
    });
    // On Windows `exit` ends the process without the C library's handlers, and one of them writes the counts of a
    // build with `-Cprofile-generate` (rust-lang/rust#77553). Returning runs them.
    if !cfg!(windows) {
        std::process::exit(0);
    }
}
