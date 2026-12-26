// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests of the Windows test token (issue #91): a child that is started under a token that cannot
//! open the first process still gets its first channel, and handles still pass between it and
//! the first process, and between it and another child. The child is the program
//! `preck-process-token-child`, started the way the engine starts servoshell's content processes,
//! with the test token named as the lockdown: it was what `--sandbox` used until issue #270,
//! and these tests are still the tests of the transport.

#![cfg(windows)]

#[path = "../test-support/token_probe.rs"]
mod token_probe;

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use ipc_channel::ipc::{self, IpcReceiver, IpcSharedMemory};
use ipc_channel::platform::broker;
use preck_process::{
    ChildKind, ChildProcess, Confinement, LARGE_SEND_LIMIT, Launcher, WindowsTestToken,
};

use crate::token_probe::{
    Answer, FROM_THE_CHILD, FROM_THE_FIRST_PROCESS, OTHER_RIGHTS, PeerMessage, Report, TokenProbe,
    WAITING, many_bytes,
};

const CHILD: &str = env!("CARGO_BIN_EXE_preck-process-token-child");

/// Windows' error code for "access is denied".
const ACCESS_DENIED: u32 = 5;

/// How long a test waits for a child to say something. A test that waited for ever would hold up
/// the whole run.
const PATIENCE: Duration = Duration::from_secs(60);

/// A launcher with the test token. Until issue #270 it was the lockdown that the build has for
/// Windows; now `--sandbox` is pieces of the Windows lockdown, so the token is named here.
fn launcher() -> Launcher {
    Launcher::new()
        .program(Some(PathBuf::from(CHILD)))
        .lockdown(Some(Arc::new(WindowsTestToken)))
}

fn next(reports: &IpcReceiver<Report>, children: &mut [&mut ChildProcess]) -> Report {
    match reports.try_recv_timeout(PATIENCE) {
        Ok(report) => report,
        Err(error) => {
            for child in children {
                child.kill();
            }
            panic!("a child did not report within {PATIENCE:?}: {error:?}");
        },
    }
}

/// The first report of a child: how it runs.
struct Token {
    /// The integrity level of the child's token.
    level: u32,
    /// What came of opening this process to duplicate handles: an error code, or `None` if it
    /// opened.
    open_to_duplicate: Option<u32>,
    /// The same for each of [`OTHER_RIGHTS`].
    other_rights: Vec<Option<u32>>,
    /// What followed `--content-process` on its command line.
    reached_by: String,
}

fn token_report(reports: &IpcReceiver<Report>, child: &mut ChildProcess) -> Token {
    match next(reports, &mut [&mut *child]) {
        Report::Token {
            level,
            open_to_duplicate,
            other_rights,
            reached_by,
        } => {
            assert_eq!(other_rights.len(), OTHER_RIGHTS.len());
            Token {
                level,
                open_to_duplicate,
                other_rights,
                reached_by,
            }
        },
        _ => panic!("the child's first report is its token"),
    }
}

/// One line for each right that the child asked for on this process, for the log of the run.
fn print_rights(title: &str, token: &Token) {
    let outcome = |result: &Option<u32>| match result {
        None => "opened".to_owned(),
        Some(code) => format!("refused, error {code}"),
    };
    println!("{title} (integrity level {:#x}):", token.level);
    println!(
        "    PROCESS_DUP_HANDLE: {}",
        outcome(&token.open_to_duplicate)
    );
    for ((name, _), result) in OTHER_RIGHTS.iter().zip(&token.other_rights) {
        println!("    {name}: {}", outcome(result));
    }
}

/// Take the handles that the child sends, check them, and send handles back; then the child says
/// what it made of them.
fn exchange_handles(reports: &IpcReceiver<Report>, child: &mut ChildProcess) {
    let answer = match next(reports, &mut [&mut *child]) {
        Report::Handles {
            answer,
            memory,
            bytes,
        } => {
            assert_eq!(&*memory, FROM_THE_CHILD);
            assert_eq!(bytes, many_bytes());
            answer
        },
        _ => panic!("the child's second report is its handles"),
    };

    let (waiting_sender, waiting) = ipc::channel::<String>().unwrap();
    waiting_sender.send(WAITING.to_owned()).unwrap();
    answer
        .send(Answer {
            memory: IpcSharedMemory::from_bytes(FROM_THE_FIRST_PROCESS),
            bytes: many_bytes(),
            waiting,
        })
        .expect("the child's channel works");

    match next(reports, &mut [&mut *child]) {
        Report::Answered(outcome) => assert_eq!(outcome, "ok"),
        _ => panic!("the child's third report is what it made of the answer"),
    }
}

