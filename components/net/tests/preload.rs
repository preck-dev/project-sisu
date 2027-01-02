// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The answers that the network keeps for preloads are bounded, and go with their page.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use http::{HeaderName, HeaderValue};
use net::connector::CACertificates;
use net::fetch::preload_store::{
    MOST_FORGOTTEN_PAGES, MOST_PRELOAD_BYTES, MOST_PRELOAD_BYTES_OF_A_PAGE, MOST_PRELOADS,
    MOST_PRELOADS_OF_A_PAGE, PreloadStore,
};
use net::protocols::ProtocolRegistry;
use net::resource_thread::new_core_resource_thread;
use net::test_util::{make_body, make_server};
use net_traits::request::{
    InsecureRequestsPolicy, Origin, PreloadEntry, PreloadId, PreloadKey, Referrer, RequestBuilder,
    RequestClient,
};
use net_traits::response::{Response, ResponseBody, ResponseType};
use net_traits::{
    CoreResourceMsg, CoreResourceThread, FetchChannels, FetchResponseMsg, ResourceFetchTiming,
    ResourceTimingType, TlsSecurityInfo,
};
use profile_traits::mem::ProfilerChan as MemProfilerChan;
use profile_traits::time::ProfilerChan;
use servo_base::generic_channel::{self, GenericCallback};
use servo_base::id::{
    PipelineId, PipelineNamespaceId, TEST_PIPELINE_ID, TEST_PIPELINE_INDEX, TEST_WEBVIEW_ID,
};
use servo_url::ServoUrl;
use tempfile::TempDir;
use tokio::sync::oneshot;

use crate::{create_generic_embedder_proxy, noted_page};

fn page(number: u32) -> Option<PipelineId> {
    Some(PipelineId {
        namespace_id: PipelineNamespaceId(number),
        index: TEST_PIPELINE_INDEX,
    })
}

fn answer(bytes: usize) -> Response {
    let url = ServoUrl::parse("http://example.org/a").unwrap();
    let response = Response::new(url, ResourceFetchTiming::new(ResourceTimingType::Resource));
    *response.body.lock() = ResponseBody::Done(vec![0; bytes]);
    response
}

/// A preload of `page` that no request uses, with an answer of `bytes` bytes.
fn preload(store: &mut PreloadStore, page: Option<PipelineId>, bytes: usize) -> PreloadId {
    let id = PreloadId::default();
    store.insert(page, id.clone(), PreloadEntry::new(String::new()));
    store.receive(&id, answer(bytes));
    id
}

#[test]
fn a_page_keeps_no_more_preloads_than_its_bound_and_the_oldest_goes_first() {
    let mut store = PreloadStore::default();
    let other = preload(&mut store, page(2), 1);
    let ids: Vec<_> = (0..MOST_PRELOADS_OF_A_PAGE + 2)
        .map(|_| preload(&mut store, page(1), 1))
        .collect();

    assert_eq!(store.total().0, MOST_PRELOADS_OF_A_PAGE + 1);
    assert!(store.get_mut(&ids[0]).is_none());
    assert!(store.get_mut(&ids[1]).is_none());
    assert!(store.get_mut(&ids[2]).is_some());
    // Another page's preload is older than all of them, and stays.
    assert!(store.get_mut(&other).is_some());
}

#[test]
fn a_page_keeps_no_more_bytes_than_its_bound_and_the_oldest_goes_first() {
    let mut store = PreloadStore::default();
    let other = preload(&mut store, page(2), 1);
    // Older than the answers, and not here yet: it holds nothing.
    let unanswered = PreloadId::default();
    store.insert(
        page(1),
        unanswered.clone(),
        PreloadEntry::new(String::new()),
    );
    let size = MOST_PRELOAD_BYTES_OF_A_PAGE / 3;
    let ids: Vec<_> = (0..4).map(|_| preload(&mut store, page(1), size)).collect();

    assert!(store.total().1 <= MOST_PRELOAD_BYTES_OF_A_PAGE + 1);
    assert!(store.get_mut(&ids[0]).is_none());
    assert!(store.get_mut(&ids[1]).is_some());
    assert!(store.get_mut(&ids[3]).is_some());
    assert!(store.get_mut(&unanswered).is_some());
    assert!(store.get_mut(&other).is_some());
}

