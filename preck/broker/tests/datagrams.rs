// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 76: the datagram sockets that a content process asks the network for
//! (`docs/design/process-broker/2822-datagram-sockets.md`).

use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use net_traits::{CoreResourceMsg, DatagramAction, DatagramEvent, DatagramRefusal};
use preck_broker::{
    AnswerBounds, DescriptorBudget, MOST_DATAGRAM_SOCKETS, ProcessRecord, gate_answering, resource,
};
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSender, channel, lazy_callback,
};
use servo_base::id::{Index, PipelineId, PipelineNamespaceId, TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

const WAIT: Duration = Duration::from_secs(20);

/// The rules are applied to channels between processes only.
fn with_processes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
    });
}

/// A process that holds one page, its gate to the network, and the network's end.
struct Process {
    record: Arc<ProcessRecord>,
    gate: GenericSender<CoreResourceMsg>,
    network: GenericReceiver<CoreResourceMsg>,
}

fn process() -> Process {
    process_with(AnswerBounds::with_channels(1024))
}

fn process_with(bounds: AnswerBounds) -> Process {
    with_processes();
    let record = ProcessRecord::quiet_with_budget("calls", bounds, DescriptorBudget::unlimited());
    let url = ServoUrl::parse("http://own.example/").unwrap();
    record.hold_url(&url);
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &url);
    let (target, network) = channel::<CoreResourceMsg>().unwrap();
    let gate = gate_answering(
        &record,
        resource::CHANNEL,
        target,
        resource::rule,
        resource::turned_away,
    );
    Process {
        record,
        gate,
        network,
    }
}

/// A request for a socket for `page`, what the page hears of it, and its way to say more.
fn open(page: PipelineId) -> (CoreResourceMsg, crossbeam_channel::Receiver<DatagramEvent>) {
    let (sender, events) = crossbeam_channel::unbounded();
    let events_of_page = GenericCallback::new(move |event| {
        let _ = sender.send(event.expect("an event"));
    })
    .unwrap();
    let (_actions, actions) = lazy_callback::<DatagramAction>();
    let message = CoreResourceMsg::OpenDatagrams {
        page,
        ipv6: false,
        events: events_of_page,
        actions,
        unreadable_report: Default::default(),
    };
    (message, events)
}

#[test]
fn check_76_a_socket_for_a_page_that_the_process_does_not_hold_is_refused() {
    let process = process();
    let other = PipelineId {
        namespace_id: PipelineNamespaceId(76),
        index: Index::new(1).unwrap(),
    };
    let (message, events) = open(other);
    let refused = resource::check(&process.record, &message).expect_err("not its page");
    assert_eq!(refused.message, "OpenDatagrams");
    process.gate.send(message).unwrap();
    assert_eq!(
        events.recv_timeout(WAIT),
        Ok(DatagramEvent::Closed(DatagramRefusal::Broker))
    );
    assert!(process.network.try_recv().is_err());
    assert_eq!(process.record.refused(), 1);

    let (message, _events) = open(TEST_PIPELINE_ID);
    assert!(resource::check(&process.record, &message).is_ok());
}

#[test]
fn check_76_a_process_has_so_many_sockets() {
    let process = process();
    let mut held = Vec::new();
    for _ in 0..MOST_DATAGRAM_SOCKETS {
        process.gate.send(open(TEST_PIPELINE_ID).0).unwrap();
        held.push(
            process
                .network
                .try_recv_timeout(WAIT)
                .unwrap_or_else(|_| panic!("the socket was not passed on")),
        );
    }
    let (message, events) = open(TEST_PIPELINE_ID);
    process.gate.send(message).unwrap();
    assert_eq!(
        events.recv_timeout(WAIT),
        Ok(DatagramEvent::Closed(DatagramRefusal::TooManySockets))
    );
    assert!(process.network.try_recv().is_err());

    // What the network lets go gives its place back, once the router, which other tests keep
    // busy, has seen it go.
    drop(held.pop());
    let start = Instant::now();
    loop {
        process.gate.send(open(TEST_PIPELINE_ID).0).unwrap();
        if (process.network)
            .try_recv_timeout(Duration::from_millis(100))
            .is_ok()
        {
            break;
        }
        assert!(start.elapsed() < WAIT, "the place was not given back");
    }
}

#[test]
fn check_76_datagrams_are_lost_before_other_answers_are_cut() {
    let process = process_with(AnswerBounds {
        unsent_bytes: 1024 * 1024,
        large_unsent_bytes: 0,
        ..AnswerBounds::with_channels(1024)
    });
    // The page's process reads nothing for now.
    let (events_of_page, heard) = GenericCallback::<DatagramEvent>::new_blocking().unwrap();
    let (_actions, actions) = lazy_callback::<DatagramAction>();
    process
        .gate
        .send(CoreResourceMsg::OpenDatagrams {
            page: TEST_PIPELINE_ID,
            ipv6: false,
            events: events_of_page,
            actions,
            unreadable_report: Default::default(),
        })
        .unwrap();
    let Ok(CoreResourceMsg::OpenDatagrams { events, .. }) = process.network.try_recv_timeout(WAIT)
    else {
        panic!("the socket was not passed on");
    };
    let from = "93.184.216.1:3478".parse().unwrap();
    // 6 MiB, six times what may wait.
    for _ in 0..4096 {
        events
            .send(DatagramEvent::Received(from, vec![0; 1500]))
            .unwrap();
    }
    events
        .send(DatagramEvent::Closed(DatagramRefusal::Asked))
        .unwrap();

    let mut datagrams = 0;
    loop {
        let event = heard
            .try_recv_timeout(WAIT)
            .unwrap_or_else(|_| panic!("the end of the socket did not come"));
        match event {
            DatagramEvent::Received(..) => datagrams += 1,
            event => {
                assert_eq!(event, DatagramEvent::Closed(DatagramRefusal::Asked));
                break;
            },
        }
    }
    // Some came, and most of them were lost. Nothing was cut.
    assert!((1..4096).contains(&datagrams), "{datagrams}");
    assert_eq!(process.record.answers().dropped(), 0);
}

#[test]
fn check_76_a_process_that_is_gone_gets_no_socket() {
    let process = process();
    process.record.close();
    let (message, _events) = open(TEST_PIPELINE_ID);
    process.gate.send(message).unwrap();
    while let Ok(message) = process.network.try_recv_timeout(Duration::from_secs(2)) {
        assert!(!matches!(message, CoreResourceMsg::OpenDatagrams { .. }));
    }
}
