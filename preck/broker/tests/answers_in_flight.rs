// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 39: what an answer carries is counted until the process has taken it (#532). The bounds
//! here are small; the engine's are far above what a page has unread.

#![cfg(target_os = "linux")]

use std::sync::{Arc, Once};
use std::thread;
use std::time::{Duration, Instant};

use ipc_channel::ipc::{self, IpcReceiver, IpcSender};
use ipc_channel::platform::OsIpcSender;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{BodyChunkRequest, BodySource, Referrer, RequestBody, RequestBuilder};
use net_traits::{CoreResourceMsg, FetchChannels};
use preck_broker::{AnswerBounds, DescriptorBudget, ProcessRecord, ProcessSender, resource};
use preck_media::MediaChannels;
use preck_wasm_requests::CompilerChannels;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{
    GenericSender, GenericSharedMemory, channel, measure_answer, proxy_ipc_sender, use_ipc,
};
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_config::opts::{self, Opts};
use servo_default_resources as _;
use servo_url::ServoUrl;

#[derive(Debug, Deserialize, Serialize)]
enum Sent {
    Regions(Vec<GenericSharedMemory>),
    Bytes(Vec<u8>),
    Channel(GenericSender<u8>),
}

fn ipc_channels() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
    });
    assert!(use_ipc(), "the channels are between processes");
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "waited for {what} for 30 seconds"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// Long enough for a writer that does not wait to have written everything.
fn a_while() {
    thread::sleep(Duration::from_millis(200));
}

/// A process with at most `in_flight` descriptors unread, three quarters of them in answers.
fn process(in_flight: usize, budget: &Arc<DescriptorBudget>) -> Arc<ProcessRecord> {
    ipc_channels();
    ProcessRecord::quiet_with_budget(
        "process",
        AnswerBounds {
            in_flight,
            ..AnswerBounds::default()
        },
        Arc::clone(budget),
    )
}

/// A sender that the first process answers into, and what the process reads.
fn answered(record: &Arc<ProcessRecord>) -> (IpcSender<Sent>, IpcReceiver<Sent>) {
    let (theirs, unread) = ipc::channel::<Sent>().expect("a channel");
    let ours = proxy_ipc_sender(&record.answers().scope_of("test"), theirs).expect("admitted");
    (ours, unread)
}

fn regions(count: usize) -> Sent {
    Sent::Regions(vec![GenericSharedMemory::from_byte(1, 10); count])
}

fn read_regions(unread: &IpcReceiver<Sent>, answers: usize) {
    for _ in 0..answers {
        assert!(matches!(unread.recv(), Ok(Sent::Regions(_))));
    }
}

#[test]
fn check_39_what_an_answer_carries_is_counted_until_it_is_taken() {
    let budget = DescriptorBudget::unlimited();
    let record = process(256, &budget);
    let answers = record.answers();
    let (ours, unread) = answered(&record);
    ours.send(regions(3)).expect("sent");
    let (sender, _receiver) = channel::<u8>().expect("a channel");
    let (other, unread_other) = answered(&record);
    other.send(Sent::Channel(sender)).expect("sent");
    // Nothing in this one is counted.
    other.send(Sent::Bytes(vec![1; 10])).expect("sent");
    wait_until("all to be written", || answers.written() == 3);
    a_while();
    assert_eq!(answers.in_flight(), 4);
    assert_eq!(answers.in_flight_bytes(), 30);
    assert_eq!(budget.in_flight(), 4);

    // The sender is held until what is in it has been taken.
    drop((ours, other));
    a_while();
    assert_eq!(answers.open_channels(), 2);

    read_regions(&unread, 1);
    // The counts of the process and of all processes are given back one after the other.
    wait_until("its regions to be given back", || {
        answers.in_flight() == 1 && answers.in_flight_bytes() == 0
    });
    assert!(matches!(unread_other.recv(), Ok(Sent::Channel(_))));
    assert!(matches!(unread_other.recv(), Ok(Sent::Bytes(_))));
    wait_until("all to be given back", || {
        answers.in_flight() == 0 && answers.open_channels() == 0 && budget.in_flight() == 0
    });
    assert_eq!(budget.in_flight(), 0);
    assert_eq!(answers.most_in_flight(), 4);
    assert_eq!(answers.waited(), 0);
}

