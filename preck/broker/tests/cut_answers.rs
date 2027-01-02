// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #1656: an answer whose channel closes before its end was seen ends its fetch in a network
//! error.
//!
//! A content process has one sender for all its fetches, so it does not see the channel of one of
//! them close, and the fetch would wait for ever. The answer passes two channels of the first
//! process: the network writes into the first, the callback that watches the answer writes into the
//! second, and the gate's route writes what it reads there into the process's sender. The test
//! plays the network and the process, and cuts a channel by dropping its sender.

use std::sync::{Once, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use bytes::Bytes;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{RedirectMode, Referrer, RequestBuilder, RequestId, RequestMode};
use net_traits::{
    CoreResourceMsg, FetchChannels, FetchMetadata, FetchResponseMsg, Metadata, NetworkError,
    ResourceFetchTiming, ResourceTimingType,
};
use preck_broker::{ProcessRecord, gate_answering, resource};
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSender, channel, use_ipc,
};
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_config::opts::{self, Opts};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

fn ipc() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        opts::initialize_options(Opts {
            multiprocess: true,
            ..Opts::default()
        });
    });
    assert!(use_ipc(), "the channels are between processes");
}

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

const PAGE: &str = "http://www.own.example/page.html";

struct Page {
    record: std::sync::Arc<ProcessRecord>,
    to_network: GenericSender<CoreResourceMsg>,
    network: GenericReceiver<CoreResourceMsg>,
    /// The process's one sender for its fetches.
    answers: GenericCallback<FetchResponseMsg>,
    received: mpsc::Receiver<FetchResponseMsg>,
}

/// What the gate does with a request: the engine's rules, or nothing, so that the network is
/// given the gate's own channel, with no callback that watches between them.
#[derive(Clone, Copy)]
enum Rules {
    Engine,
    None,
}

fn page(rules: Rules) -> Page {
    ipc();
    let record = ProcessRecord::quiet("cut");
    record.hold_url(&url(PAGE));
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &url(PAGE));
    let (target, network) = channel::<CoreResourceMsg>().expect("a channel");
    let to_network = gate_answering(
        &record,
        resource::CHANNEL,
        target,
        move |record, message| match rules {
            Rules::Engine => resource::rule(record, message),
            Rules::None => Some(message),
        },
        resource::turned_away,
    );
    let (sender, received) = mpsc::channel();
    let answers = GenericCallback::new(move |message| {
        if let Ok(message) = message {
            let _ = sender.send(message);
        }
    })
    .expect("a callback");
    Page {
        record,
        to_network,
        network,
        answers,
        received,
    }
}

fn request() -> RequestBuilder {
    RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(url(PAGE)).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(url(PAGE).origin())
}

/// What a content process's fetch thread sends: a request that asks to be told that it was passed
/// on.
fn accepted_request() -> RequestBuilder {
    let mut builder = request();
    builder.wants_acceptance = true;
    builder
}

fn navigation() -> RequestBuilder {
    accepted_request()
        .mode(RequestMode::Navigate)
        .pipeline_id(Some(TEST_PIPELINE_ID))
        .redirect_mode(RedirectMode::Manual)
}

impl Page {
    /// Send `builder` through the gate: what the network is to answer with.
    fn fetch(&self, builder: RequestBuilder) -> (RequestId, GenericCallback<FetchResponseMsg>) {
        self.to_network
            .send(CoreResourceMsg::Fetch(
                builder,
                FetchChannels::ResponseMsg(self.answers.clone()),
            ))
            .expect("the gate takes it");
        let CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)) =
            self.network.recv().expect("the gate passes it on")
        else {
            panic!("a fetch");
        };
        (builder.id, callback)
    }

    fn next(&self) -> FetchResponseMsg {
        self.received
            .recv_timeout(Duration::from_secs(20))
            .expect("a part of the answer did not come in 20 seconds")
    }

    fn accepted(&self, id: RequestId) {
        assert!(matches!(self.next(), FetchResponseMsg::Accepted(of) if of == id));
    }

    fn response(&self, id: RequestId) {
        assert!(matches!(self.next(), FetchResponseMsg::ProcessResponse(of, Ok(_)) if of == id));
    }

    fn chunk(&self, id: RequestId) {
        assert!(matches!(
            self.next(),
            FetchResponseMsg::ProcessResponseChunk(of, _) if of == id
        ));
    }

    /// The end of a fetch whose response the process has.
    fn broken_off(&self, id: RequestId) {
        assert!(matches!(
            self.next(),
            FetchResponseMsg::ProcessResponseEOF(of, Err(NetworkError::BrokenOff), _) if of == id
        ));
    }

    /// The response and the end of a fetch whose process had no response.
    fn network_error(&self, id: RequestId) {
        assert!(matches!(
            self.next(),
            FetchResponseMsg::ProcessResponse(of, Err(NetworkError::ConnectionFailure)) if of == id
        ));
        self.broken_off(id);
    }

    /// Nothing more comes: every channel of the first process for the process's fetches has
    /// closed, and what they queued has been written.
    fn nothing_more(&self) {
        let answers = self.record.answers();
        let start = Instant::now();
        while answers.open_channels() > 0 {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "a channel did not close"
            );
            thread::sleep(Duration::from_millis(5));
        }
        // What was written is on its way through the router.
        let more = self.received.recv_timeout(Duration::from_millis(500));
        assert!(more.is_err(), "one message too many: {more:?}");
    }
}