/// The first criterion of issue #91, for the launcher's own test child: a child under a token
/// that cannot open the first process starts, and handles pass both ways.
#[test]
fn a_child_under_the_token_cannot_open_the_first_process_and_handles_still_pass() {
    let (report, reports) = ipc::channel::<Report>().unwrap();
    let probe = TokenProbe {
        first_process: std::process::id(),
        report,
        to_peer: None,
        from_peer: None,
        burst: 0,
        never_reads: false,
        kept: None,
    };

    let mut child = launcher()
        .spawn(ChildKind::Content, Confinement::LockedDown, probe)
        .expect("a child starts under the test token");

    let token = token_report(&reports, &mut child);
    print_rights(
        "a child under the test token asks for rights on the first process",
        &token,
    );
    let level = token.level;
    assert_eq!(
        level,
        WindowsTestToken::LEVEL,
        "the child runs at low integrity"
    );
    let own_level = WindowsTestToken::level_of_this_process().unwrap();
    assert!(
        own_level > level,
        "the first process ({own_level:#x}) is above the child ({level:#x})"
    );
    assert_eq!(
        token.open_to_duplicate,
        Some(ACCESS_DENIED),
        "the child cannot open the first process to duplicate handles"
    );
    // Nor with any other right: the child cannot open the first process at all.
    for (&(name, _), result) in OTHER_RIGHTS.iter().zip(&token.other_rights) {
        assert_eq!(*result, Some(ACCESS_DENIED), "the child asked for {name}");
    }
    // The third criterion: the first channel is a handle that the child inherited, not a name
    // that it looked up.
    assert!(
        token.reached_by.starts_with("inherited:"),
        "{}",
        token.reached_by
    );

    exchange_handles(&reports, &mut child);
    child.wait();
}

/// The control: the same child without the token can open the first process. So the refusal
/// above is the token's doing, and the probe is able to say "yes".
#[test]
fn a_child_without_the_token_can_open_the_first_process() {
    let (report, reports) = ipc::channel::<Report>().unwrap();
    let probe = TokenProbe {
        first_process: std::process::id(),
        report,
        to_peer: None,
        from_peer: None,
        burst: 0,
        never_reads: false,
        kept: None,
    };

    let mut child = launcher()
        .spawn(ChildKind::Content, Confinement::Open, probe)
        .expect("a child starts");

    let token = token_report(&reports, &mut child);
    print_rights(
        "a child without the token asks for rights on the first process",
        &token,
    );
    assert_eq!(
        token.level,
        WindowsTestToken::level_of_this_process().unwrap()
    );
    assert_eq!(
        token.open_to_duplicate, None,
        "without the token the process opens"
    );
    for (&(name, _), result) in OTHER_RIGHTS.iter().zip(&token.other_rights) {
        assert_eq!(
            *result, None,
            "without the token the child asked for {name}"
        );
    }
    assert!(
        token.reached_by.starts_with("inherited:"),
        "{}",
        token.reached_by
    );

    exchange_handles(&reports, &mut child);
    child.wait();
}

/// What a handle in a message costs a child: one exchange with the first process, which copies
/// the handle out of it. The child sends the same number of messages without a handle and with
/// one, and times both; the figures are printed and not judged, because a runner's speed is not
/// ours to promise (`docs/decisions/0004-windows-transport.md` quotes a run). What is judged is
/// that every message arrives, in order.
#[test]
fn a_child_under_the_token_sends_many_messages_with_handles() {
    const COUNT: u32 = 500;
    let (report, reports) = ipc::channel::<Report>().unwrap();
    let probe = TokenProbe {
        first_process: std::process::id(),
        report,
        to_peer: None,
        from_peer: None,
        burst: COUNT,
        never_reads: false,
        kept: None,
    };

    let mut child = launcher()
        .spawn(ChildKind::Content, Confinement::LockedDown, probe)
        .expect("a child starts under the test token");
    let token = token_report(&reports, &mut child);
    assert_eq!(token.level, WindowsTestToken::LEVEL);
    assert_eq!(token.open_to_duplicate, Some(ACCESS_DENIED));
    exchange_handles(&reports, &mut child);

    let (mut plain, mut with_handle) = (0, 0);
    loop {
        match next(&reports, &mut [&mut child]) {
            Report::Plain(number) => {
                assert_eq!(number, plain);
                plain += 1;
            },
            Report::WithHandle(_sender) => with_handle += 1,
            Report::Burst {
                count,
                plain_nanos,
                with_handle_nanos,
            } => {
                assert_eq!((plain, with_handle, count), (COUNT, COUNT, COUNT));
                let each = |nanos: u64| nanos as f64 / f64::from(count) / 1000.0;
                println!(
                    "a child under the test token sent {count} messages of each kind: {:.1} \
                     microseconds each without a handle, {:.1} microseconds each with one",
                    each(plain_nanos),
                    each(with_handle_nanos)
                );
                break;
            },
            _ => panic!("a report that does not belong to the burst"),
        }
    }
    child.wait();
}