#[test]
fn check_39_a_process_at_its_bound_waits_and_others_are_answered() {
    let budget = DescriptorBudget::unlimited();
    // Six descriptors for the answers.
    let record = process(8, &budget);
    let answers = record.answers();
    let channels: Vec<_> = (0..20).map(|_| answered(&record)).collect();
    for (ours, _) in &channels {
        ours.send(regions(1)).expect("sent");
    }
    wait_until("the writer to wait", || answers.waited() > 0);
    a_while();
    assert_eq!(answers.written(), 6);
    assert_eq!(answers.in_flight(), 6);

    let other = process(8, &budget);
    let (ours, unread) = answered(&other);
    ours.send(regions(1)).expect("sent");
    read_regions(&unread, 1);

    // Nothing was dropped.
    for (_, unread) in &channels {
        read_regions(unread, 1);
    }
    // What is read may not be counted yet, so the writes are waited for too.
    wait_until("all to be written and given back", || {
        answers.written() == 20 && budget.in_flight() == 0
    });
    assert_eq!(answers.dropped(), 0);
    assert_eq!(answers.most_in_flight(), 6);
}

#[test]
fn check_39_all_processes_together_have_a_total_and_one_that_reads_is_answered() {
    // 100 descriptors in flight for all processes together.
    let budget = DescriptorBudget::for_limit(400);
    assert_eq!(budget.most_in_flight(), 100);
    let full = process(256, &budget);
    let (ours, _unread) = answered(&full);
    for _ in 0..4 {
        ours.send(regions(30)).expect("sent");
    }
    wait_until("the writer to wait", || full.answers().waited() > 0);
    assert_eq!(budget.in_flight(), 90);

    let record = process(256, &budget);
    let answers = record.answers();
    let (ours, unread) = answered(&record);
    for _ in 0..4 {
        ours.send(regions(20)).expect("sent");
    }
    // The first is written whatever the total; the next waits for it to be taken.
    wait_until("the writer to wait", || answers.waited() > 0);
    a_while();
    assert_eq!(answers.written(), 1);
    read_regions(&unread, 4);
    wait_until("all to be written and given back", || {
        answers.written() == 4 && answers.in_flight() == 0 && budget.in_flight() == 90
    });
    assert_eq!(answers.dropped(), 0);
    assert_eq!(budget.in_flight(), 90);
}

/// A message larger than one fragment sends a channel of its own, and its writer does not wait
/// for it to be read: the same broadcast to many receivers is that many descriptors.
#[test]
fn check_39_the_channel_of_a_large_message_is_counted() {
    let budget = DescriptorBudget::unlimited();
    // Twelve descriptors for the answers.
    let record = process(16, &budget);
    let answers = record.answers();
    let channels: Vec<_> = (0..20).map(|_| answered(&record)).collect();
    let size = OsIpcSender::get_max_fragment_size() + 64 * 1024;
    for (ours, _) in &channels {
        ours.send(Sent::Bytes(vec![1; size])).expect("sent");
    }
    wait_until("the writer to wait", || answers.waited() > 0);
    a_while();
    assert_eq!(answers.written(), 12);
    assert_eq!(answers.in_flight(), 12);
    for (_, unread) in &channels {
        assert!(matches!(unread.recv(), Ok(Sent::Bytes(bytes)) if bytes.len() == size));
    }
    wait_until("all to be given back", || answers.in_flight() == 0);
    assert_eq!(answers.dropped(), 0);
}

/// A port has a part of its own: a script may wait for an answer while it has not read its port.
#[test]
fn check_39_a_port_waits_alone() {
    let budget = DescriptorBudget::unlimited();
    // One descriptor for each port.
    let record = process(8, &budget);
    let answers = record.answers();
    let (port, unread_port) = channel::<Sent>().expect("a channel");
    let sender = ProcessSender::new(&record, "test-port", port);
    for _ in 0..3 {
        sender.send(regions(1)).expect("queued");
    }
    wait_until("the writer to wait", || answers.waited() > 0);
    a_while();
    assert_eq!(sender.written(), 1);

    let (ours, unread) = answered(&record);
    ours.send(regions(1)).expect("sent");
    read_regions(&unread, 1);

    for _ in 0..3 {
        assert!(matches!(unread_port.recv(), Ok(Sent::Regions(_))));
    }
    wait_until("all to be given back", || answers.in_flight() == 0);
    assert_eq!(sender.dropped(), 0);
}

