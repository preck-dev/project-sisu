// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Check 19, the media process of a content process (issue #460).

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use ipc_channel::ipc;
use preck_broker::media::{CHANNEL, MOST_MEDIA_PROCESSES, MOST_MEDIA_STARTS};
use preck_broker::{ProcessRecord, admit_media_process};
use preck_media::{MediaChannels, MediaProcessRequest, Page, ToMedia};
use servo_base::generic_channel::{CountedSender, GenericReceiver, GenericSender, channel};
use servo_base::id::ScriptEventLoopId;

const PATIENCE: Duration = Duration::from_secs(10);

/// The page with this number.
fn page(number: u32) -> Page {
    (number, NonZeroU32::MIN)
}

struct Process {
    record: Arc<ProcessRecord>,
    event_loop: ScriptEventLoopId,
    gate: GenericSender<MediaProcessRequest>,
    constellation: GenericReceiver<MediaProcessRequest>,
}

fn process() -> Process {
    let record = ProcessRecord::quiet("test");
    let event_loop = ScriptEventLoopId::new();
    record.set_event_loop(event_loop);
    let (target, constellation) = channel().unwrap();
    let gate = admit_media_process(&record, target);
    Process {
        record,
        event_loop,
        gate,
        constellation,
    }
}

impl Process {
    /// Asks for a media process, naming a number and no event loop of its own.
    fn ask(&self) -> GenericReceiver<MediaChannels> {
        self.ask_for(page(1))
    }

    fn ask_for(&self, page: Page) -> GenericReceiver<MediaChannels> {
        let (reply, answer) = channel().unwrap();
        self.gate
            .send(MediaProcessRequest::Start {
                event_loop: None,
                page,
                number: 999,
                reply,
            })
            .unwrap();
        answer
    }

    fn report(&self) {
        self.report_for(page(1));
    }

    fn report_for(&self, page: Page) {
        self.gate
            .send(MediaProcessRequest::Lost {
                event_loop: None,
                page,
                number: 999,
            })
            .unwrap();
    }

    /// What the constellation reads next: a request to start, and its number.
    fn started(&self) -> (u64, GenericSender<MediaChannels>) {
        match self.constellation.try_recv_timeout(PATIENCE).ok().unwrap() {
            MediaProcessRequest::Start {
                event_loop,
                number,
                reply,
                ..
            } => {
                assert_eq!(event_loop, Some(self.event_loop));
                (number, reply)
            },
            other => panic!("expected a start, got {other:?}"),
        }
    }

    fn lost(&self) -> u64 {
        match self.constellation.try_recv_timeout(PATIENCE).ok().unwrap() {
            MediaProcessRequest::Lost {
                event_loop, number, ..
            } => {
                assert_eq!(event_loop, Some(self.event_loop));
                number
            },
            other => panic!("expected a report, got {other:?}"),
        }
    }
}

#[test]
fn check_19_a_process_has_one_media_process_at_a_time() {
    let process = process();
    let _first = process.ask();
    assert_eq!(process.started().0, 1);

    let second = process.ask();
    assert!(second.try_recv_timeout(PATIENCE).ok().unwrap().is_none());
    assert_eq!(process.record.refused(), 1);
    assert_eq!(process.record.refusals()[0].channel, CHANNEL);

    // After the report there may be another, and the second request did not reach the
    // constellation: the next thing that it reads is the report.
    process.report();
    assert_eq!(process.lost(), 1);
    let _third = process.ask();
    assert_eq!(process.started().0, 2);
    assert_eq!(process.record.refused(), 1);
}

