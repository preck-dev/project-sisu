// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #1617: an answer of more than 32 MiB reaches its page, one that cannot be kept ends its
//! fetch in an error, and what the first process keeps for a process that does not read stays
//! bounded.
//!
//! The network is a stand-in that answers a fetch with the three messages that the network sends
//! for a `data:` address. As a content process does, the test has **one** sender for all its
//! fetches, and it reads **only after all is queued**, which is the worst that an honest process
//! can be late.
//!
//! Only the first test has the engine's bounds and the sizes of the issue. The others divide both
//! bounds and every size by the same number ([`SCALE`]): the queue decides alike, and hundreds of
//! MiB of addresses do not cost minutes in every run.

use std::sync::{Mutex, MutexGuard, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use bytes::Bytes;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, RequestBuilder, RequestId};
use net_traits::{
    CoreResourceMsg, FetchChannels, FetchMetadata, FetchResponseMsg, Metadata, NetworkError,
    ResourceFetchTiming, ResourceTimingType,
};
use preck_broker::{
    AnswerBounds, MOST_LARGE_UNSENT_BYTES, MOST_UNSENT_BYTES, ProcessRecord, gate_answering,
    resource,
};
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSender, TryReceiveError, channel, use_ipc,
};
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

const MIB: usize = 1 << 20;

/// What the bounds and the sizes of the small tests are divided by.
const SCALE: usize = 16;

/// One MiB of the engine's in a small test.
const SMALL_MIB: usize = MIB / SCALE;

/// The first test holds hundreds of MiB, so the tests run one at a time.
fn ipc() -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    static ONCE: Once = Once::new();
    let lock = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    ONCE.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
    });
    assert!(use_ipc(), "the channels are between processes");
    lock
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "waited for {what} for 120 seconds"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

struct Page {
    own: ServoUrl,
    record: std::sync::Arc<ProcessRecord>,
    to_network: GenericSender<CoreResourceMsg>,
    network: GenericReceiver<CoreResourceMsg>,
}

/// A page whose process has the engine's bounds.
fn page(label: &str) -> Page {
    page_of(ProcessRecord::quiet(label))
}

/// A page whose process has the engine's bounds divided by [`SCALE`].
fn small_page(label: &str) -> Page {
    let bounds = AnswerBounds {
        unsent_bytes: MOST_UNSENT_BYTES / SCALE,
        large_unsent_bytes: MOST_LARGE_UNSENT_BYTES / SCALE,
        ..AnswerBounds::default()
    };
    page_of(ProcessRecord::quiet_with_answer_bounds(label, bounds))
}

fn page_of(record: std::sync::Arc<ProcessRecord>) -> Page {
    let own = ServoUrl::parse("http://www.own.example/page.html").expect("an address");
    record.hold_url(&own);
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &own);
    let (target, network) = channel::<CoreResourceMsg>().expect("a channel");
    let to_network = gate_answering(
        &record,
        resource::CHANNEL,
        target,
        resource::rule,
        resource::turned_away,
    );
    Page {
        own,
        record,
        to_network,
        network,
    }
}

impl Page {
    /// Fetch a `data:` address whose body has `size` bytes, answered on `callback`, and have the
    /// network answer it. `queued` is how many messages and drops to wait for, so that the next
    /// fetch is answered after this one.
    fn fetch(
        &self,
        callback: &GenericCallback<FetchResponseMsg>,
        size: usize,
        queued: usize,
    ) -> RequestId {
        let address =
            ServoUrl::parse(&format!("data:text/plain,{}", "x".repeat(size))).expect("an address");
        let builder = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(address).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(self.own.origin());
        let answers = self.record.answers();
        let count = || answers.written() + answers.unsent() + answers.dropped();
        let before = count();
        self.to_network
            .send(CoreResourceMsg::Fetch(
                builder,
                FetchChannels::ResponseMsg(callback.clone()),
            ))
            .expect("the gate takes it");
        let CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)) =
            self.network.recv().expect("the gate passes it on")
        else {
            panic!("a fetch");
        };
        let timing = ResourceFetchTiming::new(ResourceTimingType::Resource);
        for message in [
            FetchResponseMsg::ProcessResponse(
                builder.id,
                Ok(FetchMetadata::Unfiltered(Metadata::default(
                    builder.url.url(),
                ))),
            ),
            FetchResponseMsg::ProcessResponseChunk(builder.id, Bytes::from(vec![b'x'; size])),
            FetchResponseMsg::ProcessResponseEOF(builder.id, Ok(()), timing),
        ] {
            callback.send(message).expect("the network answers");
        }
        wait_until("the answer to be queued or dropped", || {
            count() >= before + queued
        });
        // What ends a stream is queued right after the drop.
        thread::sleep(Duration::from_millis(100));
        builder.id
    }
}

/// The one channel on which a content process is answered all its fetches, and what reads it.
fn answer_channel() -> (
    GenericCallback<FetchResponseMsg>,
    GenericReceiver<FetchResponseMsg>,
) {
    GenericCallback::<FetchResponseMsg>::new_blocking().expect("a callback")
}

fn next(answers: &GenericReceiver<FetchResponseMsg>) -> FetchResponseMsg {
    match answers.try_recv_timeout(Duration::from_secs(60)) {
        Ok(message) => message,
        Err(TryReceiveError::Empty) => panic!("a part of the answer did not come in 60 seconds"),
        Err(TryReceiveError::ReceiveError(error)) => {
            panic!("a part of the answer is missing: {error:?}")
        },
    }
}

