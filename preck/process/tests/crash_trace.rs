// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pipe of its own for the crash trace of a child (issue #2797), with real children, also
//! under this system's lockdown.

#![cfg(any(target_os = "linux", windows))]

#[path = "../test-support/probe.rs"]
mod probe;

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ipc_channel::ipc;
use preck_process::{
    ChildKind, ChildProcess, Confinement, Inherited, Launcher, Lockdown, TraceWatch,
    lockdown_for_this_system, watch_child_traces,
};

use crate::probe::{PLAIN_VARIABLE, Probe, SYSTEM_VARIABLE};

const CHILD: &str = env!("CARGO_BIN_EXE_preck-process-test-child");

/// What the watches have seen, with the kind of the child.
static SEEN: Mutex<Vec<(ChildKind, Option<String>)>> = Mutex::new(Vec::new());

fn watch(kind: ChildKind) -> TraceWatch {
    Box::new(move |line| {
        let line = line.map(|line| String::from_utf8_lossy(line).into_owned());
        let ending = line
            .as_ref()
            .is_some_and(|line| line.starts_with("preck-crash "));
        SEEN.lock().unwrap().push((kind, line));
        ending
    })
}

/// This system's lockdown, with the child told to enter it (or one that does nothing).
struct AsTheWindowDoes(Arc<dyn Lockdown>);

impl Lockdown for AsTheWindowDoes {
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> std::io::Result<()> {
        command.env(SYSTEM_VARIABLE, "1").env(PLAIN_VARIABLE, "1");
        self.0.prepare(kind, command)
    }

    fn start(
        &self,
        kind: ChildKind,
        command: &mut Command,
        inherited: &Inherited,
    ) -> std::io::Result<ChildProcess> {
        self.0.start(kind, command, inherited)
    }

    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> std::io::Result<()> {
        self.0.adopt(kind, child)
    }
}

/// A child that has done what `what` says.
fn start(kind: ChildKind, confinement: Confinement, what: &str) -> ChildProcess {
    start_and_hear(kind, confinement, what).0
}

/// As [`start`], with what the child answered.
fn start_and_hear(kind: ChildKind, confinement: Confinement, what: &str) -> (ChildProcess, String) {
    let (reply, replies) = ipc::channel::<String>().unwrap();
    let probe = Probe {
        log: PathBuf::new(),
        reply,
        end_before_started: false,
        descriptors: None,
        say: Some(what.to_owned()),
    };
    let system = lockdown_for_this_system().expect("this system has a lockdown");
    let process = Launcher::new()
        .program(Some(PathBuf::from(CHILD)))
        .lockdown(Some(Arc::new(AsTheWindowDoes(system))))
        .spawn(kind, confinement, probe)
        .expect("a child starts");
    let answer = replies.recv().expect("the child answers");
    (process, answer)
}

fn seen_of(kind: ChildKind) -> Vec<Option<String>> {
    let seen = SEEN.lock().unwrap();
    let of_kind = seen.iter().filter(|(of, _)| *of == kind);
    of_kind.map(|(_, line)| line.clone()).collect()
}

#[test]
fn only_the_pipe_for_the_trace_reaches_the_watch() {
    watch_child_traces(watch);
    for confinement in [Confinement::Open, Confinement::LockedDown] {
        SEEN.lock().unwrap().clear();

        // Its error output holds the lines of a trace: nothing sees them, and it is not ended.
        let mut forged = start(ChildKind::Content, confinement, "forged trace");
        thread::sleep(Duration::from_secs(3));
        assert!(forged.exit_status().is_none(), "{confinement:?}");
        forged.kill();
        assert_eq!(seen_of(ChildKind::Content), [None], "{confinement:?}");

        let mut said = start(ChildKind::Worker, confinement, "trace");
        // On Linux the first process ends a child that says that it crashed and stays.
        if cfg!(target_os = "linux") {
            said.wait().expect("its end");
        } else {
            thread::sleep(Duration::from_secs(1));
            said.kill();
        }
        assert_eq!(
            seen_of(ChildKind::Worker),
            [
                Some("preck-crash signal 11".to_owned()),
                Some("preck-crash end".to_owned()),
                None
            ],
            "{confinement:?}"
        );

        // Issue #2946: once taken, the pipe is not passed on and its name is gone.
        let (mut kept, answer) = start_and_hear(ChildKind::Content, confinement, "trace pipe");
        assert!(
            answer.ends_with("|named=false passed_on=false"),
            "{confinement:?}: {answer}"
        );
        kept.kill();

        // The lockdowns of these drop every descriptor that they do not know, after the pipe
        // has been taken and its name is gone. They are not started without one.
        for kind in [ChildKind::Media, ChildKind::Compiler] {
            if confinement == Confinement::Open {
                continue;
            }
            SEEN.lock().unwrap().clear();
            let mut said = start(kind, confinement, "trace");
            if cfg!(target_os = "linux") {
                said.wait().expect("its end");
            } else {
                thread::sleep(Duration::from_secs(1));
                said.kill();
            }
            thread::sleep(Duration::from_secs(1));
            assert_eq!(
                seen_of(kind).first(),
                Some(&Some("preck-crash signal 11".to_owned())),
                "{kind:?} {confinement:?}"
            );
        }
    }
}
