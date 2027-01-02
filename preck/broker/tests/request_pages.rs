// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page that a request is for (issue #1325, check 19): `a_page_of_the_process_asks` and
//! `count_for_a_page_that_is_known` in `src/resource.rs`. The network adds up the bytes of the
//! `keepalive` requests of each page, and the process writes the number of the page.

use std::sync::Arc;
use std::time::{Duration, Instant};

use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{Referrer, RequestBuilder, RequestMode};
use net_traits::third_party::{self, Above, NetworkPartition};
use net_traits::{CoreResourceMsg, FetchChannels, FetchResponseMsg};
use preck_broker::{ProcessRecord, RELEASED_GRACE, resource};
use servo_base::generic_channel::{self, GenericCallback};
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::IdNamespace;

const OWN: &str = "http://www.own.example/page.html";
/// The namespace in which the content process makes numbers.
const OWN_NAMESPACE: u32 = 7;
/// The namespace of the constellation, whose numbers it gives to pages.
const GIVEN: u32 = 1;

fn url() -> ServoUrl {
    ServoUrl::parse(OWN).expect("an address")
}

fn page(namespace: u32, index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(namespace),
        index: Index::new(index).expect("an index"),
    }
}

/// One tab. (The namespace of ids is one for each thread, and each test runs on a thread of its
/// own, so a test calls this once.)
fn tab() -> WebViewId {
    PipelineNamespace::install(PipelineNamespaceId(9));
    WebViewId::new(PainterId::from(IdNamespace(3)))
}

/// A content process with the page `page(GIVEN, 1)` in `tab`.
fn content_process(tab: WebViewId) -> Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    record.set_own_namespace(PipelineNamespaceId(OWN_NAMESPACE));
    record.hold_url(&url());
    record.hold_pipeline(page(GIVEN, 1), tab, &url());
    record
}

/// The page number that a request is passed on with, or `Err` if it is not passed on.
fn passed_with(
    record: &Arc<ProcessRecord>,
    tab: impl Into<Option<WebViewId>>,
    page: Option<PipelineId>,
    keep_alive: bool,
) -> Result<Option<PipelineId>, ()> {
    let mut builder = RequestBuilder::new(
        tab.into(),
        UrlWithBlobClaim::for_url(url()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(url().origin())
    .mode(RequestMode::NoCors)
    .pipeline_id(page);
    builder.keep_alive = keep_alive;
    let callback = GenericCallback::<FetchResponseMsg>::new(|_| {}).expect("a callback");
    match resource::rule(
        record,
        CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)),
    ) {
        Some(CoreResourceMsg::Fetch(builder, _)) => Ok(builder.pipeline_id),
        _ => Err(()),
    }
}

#[test]
fn check_19_a_request_names_a_page_of_the_process() {
    let tab = tab();
    let record = content_process(tab);
    for keep_alive in [false, true] {
        assert_eq!(
            passed_with(&record, tab, Some(page(GIVEN, 1)), keep_alive),
            Ok(Some(page(GIVEN, 1)))
        );
        assert_eq!(
            passed_with(&record, tab, Some(page(GIVEN, 2)), keep_alive),
            Err(()),
            "another's page"
        );
    }
    assert_eq!(record.refused(), 2, "{:?}", record.refusals());
}

#[test]
fn check_19_a_request_without_a_page_is_not_one_of_the_browser() {
    let tab = tab();
    let record = content_process(tab);
    let unknown = record.page_of_unknown_numbers();
    assert_eq!(passed_with(&record, tab, None, false), Ok(Some(unknown)));
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());

    // What the network would keep with it is not the browser's own, nor a page's of its site.
    let origin = url().origin();
    third_party::note_page(page(GIVEN, 1), Above::Nothing, false);
    let partition = |page| NetworkPartition::of_page(page, Some(&origin), &url());
    assert_ne!(partition(unknown), NetworkPartition::of_the_browser());
    assert_ne!(partition(unknown), partition(page(GIVEN, 1)));
    let other = content_process(tab);
    assert_ne!(
        partition(unknown),
        partition(other.page_of_unknown_numbers())
    );
}

#[test]
fn check_19_a_keep_alive_request_names_a_page() {
    let tab = tab();
    let record = content_process(tab);
    assert_eq!(passed_with(&record, tab, None, true), Err(()));
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());
}