/// The body stream of a request holds a sender in `Connect`, which the network writes for every
/// request whose body it streams: unread ones stop at the process's bound.
#[test]
fn check_39_a_connect_of_a_body_stream_is_counted() {
    let record = process(8, &DescriptorBudget::unlimited());
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    record.hold_url(&own);
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &own);
    let mut unread = Vec::new();
    let mut ports = Vec::new();
    // More than the bound, and fewer than the prefetches that may be under way at once: a
    // prefetch frees its place only when its callback has been dropped, which is not at once.
    for _ in 0..12 {
        let (stream, process_side) = ipc::channel::<BodyChunkRequest>().expect("a channel");
        unread.push(process_side);
        let builder = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(own.clone()).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(own.origin())
        .body(Some(RequestBody::new(stream, BodySource::Object, None)));
        let Some(CoreResourceMsg::Fetch(builder, _)) = resource::rule(
            &record,
            CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch),
        ) else {
            panic!("a request for the process's own origin is passed on");
        };
        let body = builder.body.expect("the body is still there");
        let (chunks, port) = ipc::channel().expect("a channel");
        ports.push(port);
        body.clone_stream()
            .lock()
            .as_ref()
            .expect("the stream is still there")
            .send(BodyChunkRequest::Connect(chunks))
            .expect("sent");
        // The network is done with the request.
        body.close_stream();
    }
    let answers = record.answers();
    wait_until("the writer to wait", || answers.waited() > 0);
    a_while();
    assert_eq!((answers.written(), answers.in_flight()), (6, 6));

    // Nothing was dropped: every one arrives as the process reads.
    wait_until("every stream to have its message", || {
        unread.retain(|unread| !matches!(unread.try_recv(), Ok(BodyChunkRequest::Connect(_))));
        unread.is_empty()
    });
    wait_until("all to be given back", || answers.in_flight() == 0);
}

/// The answers for a compiler and for a media process are a plain sender beside a receiver: two
/// descriptors.
#[test]
fn check_39_a_plain_sender_in_an_answer_is_counted() {
    let record = process(256, &DescriptorBudget::unlimited());
    let answers = record.answers();
    let scope = answers.scope_of("test");

    let (theirs, unread_compiler) = ipc::channel::<Option<CompilerChannels>>().expect("a channel");
    let compiler = proxy_ipc_sender(&scope, theirs).expect("admitted");
    let (plain, _plain_port) = ipc::channel().expect("a channel");
    let (_sender, receiver) = channel().expect("a channel");
    compiler.send(Some((plain, receiver))).expect("sent");
    wait_until("the first pair", || answers.written() == 1);
    wait_until("it to be counted", || answers.in_flight() == 2);

    let (theirs, unread_media) = ipc::channel::<MediaChannels>().expect("a channel");
    let media = proxy_ipc_sender(&scope, theirs).expect("admitted");
    let (plain, _plain_port) = ipc::channel().expect("a channel");
    let (_sender, receiver) = channel().expect("a channel");
    media.send(Some((plain, receiver))).expect("sent");
    wait_until("the second pair", || answers.written() == 2);
    a_while();
    assert_eq!(answers.in_flight(), 4);

    assert!(matches!(unread_compiler.recv(), Ok(Some(_))));
    assert!(matches!(unread_media.recv(), Ok(Some(_))));
    wait_until("all to be given back", || answers.in_flight() == 0);
}

/// What the process has taken is given back while small answers, which carry no descriptor, are
/// written one after another with less than the time between two looks from one to the next.
#[test]
fn check_39_what_was_taken_is_given_back_while_other_answers_go_on() {
    let record = process(256, &DescriptorBudget::unlimited());
    let answers = record.answers();
    let (ours, unread) = answered(&record);
    let (others, small) = answered(&record);
    ours.send(regions(1)).expect("sent");
    wait_until("it to be counted", || answers.in_flight() == 1);
    read_regions(&unread, 1);

    let start = Instant::now();
    while answers.in_flight() != 0 {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "not given back while other answers go on"
        );
        others.send(Sent::Bytes(vec![1])).expect("sent");
        assert!(matches!(small.recv(), Ok(Sent::Bytes(_))));
        thread::sleep(Duration::from_millis(2));
    }
}