#[test]
fn an_answer_that_is_over_the_bound_by_itself_is_not_kept_and_drops_no_other() {
    let mut store = PreloadStore::default();
    let small = preload(&mut store, page(1), 1);
    let large = preload(&mut store, page(1), MOST_PRELOAD_BYTES_OF_A_PAGE + 1);

    assert!(store.get_mut(&large).is_none());
    assert!(store.get_mut(&small).is_some());
}

#[test]
fn all_pages_together_keep_no_more_than_the_bounds() {
    let mut store = PreloadStore::default();
    let first = preload(&mut store, page(1), 0);
    for number in 0..MOST_PRELOADS as u32 {
        preload(&mut store, page(number + 2), 0);
    }
    assert_eq!(store.total().0, MOST_PRELOADS);
    assert!(store.get_mut(&first).is_none());

    let mut store = PreloadStore::default();
    let size = MOST_PRELOAD_BYTES_OF_A_PAGE - 1024;
    let pages = (MOST_PRELOAD_BYTES / size) as u32 + 1;
    let ids: Vec<_> = (0..pages)
        .map(|number| preload(&mut store, page(number + 1), size))
        .collect();
    assert!(store.total().1 <= MOST_PRELOAD_BYTES);
    assert!(store.get_mut(&ids[0]).is_none());
    assert!(store.get_mut(&ids[1]).is_some());
}

#[test]
fn a_preload_that_a_request_waits_for_is_not_forgotten() {
    let mut store = PreloadStore::default();
    let id = PreloadId::default();
    store.insert(page(1), id.clone(), PreloadEntry::new(String::new()));
    let (sender, mut receiver) = oneshot::channel();
    store.get_mut(&id).unwrap().on_response_available = Some(sender);

    for _ in 0..MOST_PRELOADS_OF_A_PAGE + 1 {
        preload(&mut store, page(1), 0);
    }
    store.receive(&id, answer(3));

    assert!(receiver.try_recv().is_ok());
}

#[test]
fn the_preloads_of_a_page_go_with_it() {
    let mut store = PreloadStore::default();
    let gone = preload(&mut store, page(1), 10);
    let stays = preload(&mut store, page(2), 10);
    let size_of_one = store.total().1 / 2;

    store.forget_page(page(1).unwrap());

    assert!(store.get_mut(&gone).is_none());
    assert!(store.get_mut(&stays).is_some());
    assert_eq!(store.total(), (1, size_of_one));
}

#[test]
fn a_preload_that_arrives_after_its_page_went_is_not_kept() {
    let mut store = PreloadStore::default();
    store.forget_page(page(1).unwrap());

    let late = preload(&mut store, page(1), 10);
    let other = preload(&mut store, page(2), 10);

    assert!(store.get_mut(&late).is_none());
    assert!(store.get_mut(&other).is_some());
}

#[test]
fn no_more_pages_that_are_gone_are_remembered_than_the_bound() {
    let mut store = PreloadStore::default();
    for number in 0..MOST_FORGOTTEN_PAGES as u32 + 1 {
        store.forget_page(page(number + 1).unwrap());
    }

    let first = preload(&mut store, page(1), 0);
    let second = preload(&mut store, page(2), 0);

    assert!(store.get_mut(&first).is_some());
    assert!(store.get_mut(&second).is_none());
}

/// The bytes that the store counts for an answer of 1000 bytes with a header of 6 bytes, an
/// address and a certificate chain of 300 bytes, after it was filtered as `filter`.
fn counted_bytes_of_a_filtered_answer(filter: ResponseType) -> usize {
    let mut response = answer(1000);
    response.url_list = vec![ServoUrl::parse("http://example.org/a").unwrap()];
    response.headers.insert(
        HeaderName::from_static("x-a"),
        HeaderValue::from_static("bcd"),
    );
    response.tls_security_info = Some(TlsSecurityInfo {
        certificate_chain_der: vec![vec![0; 200], vec![0; 100]],
        ..Default::default()
    });
    let mut store = PreloadStore::default();
    let id = PreloadId::default();
    store.insert(page(1), id.clone(), PreloadEntry::new(String::new()));
    store.receive(&id, response.to_filtered(filter));
    store.total().1
}

#[test]
fn both_copies_of_a_filtered_answer_are_counted_and_the_body_once() {
    let address = "http://example.org/a".len();
    assert_eq!(
        counted_bytes_of_a_filtered_answer(ResponseType::Basic),
        1000 + 2 * (6 + address + 300)
    );
}

/// What a `no-cors` request is answered with: the outer answer has no body, header or address.
#[test]
fn the_inner_body_of_an_opaque_answer_is_counted() {
    let address = "http://example.org/a".len();
    assert_eq!(
        counted_bytes_of_a_filtered_answer(ResponseType::Opaque),
        1000 + 6 + address + 2 * 300
    );
}

