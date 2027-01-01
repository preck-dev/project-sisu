// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The channel of a request's body is made when the request is sent, not while it waits for its
//! turn, and a request whose channel cannot be made fails alone (#2590).
//! Its own program: it puts the whole process into multiprocess mode.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crossbeam_channel::{Receiver, unbounded};
use ipc_channel::ipc;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    BodyChunkRequest, BodySource, Referrer, RequestBody, RequestBuilder, RequestId,
};
use net_traits::{
    CoreResourceMsg, FetchChannels, FetchResponseMsg, MOST_FETCHES_AT_ONCE, NetworkError,
    ResourceFetchTiming, ResourceTimingType, fetch_async, send_blocking_fetch,
};
use servo_base::generic_channel;
use servo_config::opts::{Opts, initialize_options};
use servo_url::ServoUrl;

const WAIT: Duration = Duration::from_secs(10);

/// A request whose body adds to `opened` when its channel is made, which fails if `fails`.
fn request(opened: &Arc<AtomicUsize>, fails: bool) -> RequestBuilder {
    let url = ServoUrl::parse("http://own.example/").expect("an address");
    let opened = opened.clone();
    let body = RequestBody::on_demand(BodySource::Object, Some(1), move || {
        if fails {
            return Err(io::Error::other("no descriptors"));
        }
        opened.fetch_add(1, Ordering::SeqCst);
        ipc::channel::<BodyChunkRequest>().map(|(sender, _)| sender)
    });
    RequestBuilder::new(
        None,
        UrlWithBlobClaim::for_url(url).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .body(Some(body))
}

fn fetch(
    network: &generic_channel::GenericSender<CoreResourceMsg>,
    request: RequestBuilder,
) -> (RequestId, Receiver<FetchResponseMsg>) {
    let id = request.id;
    let (sender, answers) = unbounded();
    fetch_async(
        network,
        request,
        None,
        Box::new(move |answer| {
            let _ = sender.send(answer);
        }),
    );
    (id, answers)
}

#[test]
fn a_body_has_its_channel_only_when_its_request_is_sent() {
    initialize_options(Opts {
        multiprocess: true,
        ..Default::default()
    });
    let (network, port) = generic_channel::channel::<CoreResourceMsg>().expect("a channel");
    let sent = || match port.try_recv_timeout(WAIT) {
        Ok(CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(answers))) => {
            (builder.id, answers)
        },
        _ => panic!("a request was not sent"),
    };
    let opened = Arc::new(AtomicUsize::new(0));

    let held: Vec<_> = (0..MOST_FETCHES_AT_ONCE)
        .map(|_| {
            fetch(&network, request(&opened, false));
            sent()
        })
        .collect();
    assert_eq!(opened.load(Ordering::SeqCst), MOST_FETCHES_AT_ONCE);

    // Two wait: the first cannot be given a channel.
    let (_, refused) = fetch(&network, request(&opened, true));
    let (next, _) = fetch(&network, request(&opened, false));
    assert!(port.try_recv().is_err());
    assert_eq!(opened.load(Ordering::SeqCst), MOST_FETCHES_AT_ONCE);

    // One turn is given back: the one that fails hands it on.
    let (id, answers) = &held[0];
    let timing = ResourceFetchTiming::new(ResourceTimingType::Resource);
    answers
        .send(FetchResponseMsg::ProcessResponseEOF(*id, Ok(()), timing))
        .expect("the fetch thread is there");
    assert_eq!(sent().0, next);
    assert_eq!(opened.load(Ordering::SeqCst), MOST_FETCHES_AT_ONCE + 1);
    assert!(matches!(
        refused.recv_timeout(WAIT),
        Ok(FetchResponseMsg::ProcessResponse(
            _,
            Err(NetworkError::ConnectionFailure)
        ))
    ));
    assert!(matches!(
        refused.recv_timeout(WAIT),
        Ok(FetchResponseMsg::ProcessResponseEOF(
            _,
            Err(NetworkError::ConnectionFailure),
            _
        ))
    ));

    // A thread that stands still for its request: it gets the error, and gives its turn back.
    // Those that go ahead have turns of their own, so this does not wait here.
    assert!(matches!(
        send_blocking_fetch(&network, request(&opened, true)),
        Err(NetworkError::ConnectionFailure)
    ));
    assert!(port.try_recv().is_err());
}