#[test]
fn check_19_each_page_has_its_own_and_there_is_a_most() {
    let process = process();
    for number in 1..=MOST_MEDIA_PROCESSES as u32 {
        let _answer = process.ask_for(page(number));
        assert_eq!(process.started().0, u64::from(number));
    }
    let one_more = process.ask_for(page(99));
    assert!(one_more.try_recv_timeout(PATIENCE).ok().unwrap().is_none());
    assert_eq!(process.record.refused(), 1);

    // A report ends that page's and no other, and makes room.
    process.report_for(page(2));
    assert_eq!(process.lost(), 2);
    let again = process.ask_for(page(1));
    assert!(again.try_recv_timeout(PATIENCE).ok().unwrap().is_none());
    assert_eq!(process.record.refused(), 2);
    let _answer = process.ask_for(page(99));
    assert_eq!(process.started().0, MOST_MEDIA_PROCESSES as u64 + 1);
}

#[test]
fn check_19_the_channel_reaches_the_process_through_the_gate() {
    let process = process();
    let answer = process.ask();
    let (_, reply) = process.started();
    let (to_media, at_media) = ipc::channel().unwrap();
    let (_from_media, at_content) = ipc::channel().unwrap();
    reply
        .send(Some((
            CountedSender(to_media),
            GenericReceiver::from_ipc(at_content),
        )))
        .unwrap();
    let (to_media, _from_media) = answer.try_recv_timeout(PATIENCE).ok().unwrap().unwrap();
    to_media.send(ToMedia::Ping).unwrap();
    assert!(matches!(
        at_media.try_recv_timeout(PATIENCE),
        Ok(ToMedia::Ping)
    ));
}

#[test]
fn check_19_a_report_from_a_process_without_a_media_process_is_refused() {
    let process = process();
    process.report();
    let _answer = process.ask();
    // The report did not reach the constellation.
    assert_eq!(process.started().0, 1);
    assert_eq!(process.record.refused(), 1);

    // A second report of the same one is refused too.
    process.report();
    assert_eq!(process.lost(), 1);
    process.report();
    let _answer = process.ask();
    assert_eq!(process.started().0, 2);
    assert_eq!(process.record.refused(), 2);
}

#[test]
fn check_19_nothing_is_started_for_a_process_that_has_ended() {
    // The constellation asks this when it reads a start that the gate has passed.
    let there = process();
    let _answer = there.ask();
    let number = there.started().0;
    assert!(there.record.media_start_wanted(number));

    there.record.process_ended();
    assert!(!there.record.media_start_wanted(number));
    // The number is over: a late report of it is no fault.
    there.report();
    let _answer = there.ask();
    assert_eq!(there.started().0, 2);
    assert_eq!(there.record.refused(), 0);

    // Nor for one that the constellation has let go.
    let let_go = process();
    let _answer = let_go.ask();
    let number = let_go.started().0;
    let_go.record.close();
    assert!(!let_go.record.media_start_wanted(number));
}

#[test]
fn check_19_one_report_after_the_end_of_a_media_process_is_not_refused() {
    let process = process();
    let _answer = process.ask();
    let number = process.started().0;
    // The first process saw it end, and the content process says so too, a moment later.
    process.record.media_ended(number);
    process.report();
    let _answer = process.ask();
    assert_eq!(process.started().0, 2);
    assert_eq!(process.record.refused(), 0);

    // The end of one that was replaced says nothing about the one that runs.
    process.record.media_ended(number);
    let third = process.ask();
    assert!(third.try_recv_timeout(PATIENCE).ok().unwrap().is_none());

    // An end without a report leaves room for the next.
    process.record.media_ended(2);
    let _answer = process.ask();
    assert_eq!(process.started().0, 3);
}

#[test]
fn check_19_a_process_is_started_a_bounded_number_of_media_processes_a_minute() {
    let process = process();
    for number in 1..=MOST_MEDIA_STARTS as u64 {
        let _answer = process.ask();
        assert_eq!(process.started().0, number);
        process.report();
        assert_eq!(process.lost(), number);
    }
    let answer = process.ask();
    assert!(answer.try_recv_timeout(PATIENCE).ok().unwrap().is_none());
    assert_eq!(process.record.refused(), 1);
    never_ends::never_ends(&process.record, || {
        let answer = process.ask();
        assert!(answer.try_recv_timeout(PATIENCE).ok().unwrap().is_none());
    });
}

#[path = "support/never_ends.rs"]
mod never_ends;