#[test]
fn a_number_that_is_used_again_stands_for_the_new_preload_only() {
    let mut store = PreloadStore::default();
    let id = preload(&mut store, page(1), 10);
    store.insert(page(1), id.clone(), PreloadEntry::new(String::new()));

    assert_eq!(store.total(), (1, 0));
}

/// Fetch `request` on the resource thread and wait for the whole answer.
fn fetch(thread: &CoreResourceThread, request: RequestBuilder) {
    let (callback, answers) = GenericCallback::new_blocking().unwrap();
    thread
        .send(CoreResourceMsg::Fetch(
            request,
            FetchChannels::ResponseMsg(callback),
        ))
        .unwrap();
    loop {
        if let FetchResponseMsg::ProcessResponseEOF(_, result, _) = answers.recv().unwrap() {
            result.unwrap();
            return;
        }
    }
}

#[test]
fn preloads_that_nobody_uses_are_bounded_and_a_used_one_is_fetched_once() {
    let fetches = Arc::new(AtomicUsize::new(0));
    let counted = fetches.clone();
    let (server, url) = make_server(move |_, response| {
        counted.fetch_add(1, Ordering::SeqCst);
        response
            .headers_mut()
            .insert("cache-control", "no-store".parse().unwrap());
        *response.body_mut() = make_body(b"preloaded".to_vec());
    });

    let (time_sender, _time_receiver) = generic_channel::channel().unwrap();
    let (memory_sender, _memory_receiver) = generic_channel::channel().unwrap();
    let directory = TempDir::new().unwrap();
    let (thread, _private_thread) = new_core_resource_thread(
        None,
        ProfilerChan(Some(time_sender)),
        MemProfilerChan(memory_sender),
        create_generic_embedder_proxy(),
        directory.path().to_owned(),
        directory.path().to_owned(),
        CACertificates::Default,
        false, /* ignore_certificate_errors */
        Arc::new(ProtocolRegistry::default()),
    );

    let request = || {
        RequestBuilder::new(Some(TEST_WEBVIEW_ID), url.clone(), Referrer::NoReferrer)
            .origin(url.origin())
            .pipeline_id(noted_page())
            .policy_container(Default::default())
    };
    let preload = || {
        let id = PreloadId::default();
        fetch(&thread, request().preload_id(id.clone()));
        id
    };
    // A request of the page whose document has the preload `id` for the address.
    let consume = |id: &PreloadId| {
        let mut client = RequestClient {
            preloaded_resources: Default::default(),
            policy_container: Default::default(),
            origin: Origin::Origin(url.origin()),
            is_nested_browsing_context: false,
            insecure_requests_policy: InsecureRequestsPolicy::DoNotUpgrade,
            upgrade_insecure_navigations_set: Default::default(),
            has_trustworthy_ancestor_origin: false,
            network_partition_key: None,
            top_level_url: None,
        };
        client
            .preloaded_resources
            .insert(PreloadKey::new(&request()), id.clone());
        fetch(&thread, request().client(client));
    };
    let count = || fetches.load(Ordering::SeqCst);

    let ids: Vec<_> = (0..MOST_PRELOADS_OF_A_PAGE + 1)
        .map(|_| preload())
        .collect();
    assert_eq!(count(), MOST_PRELOADS_OF_A_PAGE + 1);

    // The newest is kept: using it fetches nothing.
    consume(ids.last().unwrap());
    assert_eq!(count(), MOST_PRELOADS_OF_A_PAGE + 1);
    // The oldest went over the bound: the address is fetched again.
    consume(&ids[0]);
    assert_eq!(count(), MOST_PRELOADS_OF_A_PAGE + 2);

    // The page goes, and its preloads with it.
    thread
        .send(CoreResourceMsg::ForgetPreloadsOfPage(TEST_PIPELINE_ID))
        .unwrap();
    consume(&ids[1]);
    assert_eq!(count(), MOST_PRELOADS_OF_A_PAGE + 3);

    // A preload of the page that arrives only now is not kept: using it fetches again.
    let late = preload();
    consume(&late);
    assert_eq!(count(), MOST_PRELOADS_OF_A_PAGE + 5);

    let (sender, receiver) = generic_channel::oneshot().unwrap();
    thread.send(CoreResourceMsg::Exit(sender)).unwrap();
    receiver.recv().unwrap();
    let _ = server.close();
}