/// Two children under the token pass a channel and shared memory to each other. Neither can
/// open the other or the first process; the first process passes the handles for them.
#[test]
fn two_children_under_the_token_pass_handles_to_each_other() {
    let (to_peer, from_peer) = ipc::channel::<PeerMessage>().unwrap();
    let (one_report, one_reports) = ipc::channel::<Report>().unwrap();
    let (other_report, other_reports) = ipc::channel::<Report>().unwrap();

    let mut one = launcher()
        .spawn(
            ChildKind::Content,
            Confinement::LockedDown,
            TokenProbe {
                first_process: std::process::id(),
                report: one_report,
                to_peer: Some(to_peer),
                from_peer: None,
                burst: 0,
                never_reads: false,
                kept: None,
            },
        )
        .expect("the first child starts");
    let mut other = launcher()
        .spawn(
            ChildKind::Content,
            Confinement::LockedDown,
            TokenProbe {
                first_process: std::process::id(),
                report: other_report,
                to_peer: None,
                from_peer: Some(from_peer),
                burst: 0,
                never_reads: false,
                kept: None,
            },
        )
        .expect("the second child starts");

    for (reports, child) in [(&one_reports, &mut one), (&other_reports, &mut other)] {
        let token = token_report(reports, child);
        assert_eq!(token.level, WindowsTestToken::LEVEL);
        assert_eq!(token.open_to_duplicate, Some(ACCESS_DENIED));
        exchange_handles(reports, child);
    }

    for reports in [&other_reports, &one_reports] {
        match next(reports, &mut [&mut one, &mut other]) {
            Report::Peer(outcome) => assert_eq!(outcome, "ok"),
            _ => panic!("the last report is what came of the exchange with the other child"),
        }
    }
    one.wait();
    other.wait();
}

/// Issue #243: the first process sends a large message to a child under the token that keeps the
/// receiving end, takes nothing, and is then killed. Before, the thread that sent stayed in
/// `send` for ever, because the first process itself held the handle that kept the message's
/// channel open. Now `send` returns an error soon after the kill, and the handles that the
/// message was to take with it are closed.
#[test]
fn a_large_message_to_a_child_that_is_killed_returns_an_error() {
    /// How long the test watches the `send` wait, before it kills the child.
    const WATCHED_FOR: Duration = Duration::from_secs(2);
    /// How long `send` may take to return after the kill. The sender asks every tenth of a
    /// second whether the receiver is still there; the rest is for a busy runner.
    const NOTICED_WITHIN: Duration = Duration::from_secs(5);

    let (report, reports) = ipc::channel::<Report>().unwrap();
    let probe = TokenProbe {
        first_process: std::process::id(),
        report,
        to_peer: None,
        from_peer: None,
        burst: 0,
        never_reads: true,
        kept: None,
    };

    let mut child = launcher()
        .spawn(ChildKind::Content, Confinement::LockedDown, probe)
        .expect("a child starts under the test token");
    // The launcher gave this process a limit for a receiver that is there and takes nothing,
    // when it started its first child. This test does not wait for it: a child that has ended
    // is noticed much sooner.
    assert_eq!(broker::large_send_limit(), Some(LARGE_SEND_LIMIT));

    let token = token_report(&reports, &mut child);
    assert_eq!(token.level, WindowsTestToken::LEVEL);
    let answer = match next(&reports, &mut [&mut child]) {
        Report::Handles { answer, .. } => answer,
        _ => panic!("the child's second report is its handles"),
    };

    let (waiting_sender, waiting) = ipc::channel::<String>().unwrap();
    let (outcome_sender, outcome) = mpsc::channel();
    thread::spawn(move || {
        // The test is about a send that waits; without this one the send is queued (#1804).
        #[cfg(windows)]
        ipc_channel::platform::broker::let_sends_of_this_thread_wait();
        let result = answer.send(Answer {
            memory: IpcSharedMemory::from_bytes(FROM_THE_FIRST_PROCESS),
            bytes: many_bytes(),
            waiting,
        });
        let _ = outcome_sender.send(result.map_err(|error| format!("{error:?}")));
    });
    // The child is there and does not read: the send waits, as it does on every system.
    assert!(
        outcome.recv_timeout(WATCHED_FOR).is_err(),
        "send returned while the child held the receiving end and did not read"
    );

    let killed = Instant::now();
    child.kill();
    let result = outcome
        .recv_timeout(NOTICED_WITHIN)
        .unwrap_or_else(|_| panic!("send did not return within {NOTICED_WITHIN:?} of the kill"));
    let noticed = killed.elapsed();
    let error = result.expect_err("a message to a process that was killed is not sent");
    println!(
        "a large message to a child under the test token that was killed: send returned {} ms \
         after the kill, with: {error}",
        noticed.as_millis()
    );
    // The receiving end that the message was to take with it was taken back and closed, so its
    // channel has no receiver any more.
    assert!(
        waiting_sender.send(WAITING.to_owned()).is_err(),
        "the receiving end inside the message is still open somewhere"
    );
}

