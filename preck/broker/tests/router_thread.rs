// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! F31 (issue #511): the router that reads the answers of one content process ends with the
//! process, and never waits for itself.
//!
//! Dropping a `RouterProxy` waits for the router's thread to answer. A route of that router that
//! owned the process's answers would be their last owner when the record is dropped first (the
//! process ended while a fetch or an upload was in flight), and the thread would wait for itself
//! for ever. Found by the second review of #514 (round 4).
//!
//! This test is a program of its own: it counts the threads and the descriptors of the whole
//! program, so no other test may run in it.

#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{BodyChunkRequest, BodySource, Referrer, RequestBody, RequestBuilder};
use net_traits::{CoreResourceMsg, FetchChannels};
use preck_broker::{Answers, ProcessRecord, resource};
use servo_base::generic_channel::proxy_ipc_sender;
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

/// The threads of this program whose name starts so, each with its directory in `/proc`.
fn threads_named(prefix: &str) -> Vec<(String, PathBuf)> {
    std::fs::read_dir("/proc/self/task")
        .expect("the threads")
        .filter_map(Result::ok)
        .filter_map(|task| {
            let name = std::fs::read_to_string(task.path().join("comm")).ok()?;
            name.starts_with(prefix)
                .then(|| (name.trim_end().to_owned(), task.path()))
        })
        .collect()
}

/// The threads of this program that are the router of a `RouterProxy`, without the one of
/// `ipc_channel::router::ROUTER`, which never ends.
fn router_threads() -> usize {
    threads_named("router-proxy").len().saturating_sub(1)
}

/// What the open descriptors of this program are: the number of each, and what it is a
/// descriptor of. The one that reads the list is among them.
fn descriptor_names() -> Vec<String> {
    let mut names: Vec<(u32, String)> = std::fs::read_dir("/proc/self/fd")
        .expect("the descriptors")
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let number = entry.file_name().to_str()?.parse().ok()?;
            let of = std::fs::read_link(entry.path()).unwrap_or_default();
            Some((number, of.display().to_string()))
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|(number, of)| format!("{number} -> {of}"))
        .collect()
}

fn descriptors() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .expect("the descriptors")
        .count()
}

/// How long each wait lasts at most: enough for a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < PATIENCE,
            "waited for {what} for {PATIENCE:?}: {} router threads, {} descriptors: {}",
            router_threads(),
            descriptors(),
            descriptor_names().join(", ")
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// The state of a thread, and what it waits for in the kernel.
fn what_it_does((name, task): &(String, PathBuf)) -> String {
    let stat = std::fs::read_to_string(task.join("stat")).unwrap_or_default();
    // The state is the first field after the name, which stands in brackets.
    let state = stat
        .rsplit_once(") ")
        .and_then(|(_, rest)| rest.split(' ').next())
        .unwrap_or("gone");
    let wchan = std::fs::read_to_string(task.join("wchan")).unwrap_or_default();
    format!("{name}: state {state}, wchan {wchan}")
}

/// Waits until as many descriptors are open as `at_start`, which names them.
fn wait_for_the_descriptors(at_start: &[String]) {
    wait_until(
        &format!(
            "the descriptors to be closed (at the start: {})",
            at_start.join(", ")
        ),
        || descriptors() == at_start.len(),
    );
}

