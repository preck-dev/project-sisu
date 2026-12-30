// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the fetch thread of a content process counts of the `keepalive` bodies of a page (#1684).
//! Its own program: it puts the whole process into multiprocess mode.

use std::thread;
use std::time::{Duration, Instant};

use ipc_channel::ipc::{self, IpcSender};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    BodyChunkRequest, BodySource, Referrer, RequestBody, RequestBuilder, RequestId,
};
use net_traits::{
    CoreResourceMsg, FetchChannels, FetchResponseMsg, MOST_FETCHES_AT_ONCE, ResourceFetchTiming,
    ResourceTimingType, cancel_and_forget_async_fetch, cancel_async_fetch, fetch_async,
    keep_alive_bytes_of_page, keep_alive_quota_exceeded,
};
use servo_base::generic_channel::{self, GenericCallback, GenericSender};
use servo_base::id::{PipelineId, TEST_NAMESPACE, TEST_PIPELINE_ID, TEST_PIPELINE_INDEX};
use servo_config::opts::{Opts, initialize_options};
use servo_url::ServoUrl;

const WAIT: Duration = Duration::from_secs(10);

/// Asks for a request of `page` whose body has `length` bytes. `writer` is that body's.
fn fetch(
    network: &GenericSender<CoreResourceMsg>,
    writer: &IpcSender<BodyChunkRequest>,
    page: PipelineId,
    length: usize,
    keep_alive: bool,
) -> RequestId {
    let url = ServoUrl::parse("http://own.example/").expect("an address");
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::for_url(url).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .body(Some(RequestBody::new(
        writer.clone(),
        BodySource::Object,
        Some(length),
    )))
    .pipeline_id(Some(page))
    .keep_alive(keep_alive);
    let id = request.id;
    fetch_async(network, request, None, Box::new(|_| {}));
    id
}

fn end(answers: &GenericCallback<FetchResponseMsg>, id: RequestId) {
    let timing = ResourceFetchTiming::new(ResourceTimingType::Resource);
    answers
        .send(FetchResponseMsg::ProcessResponseEOF(id, Ok(()), timing))
        .expect("the fetch thread is there");
}

/// The answers to a request are on their way to the fetch thread for a moment.
fn comes_to(page: PipelineId, bytes: u64) {
    let start = Instant::now();
    while keep_alive_bytes_of_page(page) != bytes && start.elapsed() < WAIT {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(keep_alive_bytes_of_page(page), bytes);
}

/// `sendBeacon` adds its body to what is on its way, which is `u64::MAX` when a thread cannot be
/// asked: the quota is then full, and the sum must not overflow.
#[test]
fn a_thread_that_cannot_be_asked_leaves_no_keep_alive_quota() {
    assert!(keep_alive_quota_exceeded(1, u64::MAX));
    assert!(keep_alive_quota_exceeded(0, u64::MAX));
    assert!(!keep_alive_quota_exceeded(64 * 1024, 0));
    assert!(keep_alive_quota_exceeded(64 * 1024, 1));
}

#[test]
fn keep_alive_bytes_are_counted_from_the_request_to_its_end() {
    initialize_options(Opts {
        multiprocess: true,
        ..Default::default()
    });
    let page = TEST_PIPELINE_ID;
    let other = PipelineId {
        namespace_id: TEST_NAMESPACE,
        index: servo_base::id::Index::new(TEST_PIPELINE_INDEX.0.get() + 1).expect("not zero"),
    };
    let (network, port) = generic_channel::channel::<CoreResourceMsg>().expect("a channel");
    let (writer, _chunks) = ipc::channel::<BodyChunkRequest>().expect("a channel");
    let ask = |of: PipelineId, length: usize, keep_alive: bool| {
        fetch(&network, &writer, of, length, keep_alive)
    };
    // The next request that reaches the network, and the way to answer it.
    let sent = || loop {
        match port.try_recv_timeout(WAIT) {
            Ok(CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(answers))) => {
                return (builder.id, answers);
            },
            Ok(CoreResourceMsg::Cancel(..)) => {},
            _ => panic!("a request was not sent"),
        }
    };
    assert_eq!(keep_alive_bytes_of_page(page), 0);

    // Every turn is taken, by requests that do not count.
    let held: Vec<_> = (0..MOST_FETCHES_AT_ONCE)
        .map(|_| {
            ask(page, 1000, false);
            sent()
        })
        .collect();

    // Those that wait.
    let first = ask(page, 10, true);
    let cancelled = ask(page, 20, true);
    let forgotten = ask(page, 40, true);
    let elsewhere = ask(other, 5, true);
    assert_eq!(keep_alive_bytes_of_page(page), 70);
    assert_eq!(keep_alive_bytes_of_page(other), 5);

    // Dropped while they wait.
    cancel_async_fetch(vec![cancelled], &network);
    assert_eq!(keep_alive_bytes_of_page(page), 50);
    cancel_and_forget_async_fetch(vec![forgotten], &network);
    assert_eq!(keep_alive_bytes_of_page(page), 10);

    // Under way, it is counted as before, and only once.
    end(&held[0].1, held[0].0);
    let (id, answers) = sent();
    assert_eq!(id, first);
    assert_eq!(keep_alive_bytes_of_page(page), 10);
    // Cancelled and forgotten: it counts until the network says that it has ended.
    cancel_and_forget_async_fetch(vec![first], &network);
    assert_eq!(keep_alive_bytes_of_page(page), 10);
    end(&answers, first);
    comes_to(page, 0);

    let (id, answers) = sent();
    assert_eq!(id, elsewhere);
    end(&answers, elsewhere);
    comes_to(other, 0);

    // No network thread takes it.
    drop(port);
    ask(other, 7, true);
    assert_eq!(keep_alive_bytes_of_page(other), 0);
}