/// What a message carries is counted whatever type holds it: nothing has to tell of itself.
#[test]
fn check_39_every_descriptor_of_an_answer_is_counted() {
    ipc_channels();
    let (plain, _plain_port) = ipc::channel::<u8>().expect("a channel");
    let (sender, _port) = channel::<u8>().expect("a channel");
    let (_other, receiver) = channel::<u8>().expect("a channel");
    let answer = (
        plain,
        sender,
        receiver,
        GenericSharedMemory::from_byte(1, 10),
    );
    // Twice: a measure leaves nothing that the next one counts.
    for _ in 0..2 {
        let measured = measure_answer(&answer);
        assert_eq!((measured.descriptors, measured.region_bytes), (4, 10));
    }
}

/// The kernel refuses the first process a send of a descriptor once its user has more in flight
/// than its limit. The children at their limit and one message more, and the answers at their
/// total, leave as much room again under it.
#[test]
fn check_39_the_total_leaves_the_first_process_room_below_its_limit() {
    for limit in [1_536, 2_048, 4_096, 5_000, 6_144, 8_192, 65_536] {
        let children = preck_process::child_limit(limit).expect("limited");
        let total = DescriptorBudget::for_limit(limit).most_in_flight() as u64;
        assert!(total > 0, "at {limit}");
        assert!(
            children + 253 + 2 * total <= limit,
            "at {limit}: the children's {children} and {total} in answers"
        );
    }
}

/// The limit of one process with the engine's own bounds (issue #2108): the answers stop at 192
/// descriptors unread and each of the two ports at 32. The first process still sends a
/// descriptor, and answers another process.
#[test]
fn check_39_one_process_has_192_in_answers_and_32_in_each_port() {
    let budget = DescriptorBudget::for_limit(8_192);
    let record = process(AnswerBounds::default().in_flight, &budget);
    let answers = record.answers();
    let (ours, unread) = answered(&record);
    for _ in 0..80 {
        ours.send(regions(3)).expect("sent");
    }
    let ports: Vec<_> = (0..2)
        .map(|_| {
            let (port, unread_port) = channel::<Sent>().expect("a channel");
            let sender = ProcessSender::new(&record, "test-port", port);
            for _ in 0..12 {
                sender.send(regions(4)).expect("queued");
            }
            (sender, unread_port)
        })
        .collect();
    wait_until("the three queues to be full", || answers.in_flight() == 256);
    a_while();
    assert_eq!(answers.in_flight(), 256);
    assert_eq!(budget.in_flight(), 256);
    assert_eq!(answers.written(), 64);
    for (sender, _) in &ports {
        assert_eq!(sender.written(), 8);
    }

    let (theirs, unread_first) = ipc::channel::<Sent>().expect("a channel");
    let (sender, _receiver) = channel::<u8>().expect("a channel");
    theirs
        .send(Sent::Channel(sender))
        .expect("the first process still sends a descriptor");
    assert!(matches!(unread_first.recv(), Ok(Sent::Channel(_))));
    let other = process(AnswerBounds::default().in_flight, &budget);
    let (others, unread_other) = answered(&other);
    others.send(regions(3)).expect("sent");
    read_regions(&unread_other, 1);

    read_regions(&unread, 80);
    for (_, unread_port) in &ports {
        for _ in 0..12 {
            assert!(matches!(unread_port.recv(), Ok(Sent::Regions(_))));
        }
    }
    wait_until("all to be given back", || {
        answers.in_flight() == 0 && budget.in_flight() == 0
    });
}

/// A process that ends while answers of its are unread and its writer waits: everything is
/// given back, and the writer stops waiting.
#[test]
fn check_39_a_process_that_ends_with_answers_unread_gives_everything_back() {
    let budget = DescriptorBudget::unlimited();
    // Six descriptors for the answers.
    let record = process(8, &budget);
    let answers = record.answers();
    let channels: Vec<_> = (0..20).map(|_| answered(&record)).collect();
    for (ours, _) in &channels {
        ours.send(regions(1)).expect("sent");
    }
    wait_until("the writer to wait", || answers.waited() > 0);
    a_while();
    assert_eq!(answers.in_flight(), 6);

    drop(channels);
    wait_until("everything to be given back", || {
        answers.written() == 20 &&
            answers.in_flight() == 0 &&
            budget.in_flight() == 0 &&
            answers.open_channels() == 0
    });
    let waited = answers.waited();
    a_while();
    assert_eq!(answers.waited(), waited);
}