/// The network keeps a list of the pages that have gone, and gives no time limit to a
/// request of one that has dropped off it. A page that left long ago, which a shared worker may
/// still name, therefore does not count for itself.
#[test]
fn check_19_a_page_that_went_long_ago_counts_with_the_unknown_numbers() {
    let tab = tab();
    let record = content_process(tab);
    record.hold_pipeline(page(GIVEN, 2), tab, &url());
    record.release_pipeline_at(
        page(GIVEN, 1),
        Instant::now() - RELEASED_GRACE - Duration::from_secs(1),
    );
    record.release_pipeline_at(page(GIVEN, 2), Instant::now() - Duration::from_secs(1));
    let unknown = passed_with(&record, tab, Some(page(OWN_NAMESPACE, 1)), true);
    assert_eq!(
        passed_with(&record, tab, Some(page(GIVEN, 1)), true),
        unknown
    );
    // A late beacon of a page that has just left still counts for that page.
    assert_eq!(
        passed_with(&record, tab, Some(page(GIVEN, 2)), true),
        Ok(Some(page(GIVEN, 2)))
    );
    // Only the bytes of `keepalive` requests are added up.
    assert_eq!(
        passed_with(&record, tab, Some(page(GIVEN, 1)), false),
        Ok(Some(page(GIVEN, 1)))
    );
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
}

/// No pipeline of the constellation's stands for the page of the unknown numbers, so the close
/// of the record is what tells the network that it is gone, whether or not the record still
/// remembers a request that counts for it.
#[test]
fn check_19_the_network_hears_that_the_page_of_unknown_numbers_is_gone() {
    let tab = tab();
    for with_a_request in [false, true] {
        let record = content_process(tab);
        let (network, port) = generic_channel::channel().expect("a channel");
        record.cancel_at_close(network);
        if with_a_request {
            assert_eq!(
                passed_with(&record, tab, Some(page(OWN_NAMESPACE, 1)), true),
                Ok(Some(record.page_of_unknown_numbers()))
            );
        }
        record.close();
        assert!(
            matches!(
                port.try_recv_timeout(Duration::from_secs(10)),
                Ok(CoreResourceMsg::ForgetPreloadsOfPage(gone))
                    if gone == record.page_of_unknown_numbers()
            ),
            "with a request: {with_a_request}"
        );
    }
}

/// The process makes the numbers of its frames itself, and may ask for a frame before the
/// constellation has heard of it. All such numbers count as one page, or the process would have
/// the bound of 64 KiB again with each number that it made up.
#[test]
fn check_19_keep_alive_requests_of_numbers_that_nobody_was_given_count_together() {
    let tab = tab();
    let record = content_process(tab);
    let first = passed_with(&record, tab, Some(page(OWN_NAMESPACE, 1)), true)
        .expect("a new frame")
        .expect("a page");
    let second = passed_with(&record, tab, Some(page(OWN_NAMESPACE, 2)), true);
    assert_eq!(second, Ok(Some(first)));
    assert!(![page(GIVEN, 1), page(OWN_NAMESPACE, 1)].contains(&first));
    // Only the bytes of `keepalive` requests are added up.
    assert_eq!(
        passed_with(&record, tab, Some(page(OWN_NAMESPACE, 2)), false),
        Ok(Some(page(OWN_NAMESPACE, 2)))
    );
    // From when the constellation has put the frame there, it counts for itself.
    record.hold_pipeline_as(page(OWN_NAMESPACE, 2), tab, &url(), true, true);
    assert_eq!(
        passed_with(&record, tab, Some(page(OWN_NAMESPACE, 2)), true),
        Ok(Some(page(OWN_NAMESPACE, 2)))
    );
    // Another process's numbers count apart from this one's.
    let other = content_process(tab);
    assert_ne!(
        passed_with(&other, tab, Some(page(OWN_NAMESPACE, 1)), true),
        Ok(Some(first))
    );
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
}

/// A worker's manager has no namespace, and a service worker's manager is given no page: it
/// names the page that registered the worker.
#[test]
fn check_19_a_workers_manager_counts_pages_that_it_was_not_given_together() {
    let tab = tab();
    let record = ProcessRecord::for_origin("worker", &url().origin());
    let first = passed_with(&record, None, Some(page(GIVEN, 1)), true);
    let second = passed_with(&record, None, Some(page(GIVEN, 2)), true);
    assert_eq!(first, second);
    assert!(first.is_ok_and(|first| first != Some(page(GIVEN, 1))));
    record.hold_pipeline(page(GIVEN, 3), tab, &url());
    assert_eq!(
        passed_with(&record, tab, Some(page(GIVEN, 3)), true),
        Ok(Some(page(GIVEN, 3)))
    );
    assert_eq!(record.refused(), 0, "{:?}", record.refusals());
}