/// Waits for the router to end. If it does not, says which of three things happened: something
/// still holds the answers, the thread that ends the router is stuck, or nothing asked the
/// router to end.
fn wait_for_the_router_to_end(what: &str, answers: &Weak<Answers>) {
    let start = Instant::now();
    while router_threads() != 0 {
        if start.elapsed() >= PATIENCE {
            let alive = answers.upgrade().is_some();
            let enders = threads_named("Gate:end:");
            let threads: Vec<String> = threads_named("router-proxy")
                .iter()
                .chain(&enders)
                .map(what_it_does)
                .collect();
            panic!(
                "waited for {what} for {PATIENCE:?}: the answers are {}, {} Gate:end threads, \
                 {} descriptors: {}; {}",
                if alive { "still alive" } else { "gone" },
                enders.len(),
                descriptors(),
                descriptor_names().join(", "),
                threads.join("; ")
            );
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// Waits for the router of the process to be counted. A thread gives itself its name once it
/// runs, so it may not be found by name at the moment it is made.
fn wait_for_the_router() {
    wait_until("the process to have a router", || router_threads() == 1);
}

/// A request whose body is streamed and that has been redirected once: the router of the process
/// reads the stream that the network writes into, which is the body that is returned.
fn redirected_body(
    record: &Arc<ProcessRecord>,
) -> (RequestBody, ipc_channel::ipc::IpcReceiver<BodyChunkRequest>) {
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    record.hold_url(&own);
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &own);
    let (stream, process_side) =
        ipc_channel::ipc::channel::<BodyChunkRequest>().expect("a channel");
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(own.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(own.origin())
    .body(Some(RequestBody::new(stream, BodySource::Object, None)));
    let Some(CoreResourceMsg::Fetch(builder, _)) = resource::rule(
        record,
        CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch),
    ) else {
        panic!("a request for the process's own origin is passed on");
    };
    let mut body = builder.body.expect("the body is still there");
    assert!(body.extract_source());
    let BodyChunkRequest::Extract(next) = process_side
        .try_recv_timeout(Duration::from_secs(10))
        .expect("the process gets Extract(receiver)")
    else {
        panic!("what arrived is not Extract");
    };
    (body, next)
}

#[test]
fn check_f31_the_router_of_a_process_ends_with_it_and_never_waits_for_itself() {
    opts::initialize_options(Opts {
        multiprocess: true,
        ..Opts::default()
    });
    // The router that the whole program shares: the callback that the network answers a prefetch
    // into is read there. It is made first, and waited for, as `router_threads` leaves it out.
    LazyLock::force(&ipc_channel::router::ROUTER);
    wait_until("the shared router to run", || {
        threads_named("router-proxy").len() == 1
    });
    // Counted before anything of a process is made, and each later count is waited for. A count
    // taken after the warm-up can be one too high: the network's answer to a prefetch, which
    // nobody sends here, is read on the shared router, which closes its end some time after the
    // sender is dropped, and no thread ends that could be waited for (#2022).
    let at_start = descriptor_names();

    // Once, in the order that was always right (the sender first), to see that a process leaves
    // no descriptor behind.
    {
        let record = ProcessRecord::quiet("warm-up");
        let body = redirected_body(&record);
        drop(body);
        let answers = Arc::downgrade(record.answers());
        drop(record);
        wait_for_the_router_to_end("the router of the warm-up to end", &answers);
    }
    wait_for_the_descriptors(&at_start);

    // The record goes first, then the redirected body stream.
    let record = ProcessRecord::quiet("record-first-body");
    let (body, process_side) = redirected_body(&record);
    wait_for_the_router();
    let answers = Arc::downgrade(record.answers());
    drop(record);
    wait_for_the_router_to_end(
        "the router to end with the record, while the body stream is still held",
        &answers,
    );
    drop(body);
    drop(process_side);
    wait_for_the_descriptors(&at_start);

    // The record goes first, then a plain sender (a fetch callback, no body).
    let record = ProcessRecord::quiet("record-first-sender");
    let (sender, receiver) = ipc_channel::ipc::channel::<u32>().expect("a channel");
    let ours = proxy_ipc_sender(&record.answers().scope_of("resource"), sender)
        .expect("the process may have it");
    wait_for_the_router();
    let answers = Arc::downgrade(record.answers());
    drop(record);
    wait_for_the_router_to_end(
        "the router to end with the record, while the sender is still held",
        &answers,
    );
    drop(ours);
    drop(receiver);
    wait_for_the_descriptors(&at_start);

    // The last holder of the answers is a route of the process's own router: a route that has
    // the scope for a moment, while the record is dropped on another thread. Here a route that
    // keeps it, so that the order is certain.
    let record = ProcessRecord::quiet("router-is-last");
    let scope = record.answers().scope_of("resource");
    let (ours, ends) = ipc_channel::ipc::channel::<u32>().expect("a channel");
    let held = Arc::clone(&scope);
    scope.router().expect("a router").add_typed_route(
        ends,
        Box::new(move |_| {
            let _ = &held;
        }),
    );
    // Nothing is sent to the route, so nothing says that the router has taken it: the sleep gives
    // it time to. The test holds without it, as the request to add the route is in the router's
    // queue before the one to end.
    thread::sleep(Duration::from_millis(200));
    wait_for_the_router();
    drop(scope);
    let answers = Arc::downgrade(record.answers());
    drop(record);
    assert_eq!(router_threads(), 1, "the route keeps the router");
    drop(ours);
    wait_for_the_router_to_end(
        "the router to end, although its own thread let go of the answers last",
        &answers,
    );
    wait_for_the_descriptors(&at_start);
}
