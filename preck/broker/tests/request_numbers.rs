// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The number of a request is used once (issue #1519, check 19 of
//! `docs/design/process-broker.md`).

use std::sync::Arc;
use std::time::Duration;

use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{RedirectMode, Referrer, RequestBuilder, RequestId, RequestMode};
use net_traits::response::ResponseInit;
use net_traits::{CoreResourceMsg, FetchChannels, FetchResponseMsg};
use preck_broker::{MOST_REQUESTS, ProcessRecord, resource};
use servo_base::generic_channel::{GenericCallback, channel};
use servo_base::id::{Index, PipelineId, PipelineNamespaceId, TEST_WEBVIEW_ID};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

fn own() -> ServoUrl {
    url("http://www.own.example/page.html")
}

fn page() -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(7),
        index: Index::new(1).expect("an index"),
    }
}

fn process() -> Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    record.hold_url(&own());
    record.hold_pipeline(page(), TEST_WEBVIEW_ID, &own());
    record
}

fn request() -> RequestBuilder {
    RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(own()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(own().origin())
}

fn numbered(id: RequestId) -> RequestBuilder {
    let mut builder = request();
    builder.id = id;
    builder
}

fn callback() -> GenericCallback<FetchResponseMsg> {
    GenericCallback::new(|_| {}).expect("a callback")
}

fn fetch(builder: RequestBuilder) -> CoreResourceMsg {
    CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback()))
}

/// What the network would be given. The network has the request for as long as this is held.
fn pass(record: &Arc<ProcessRecord>, message: CoreResourceMsg) -> CoreResourceMsg {
    resource::rule(record, message).expect("passed on")
}

#[test]
fn a_request_with_a_number_that_was_used_is_refused_and_counted() {
    let record = process();
    let id = RequestId::default();
    let held = pass(&record, fetch(numbered(id)));

    // While the network has it.
    assert!(resource::rule(&record, fetch(numbered(id))).is_none());
    assert_eq!(record.refused(), 1);
    // And when it has let go of it.
    drop(held);
    let prefetch = CoreResourceMsg::Fetch(numbered(id), FetchChannels::Prefetch);
    assert!(resource::rule(&record, prefetch).is_none());
    assert_eq!(record.refused(), 2);

    // A new number is as good as ever.
    pass(&record, fetch(request()));
    assert_eq!(record.refused(), 2);
}

#[test]
fn a_redirect_is_followed_with_a_new_number_only() {
    let record = process();
    let used = RequestId::default();
    pass(&record, fetch(numbered(used)));

    let (from, to) = (own(), url("http://b.example/new"));
    record.hold_answer(page(), &from, Some(&to));
    let redirect = |id| {
        let builder = numbered(id)
            .mode(RequestMode::Navigate)
            .pipeline_id(Some(page()))
            .redirect_mode(RedirectMode::Manual);
        let answer = ResponseInit {
            url: from.clone(),
            headers: http::HeaderMap::from_iter([(
                http::header::LOCATION,
                http::HeaderValue::from_str(to.as_str()).expect("a header"),
            )]),
            status_code: 302,
            referrer: None,
            location_url: Some(Ok(to.clone())),
        };
        CoreResourceMsg::FetchRedirect(builder, answer, callback())
    };
    assert!(resource::rule(&record, redirect(used)).is_none());
    assert_eq!(record.refused(), 1);
    // The refused one has not used up the answer.
    pass(&record, redirect(RequestId::default()));
    assert_eq!(record.refused(), 1);
}

/// The record remembers [`MOST_REQUESTS`] numbers, and beyond that those of the requests that
/// the network still has: their numbers stay taken, and the close cancels them.
#[test]
fn a_request_that_the_network_still_has_is_not_forgotten() {
    let record = process();
    let (to_network, port) = channel::<CoreResourceMsg>().expect("a channel");
    record.cancel_at_close(to_network);
    let (going_on, over, kept_alive) = (
        RequestId::default(),
        RequestId::default(),
        RequestId::default(),
    );
    let held = pass(&record, fetch(numbered(going_on)));
    let prefetched = pass(
        &record,
        CoreResourceMsg::Fetch(request(), FetchChannels::Prefetch),
    );
    let CoreResourceMsg::Fetch(prefetch, _) = &prefetched else {
        panic!("a fetch");
    };
    // A `keepalive` request names its page.
    let mut builder = numbered(kept_alive).pipeline_id(Some(page()));
    builder.keep_alive = true;
    let held_alive = pass(&record, fetch(builder));
    drop(pass(&record, fetch(numbered(over))));

    for _ in 0..MOST_REQUESTS {
        record.note_request(RequestId::default());
    }
    assert!(record.made_request(&going_on));
    assert!(record.made_request(&prefetch.id));
    assert!(record.made_request(&kept_alive));
    assert!(!record.made_request(&over));
    assert!(resource::rule(&record, fetch(numbered(going_on))).is_none());
    assert_eq!(record.refused(), 1);

    record.close();
    let Ok(CoreResourceMsg::Cancel(cancelled)) = port.try_recv_timeout(Duration::from_secs(10))
    else {
        panic!("a cancellation");
    };
    assert!(cancelled.contains(&going_on));
    assert!(cancelled.contains(&prefetch.id));
    assert!(!cancelled.contains(&over));
    // It has its time, as a `keepalive` request that is remembered has.
    assert!(!cancelled.contains(&kept_alive));
    drop((held, held_alive));
}