fn response_of(id: RequestId) -> FetchResponseMsg {
    FetchResponseMsg::ProcessResponse(
        id,
        Ok(FetchMetadata::Unfiltered(Metadata::default(url(PAGE)))),
    )
}

fn chunk_of(id: RequestId) -> FetchResponseMsg {
    FetchResponseMsg::ProcessResponseChunk(id, Bytes::from_static(b"x"))
}

fn end_of(id: RequestId) -> FetchResponseMsg {
    FetchResponseMsg::ProcessResponseEOF(
        id,
        Ok(()),
        ResourceFetchTiming::new(ResourceTimingType::Resource),
    )
}

fn send(network: &GenericCallback<FetchResponseMsg>, messages: Vec<FetchResponseMsg>) {
    for message in messages {
        network.send(message).expect("the network answers");
    }
}

#[test]
fn check_1656_a_watched_answer_cut_in_the_middle_ends_in_an_error() {
    for builder in [accepted_request(), navigation()] {
        let page = page(Rules::Engine);
        if builder.mode == RequestMode::Navigate {
            page.record.name_page(TEST_PIPELINE_ID, &url(PAGE));
        }
        let (id, network) = page.fetch(builder);
        send(&network, vec![response_of(id), chunk_of(id)]);
        drop(network);
        page.accepted(id);
        page.response(id);
        // A filter may hold a body back until the end, which did not come.
        match page.next() {
            FetchResponseMsg::ProcessResponseChunk(..) => page.broken_off(id),
            message => assert!(matches!(
                message,
                FetchResponseMsg::ProcessResponseEOF(_, Err(NetworkError::BrokenOff), _)
            )),
        }
        page.nothing_more();
    }
}

#[test]
fn check_1656_a_watched_answer_cut_before_anything_ends_in_an_error() {
    for builder in [accepted_request(), request(), navigation()] {
        let page = page(Rules::Engine);
        if builder.mode == RequestMode::Navigate {
            page.record.name_page(TEST_PIPELINE_ID, &url(PAGE));
        }
        let accepted = builder.wants_acceptance;
        let (id, network) = page.fetch(builder);
        drop(network);
        if accepted {
            page.accepted(id);
        }
        page.network_error(id);
        page.nothing_more();
    }
}

#[test]
fn check_1656_an_answer_that_ended_gets_nothing_more() {
    for rules in [Rules::Engine, Rules::None] {
        let page = page(rules);
        let (id, network) = page.fetch(accepted_request());
        send(&network, vec![response_of(id), chunk_of(id), end_of(id)]);
        drop(network);
        // Without the rules nobody says that the request was passed on.
        if matches!(rules, Rules::Engine) {
            page.accepted(id);
        }
        page.response(id);
        page.chunk(id);
        assert!(matches!(
            page.next(),
            FetchResponseMsg::ProcessResponseEOF(_, Ok(()), _)
        ));
        page.nothing_more();
    }
}

/// The page is another process's now: the process that asked is told nothing, not even an error.
#[test]
fn check_1656_a_navigation_that_was_taken_away_is_not_ended() {
    let page = page(Rules::Engine);
    let (tell, told) = mpsc::channel();
    page.record.on_redirect_to_another_site(move |_, _, _| {
        let _ = tell.send(());
    });
    page.record.name_page(TEST_PIPELINE_ID, &url(PAGE));
    let (id, network) = page.fetch(navigation());
    let mut metadata = Metadata::default(url(PAGE));
    metadata.location_url = Some(Ok(url("https://shop.other.example/basket")));
    send(
        &network,
        vec![
            FetchResponseMsg::ProcessResponse(id, Ok(FetchMetadata::Unfiltered(metadata))),
            end_of(id),
        ],
    );
    drop(network);
    told.recv_timeout(Duration::from_secs(20))
        .expect("the navigation is taken away");
    page.accepted(id);
    page.nothing_more();
}

#[test]
fn check_1656_the_gate_ends_an_answer_that_was_cut_in_the_middle() {
    let page = page(Rules::None);
    let (id, network) = page.fetch(request());
    send(&network, vec![response_of(id), chunk_of(id)]);
    drop(network);
    page.response(id);
    page.chunk(id);
    page.broken_off(id);
    page.nothing_more();
}

/// The channel brought the word that the request was passed on, and nothing of the answer.
#[test]
fn check_1656_the_gate_ends_an_accepted_request_that_was_cut_before_its_answer() {
    let page = page(Rules::None);
    let (id, network) = page.fetch(accepted_request());
    send(&network, vec![FetchResponseMsg::Accepted(id)]);
    drop(network);
    page.accepted(id);
    page.network_error(id);
    page.nothing_more();
}
