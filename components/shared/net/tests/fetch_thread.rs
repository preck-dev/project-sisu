// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The fetch thread of a content process and a request that still waits for its turn (#532).
//! Its own program: it puts the whole process into multiprocess mode.

use std::time::Duration;

use crossbeam_channel::unbounded;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, RequestBuilder};
use net_traits::{
    CoreResourceMsg, FetchResponseMsg, MOST_FETCHES_AT_ONCE, NetworkError,
    cancel_and_forget_async_fetch, cancel_async_fetch, fetch_async,
};
use servo_base::generic_channel;
use servo_config::opts::{Opts, initialize_options};
use servo_url::ServoUrl;

const WAIT: Duration = Duration::from_secs(10);

#[test]
fn a_request_that_is_cancelled_while_it_waits_is_told_so_and_never_sent() {
    initialize_options(Opts {
        multiprocess: true,
        ..Default::default()
    });
    let (network, port) = generic_channel::channel::<CoreResourceMsg>().expect("a channel");
    let (answers, answered) = unbounded();
    let mut ids = Vec::new();
    for _ in 0..MOST_FETCHES_AT_ONCE + 1 {
        let url = ServoUrl::parse("http://own.example/").expect("an address");
        let request = RequestBuilder::new(
            None,
            UrlWithBlobClaim::for_url(url).expect("not a blob address"),
            Referrer::NoReferrer,
        );
        ids.push(request.id);
        let answers = answers.clone();
        fetch_async(
            &network,
            request,
            None,
            Box::new(move |message| {
                let _ = answers.send(message);
            }),
        );
    }
    let sent: Vec<CoreResourceMsg> = (0..MOST_FETCHES_AT_ONCE)
        .map(|_| {
            port.try_recv_timeout(WAIT)
                .unwrap_or_else(|_| panic!("a request was not sent"))
        })
        .collect();
    let waiting = ids[MOST_FETCHES_AT_ONCE];

    cancel_async_fetch(vec![waiting], &network);
    assert!(matches!(
        answered.recv_timeout(WAIT),
        Ok(FetchResponseMsg::ProcessResponse(id, Err(NetworkError::LoadCancelled)))
            if id == waiting
    ));
    assert!(matches!(
        answered.recv_timeout(WAIT),
        Ok(FetchResponseMsg::ProcessResponseEOF(id, Err(NetworkError::LoadCancelled), _))
            if id == waiting
    ));
    // The network never sees the request, and so hears of no cancel of it either (#2611): the
    // first process refuses a `Cancel` that names a number it was not given.
    assert!(port.try_recv_timeout(Duration::from_secs(1)).is_err());

    // A list of one that waits and two that are under way: the network is told of the two.
    let ask = || {
        let url = ServoUrl::parse("http://own.example/").expect("an address");
        let request = RequestBuilder::new(
            None,
            UrlWithBlobClaim::for_url(url).expect("not a blob address"),
            Referrer::NoReferrer,
        );
        let id = request.id;
        fetch_async(&network, request, None, Box::new(|_| {}));
        id
    };
    let still_waiting = ask();
    let under_way = [ids[0], ids[1]];
    cancel_and_forget_async_fetch(vec![under_way[0], still_waiting, under_way[1]], &network);
    assert!(matches!(
        port.try_recv_timeout(WAIT),
        Ok(CoreResourceMsg::Cancel(cancelled)) if cancelled == under_way
    ));
    // Neither does a second cancel of them say anything.
    cancel_async_fetch(under_way.to_vec(), &network);
    assert!(port.try_recv_timeout(Duration::from_secs(1)).is_err());

    // A request that could not be sent, as its network thread has ended, was not passed on.
    let (ended, ended_port) = generic_channel::channel::<CoreResourceMsg>().expect("a channel");
    drop(ended_port);
    let url = ServoUrl::parse("http://own.example/").expect("an address");
    let request = RequestBuilder::new(
        None,
        UrlWithBlobClaim::for_url(url).expect("not a blob address"),
        Referrer::NoReferrer,
    );
    let unsent = request.id;
    let (answers, answered) = unbounded();
    fetch_async(
        &ended,
        request,
        None,
        Box::new(move |message| {
            let _ = answers.send(message);
        }),
    );
    assert!(matches!(
        answered.recv_timeout(WAIT),
        Ok(FetchResponseMsg::ProcessResponse(
            _,
            Err(NetworkError::ConnectionFailure)
        ))
    ));
    cancel_async_fetch(vec![unsent], &network);
    assert!(port.try_recv_timeout(Duration::from_secs(1)).is_err());
    drop(sent);
}
