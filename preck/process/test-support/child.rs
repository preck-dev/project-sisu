// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The program that the tests of `preck-process` name as a child. It is what servoshell is to the
//! engine: a program that does one thing first, which is to enter as a child.

mod descriptors;
mod probe;
mod say;

use std::process::exit;
use std::thread;
use std::time::{Duration, Instant};

use preck_process::{
    Bootstrap, CONTENT_PROCESS_ARGUMENT, Lockdown, enter_with, lockdown_for_this_system,
};

use crate::probe::{
    PLAIN_VARIABLE, PlainLockdown, Probe, RecordingLockdown, START_THREADS, SYSTEM_VARIABLE,
    WRITE_ON,
};

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (Some(flag), Some(token)) = (arguments.next(), arguments.next()) else {
        eprintln!("usage: preck-process-test-child {CONTENT_PROCESS_ARGUMENT} <token>");
        exit(2);
    };
    if flag != CONTENT_PROCESS_ARGUMENT {
        eprintln!("not a child: {flag}");
        exit(2);
    }

    let lockdown = RecordingLockdown::in_child();
    // A test that starts this program as a compiler gives it the compiler's own lockdown,
    // which tells the child of itself through these variables.
    let of_the_system = (std::env::var_os("PRECK_COMPILER_MAX_MEMORY").is_some() ||
        (cfg!(windows) && std::env::var_os("PRECK_WINDOWS_LOCKDOWN").is_some()) ||
        std::env::var_os(SYSTEM_VARIABLE).is_some())
    .then(lockdown_for_this_system)
    .flatten();
    let lockdown: Option<&dyn Lockdown> = if let Some(lockdown) = &of_the_system {
        Some(lockdown.as_ref())
    } else if std::env::var_os(PLAIN_VARIABLE).is_some() {
        Some(&PlainLockdown)
    } else {
        lockdown.as_ref().map(|l| l as &dyn Lockdown)
    };
    say::keep_trace_pipe();
    let bootstrap = match enter_with::<Probe>(token, lockdown) {
        Ok(bootstrap) => bootstrap,
        Err(error) => {
            eprintln!("could not enter: {error}");
            exit(1);
        },
    };
    let kind = bootstrap.kind();
    if bootstrap.payload().end_before_started {
        exit(3);
    }
    if bootstrap.payload().say.as_deref() == Some(WRITE_ON) {
        write_on(bootstrap);
        return;
    }
    let probe = bootstrap.started().expect("the launcher is still there");
    if probe.say.as_deref() == Some(START_THREADS) {
        start_threads(probe);
        return;
    }

    // A child under the Linux lockdown has no `/proc` to ask.
    let name = std::env::current_exe()
        .ok()
        .and_then(|program| Some(program.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_default();
    // The test about descriptors in flight (F37) asks the child to fill sockets with them, or to
    // try to send one, and to say what it was given.
    let descriptors = descriptors::report(probe.descriptors.as_deref());
    if let Some(what) = &probe.say {
        let (report, stay) = say::say(what);
        probe
            .reply
            .send(format!("kind={kind:?} program={name}|{report}"))
            .expect("the test is still there");
        if stay {
            // The test ends it.
            std::thread::sleep(std::time::Duration::from_secs(120));
        }
        return;
    }
    probe
        .reply
        .send(format!(
            "kind={kind:?} program={name}{}",
            descriptors.as_deref().unwrap_or_default()
        ))
        .expect("the test is still there");
    if descriptors.is_some() {
        // What was put in flight stays there until the process ends: the test ends it.
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

/// Try to start 64 threads that stay, tell the test how many there are, and stay until the test
/// ends this process.
fn start_threads(probe: Probe) {
    let started = (0..64)
        .filter(|_| {
            thread::Builder::new()
                .stack_size(64 << 10)
                .spawn(|| thread::sleep(Duration::from_secs(120)))
                .is_ok()
        })
        .count();
    probe
        .reply
        .send(format!("{started} threads started"))
        .expect("the test is still there");
    thread::sleep(Duration::from_secs(120));
}

/// Say that this child has started, then go on writing to the launcher until that fails, tell
/// the test, and stay until the test ends this process.
fn write_on(bootstrap: Bootstrap<Probe>) {
    let (probe, mut write) = bootstrap
        .started_and_write_on()
        .expect("the launcher is still there");
    let since = Instant::now();
    // The first may get through before the launcher has let its end go.
    let outcome = loop {
        if write().is_err() {
            break "refused";
        }
        if since.elapsed() > Duration::from_secs(10) {
            break "still read";
        }
        thread::sleep(Duration::from_millis(10));
    };
    probe
        .reply
        .send(outcome.to_owned())
        .expect("the test is still there");
    thread::sleep(Duration::from_secs(120));
}