/// How a fetch ended for the process.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Outcome {
    /// `Some(true)` for a response, `Some(false)` for an error in its place.
    response: Option<bool>,
    body: usize,
    /// The same for the end.
    end: Option<bool>,
}

fn whole(size: usize) -> Outcome {
    Outcome {
        response: Some(true),
        body: size,
        end: Some(true),
    }
}

/// Read until each of the fetches `ids` has ended.
fn outcomes(answers: &GenericReceiver<FetchResponseMsg>, ids: &[RequestId]) -> Vec<Outcome> {
    let mut outcomes = vec![Outcome::default(); ids.len()];
    while outcomes.iter().any(|outcome| outcome.end.is_none()) {
        let message = next(answers);
        let at = ids
            .iter()
            .position(|id| *id == message.request_id())
            .expect("a fetch of this test");
        let outcome = &mut outcomes[at];
        assert_eq!(outcome.end, None, "a message after the end");
        match message {
            FetchResponseMsg::ProcessResponse(_, response) => {
                assert_eq!(outcome.response, None, "two responses");
                outcome.response = Some(response.is_ok());
            },
            FetchResponseMsg::ProcessResponseChunk(_, body) => {
                assert!(body.iter().all(|byte| *byte == b'x'));
                outcome.body += body.len();
            },
            FetchResponseMsg::ProcessResponseEOF(_, end, _) => {
                // Any other error leaves a `fetch` with what arrived as if it were whole.
                assert!(matches!(end, Ok(()) | Err(NetworkError::BrokenOff)));
                outcome.end = Some(end.is_ok());
            },
            _ => panic!("a message that the network did not send"),
        }
    }
    outcomes
}

/// Fetch `sizes` one after another, and read only when all are queued. Every one arrives whole.
fn assert_all_arrive(page: &Page, sizes: &[usize]) {
    let (callback, received) = answer_channel();
    let ids: Vec<_> = sizes
        .iter()
        .map(|size| page.fetch(&callback, *size, 3))
        .collect();
    let answers = page.record.answers();
    assert_eq!(
        answers.dropped(),
        0,
        "a part of an honest answer was dropped"
    );
    let wanted: Vec<_> = sizes.iter().map(|size| whole(*size)).collect();
    assert_eq!(outcomes(&received, &ids), wanted);
    wait_until("the writer to be done", || answers.unsent() == 0);
}

#[test]
fn check_1617_a_data_address_of_32_mib_and_of_100_mib_reaches_its_page() {
    let _one = ipc();
    let page = page("large");
    // The bounds of the engine, which the other tests divide.
    let bounds = page.record.answers().bounds();
    assert_eq!(bounds.unsent_bytes, MOST_UNSENT_BYTES);
    assert_eq!(bounds.large_unsent_bytes, MOST_LARGE_UNSENT_BYTES);
    assert_all_arrive(&page, &[32 * MIB]);
    // It fits only if the room of the first is free again: 264 MiB are more than the 256.
    assert_all_arrive(&page, &[100 * MIB]);
}

#[test]
fn check_1617_two_data_addresses_of_33_mib_at_once_both_arrive() {
    let _one = ipc();
    assert_all_arrive(&small_page("two"), &[33 * SMALL_MIB, 33 * SMALL_MIB]);
}

#[test]
fn check_1617_small_answers_that_wait_do_not_stop_a_large_one() {
    let _one = ipc();
    let mut sizes = vec![5 * SMALL_MIB; 8];
    sizes.push(33 * SMALL_MIB);
    assert_all_arrive(&small_page("small-first"), &sizes);
}

/// A content process has one sender for all its fetches, so it does not see the channel close when
/// an answer is dropped: each fetch that loses one ends in an error.
#[test]
fn check_1617_a_fetch_whose_answer_is_dropped_ends_in_an_error() {
    let _one = ipc();
    let page = small_page("dropped");
    let (callback, received) = answer_channel();
    let ids = [
        // 200 MiB of the 256 of the large answers.
        page.fetch(&callback, 100 * SMALL_MIB, 3),
        // The response fits, the body does not.
        page.fetch(&callback, 40 * SMALL_MIB, 2),
        // Not even the response fits.
        page.fetch(&callback, 100 * SMALL_MIB, 1),
        page.fetch(&callback, 100 * SMALL_MIB, 1),
    ];
    assert_eq!(page.record.answers().dropped(), 3);
    let cut = Outcome {
        response: Some(false),
        body: 0,
        end: Some(false),
    };
    let without_its_body = Outcome {
        response: Some(true),
        ..cut
    };
    assert_eq!(
        outcomes(&received, &ids),
        [whole(100 * SMALL_MIB), without_its_body, cut, cut]
    );
}

#[test]
fn check_1617_a_process_that_does_not_read_makes_the_first_process_keep_no_more() {
    let _one = ipc();
    let page = small_page("does-not-read");
    let (callback, _unread) = answer_channel();
    for number in 0..6 {
        page.fetch(&callback, 100 * SMALL_MIB, if number == 0 { 3 } else { 1 });
    }
    let answers = page.record.answers();
    let most = (MOST_UNSENT_BYTES + MOST_LARGE_UNSENT_BYTES) / SCALE + 2 * SMALL_MIB;
    assert!(
        answers.unsent_bytes() <= most,
        "{} KiB wait for a process that reads nothing",
        answers.unsent_bytes() / 1024
    );
}