/// Issue #272: the first process holds the sending ends of two channels whose receiving ends
/// are in a child under the token, and the child is killed. Both are channels that the first
/// process made: one it made itself and sent the child the receiving end of, and the other the
/// child asked it for, got both ends of, and sent the sending end back. A small message fits
/// into a pipe and needs no reader in order to be written; so a `send` of one after the kill
/// is an error only if no other process holds the receiving end. A first process that had kept
/// a handle to an end that it made for a child would go on writing to nobody.
#[test]
fn a_small_message_to_a_child_that_is_killed_returns_an_error() {
    /// How long a `send` may go on working after the kill. Windows closes the handles of a
    /// process a moment after the call that ends it has returned; the rest is for a busy
    /// runner.
    const NOTICED_WITHIN: Duration = Duration::from_secs(5);

    let (report, reports) = ipc::channel::<Report>().unwrap();
    let (made_here, kept) = ipc::channel::<u32>().unwrap();
    let probe = TokenProbe {
        first_process: std::process::id(),
        report,
        to_peer: None,
        from_peer: None,
        burst: 0,
        never_reads: true,
        kept: Some(kept),
    };

    let mut child = launcher()
        .spawn(ChildKind::Content, Confinement::LockedDown, probe)
        .expect("a child starts under the test token");
    let token = token_report(&reports, &mut child);
    assert_eq!(token.level, WindowsTestToken::LEVEL);
    match next(&reports, &mut [&mut child]) {
        Report::Handles { .. } => {},
        _ => panic!("the child's second report is its handles"),
    }
    let asked_for = match next(&reports, &mut [&mut child]) {
        Report::Kept(sender) => sender,
        _ => panic!("the third report of a child that never reads is a sending end"),
    };

    // While the child is there, a small message is written, though the child never reads it.
    let senders = [
        ("that the first process made itself", made_here),
        ("that the child asked the first process for", asked_for),
    ];
    for (which, sender) in &senders {
        sender.send(1).unwrap_or_else(|error| {
            panic!("the channel {which}, to a child that is there: {error:?}")
        });
    }

    let killed = Instant::now();
    child.kill();
    for (which, sender) in &senders {
        let error = loop {
            match sender.send(2) {
                Err(error) => break error,
                Ok(()) => {
                    assert!(
                        killed.elapsed() < NOTICED_WITHIN,
                        "a small message on the channel {which} was still sent \
                         {NOTICED_WITHIN:?} after the child that held its receiving end was \
                         killed: another process holds that end too"
                    );
                    thread::sleep(Duration::from_millis(10));
                },
            }
        };
        println!(
            "a small message to a child under the test token that was killed, on the channel \
             {which}: an error {} ms after the kill, with: {error:?}",
            killed.elapsed().as_millis()
        );
    }
}
