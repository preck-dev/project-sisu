// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a `keepalive` request may be for the network to add it up (issue #1541, check 19):
//! `a_keepalive_request_can_be_counted` in `src/resource.rs`.

use std::sync::Arc;

use ipc_channel::ipc;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    BodyChunkRequest, BodySource, Destination, RedirectMode, Referrer, RequestBody, RequestBuilder,
    RequestMode,
};
use net_traits::response::ResponseInit;
use net_traits::{CoreResourceMsg, FetchChannels, FetchResponseMsg};
use preck_broker::{ProcessRecord, resource};
use servo_base::generic_channel::GenericCallback;
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::IdNamespace;

const OWN: &str = "http://www.own.example/page.html";

/// A content process with one page, and what makes a request of that page.
struct Process {
    record: Arc<ProcessRecord>,
    tab: WebViewId,
    page: PipelineId,
}

impl Process {
    fn new() -> Self {
        PipelineNamespace::install(PipelineNamespaceId(9));
        let tab = WebViewId::new(PainterId::from(IdNamespace(3)));
        let page = PipelineId {
            namespace_id: PipelineNamespaceId(1),
            index: Index::new(1).expect("an index"),
        };
        let record = ProcessRecord::quiet("test");
        record.set_own_namespace(PipelineNamespaceId(7));
        let url = ServoUrl::parse(OWN).expect("an address");
        record.hold_url(&url);
        record.hold_pipeline(page, tab, &url);
        Process { record, tab, page }
    }

    /// A request that `write` has written what it wanted into.
    fn request(
        &self,
        keep_alive: bool,
        write: impl FnOnce(&mut RequestBuilder),
    ) -> CoreResourceMsg {
        let url = ServoUrl::parse(OWN).expect("an address");
        let mut builder = RequestBuilder::new(
            Some(self.tab),
            UrlWithBlobClaim::for_url(url.clone()).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(url.origin())
        .mode(RequestMode::NoCors)
        .pipeline_id(Some(self.page));
        builder.keep_alive = keep_alive;
        write(&mut builder);
        let callback = GenericCallback::<FetchResponseMsg>::new(|_| {}).expect("a callback");
        CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback))
    }

    /// Whether such a request is passed on.
    fn passes(&self, keep_alive: bool, write: impl FnOnce(&mut RequestBuilder)) -> bool {
        resource::rule(&self.record, self.request(keep_alive, write)).is_some()
    }
}

#[test]
fn check_19_a_navigation_is_not_a_keep_alive_request() {
    let process = Process::new();
    let url = ServoUrl::parse(OWN).expect("an address");
    let next = ServoUrl::parse("http://www.own.example/next.html").expect("an address");
    process.record.name_page(process.page, &url);
    process.record.hold_answer(process.page, &url, Some(&next));
    let navigation = |keep_alive: bool| {
        let mut builder = RequestBuilder::new(
            Some(process.tab),
            UrlWithBlobClaim::for_url(url.clone()).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(url.origin())
        .mode(RequestMode::Navigate)
        .redirect_mode(RedirectMode::Manual)
        .pipeline_id(Some(process.page));
        builder.keep_alive = keep_alive;
        builder
    };
    let fetch =
        |keep_alive| CoreResourceMsg::Fetch(navigation(keep_alive), FetchChannels::Prefetch);
    let redirect = |keep_alive| {
        let callback = GenericCallback::<FetchResponseMsg>::new(|_| {}).expect("a callback");
        let answer = ResponseInit {
            url: url.clone(),
            headers: http::HeaderMap::from_iter([(
                http::header::LOCATION,
                http::HeaderValue::from_str(next.as_str()).expect("a header value"),
            )]),
            status_code: 307,
            referrer: None,
            location_url: Some(Ok(next.clone())),
        };
        CoreResourceMsg::FetchRedirect(navigation(keep_alive), answer, callback)
    };
    for message in [fetch(false), redirect(false)] {
        assert_eq!(resource::check(&process.record, &message), Ok(()));
    }
    for message in [fetch(true), redirect(true)] {
        let refused = resource::check(&process.record, &message).expect_err("a navigation");
        assert!(
            refused.reason.contains("loads a page"),
            "{}",
            refused.reason
        );
        assert!(refused.counts, "it ends the process");
    }
}

/// A body of the process, as it says it is.
fn body(source: BodySource, length: Option<usize>, kept: usize) -> Option<RequestBody> {
    let (sender, _unread) = ipc::channel::<BodyChunkRequest>().expect("a channel");
    let body = RequestBody::new(sender, source, length);
    if kept > 0 {
        body.keep(&vec![b'x'; kept]);
    }
    Some(body)
}

#[test]
fn check_19_a_keep_alive_request_is_of_the_kind_that_script_sends() {
    let process = Process::new();
    assert!(
        process.passes(true, |_| {}),
        "as `fetch` and `sendBeacon` send it"
    );
    assert_eq!(
        process.record.refused(),
        0,
        "{:?}",
        process.record.refusals()
    );
    let others = [
        Destination::Document,
        Destination::Worker,
        Destination::SharedWorker,
        Destination::Report,
        // Also one that the network would count.
        Destination::Image,
    ];
    for destination in others {
        assert!(
            !process.passes(true, |builder| builder.destination = destination),
            "{destination:?}"
        );
    }
    assert_eq!(process.record.refused(), others.len());
    // The kind of another request is not looked at.
    assert!(process.passes(false, |builder| builder.destination = Destination::Image));
}

#[test]
fn check_19_the_body_of_a_keep_alive_request_has_a_known_length() {
    let process = Process::new();
    assert!(process.passes(true, |builder| builder.body =
        body(BodySource::Object, Some(5), 0)));
    assert!(process.passes(true, |builder| builder.body =
        body(BodySource::Object, Some(0), 0)));
    // A stream, whatever length is said of it. A page can bring this about, so it is not one of
    // the refusals that end a process.
    for (source, length) in [
        (BodySource::Null, None),
        (BodySource::Null, Some(5)),
        (BodySource::Object, None),
    ] {
        let message = process.request(true, |builder| {
            builder.body = body(source.clone(), length, 0)
        });
        let refused = resource::check(&process.record, &message).expect_err("no length");
        assert!(
            refused.reason.contains("length is not known"),
            "{source:?}, {length:?}: {}",
            refused.reason
        );
        assert!(!refused.counts, "{source:?}, {length:?}");
        assert!(process.passes(false, |builder| builder.body =
            body(source.clone(), length, 0)));
    }
}

#[test]
fn check_19_a_keep_alive_request_keeps_no_more_than_its_length() {
    let process = Process::new();
    assert!(process.passes(true, |builder| builder.body =
        body(BodySource::Object, Some(5), 5)));
    assert_eq!(
        process.record.refused(),
        0,
        "{:?}",
        process.record.refusals()
    );
    assert!(!process.passes(true, |builder| builder.body =
        body(BodySource::Object, Some(5), 6)));
    assert_eq!(
        process.record.refused(),
        1,
        "{:?}",
        process.record.refusals()
    );
}
