// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Identifiers, file tokens and blobs: what a content process may name (issue #397, F1 and F2 of
//! `docs/design/process-broker.md`; checks 19 to 25).
//!
//! One test for each check, and in each a table with one row for each message (arm) that the
//! check covers: what a process that holds the number may do, what another process and a process
//! that was never given it may not, and the answer that a refused message gets. As for #95 and
//! #396, each arm was shown to be needed by making it pass everything, alone (see the
//! design note), and the tests name the function that the arm is in.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use cookie::Cookie;
use embedder_traits::{
    EmbedderControlId, EmbedderControlResponse, EmbedderMsg, EventLoopWaker, FilePickerRequest,
};
use hyper_serde::Serde;
use net_traits::blob_url_store::{BlobBuf, BlobResolver, BlobURLStoreError, UrlWithBlobClaim};
use net_traits::filemanager_thread::{
    FileManagerThreadError, FileManagerThreadMsg, GetTokenForFileReply, RelativePos,
};
use net_traits::policy_container::BlobUrlPolicy;
use net_traits::request::{
    InsecureRequestsPolicy, Origin, PreloadId, PreloadKey, PreloadedResources, RedirectMode,
    Referrer, RequestBuilder, RequestClient, RequestId, RequestMode,
};
use net_traits::{
    BlobTokenRefreshRequest, BlobTokenRevocationRequest, CookieSource, CoreResourceMsg,
    FetchChannels, FetchResponseMsg, ResourceThreads,
};
use preck_broker::{
    MOST_REFUSALS_IN_WINDOW, ProcessRecord, RELEASED_GRACE, Refused, admit, constellation, files,
    resource, storage,
};
use servo_base::Epoch;
use servo_base::generic_channel::{GenericCallback, GenericSender, channel};
use servo_base::id::{
    CookieStoreId, HistoryStateId, Index, PainterId, PipelineId, PipelineNamespace,
    PipelineNamespaceId, TEST_WEBVIEW_ID, WebViewId,
};
use servo_constellation_traits::{HistoryEntryKey, ScriptToConstellationMessage};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::{ImmutableOrigin, ServoUrl};
use storage_traits::StorageThreads;
use storage_traits::webstorage_thread::WebStorageThreadMsg;
use uuid::Uuid;
use webrender_api::IdNamespace;

#[path = "support/claim_on.rs"]
mod claim_on;
use claim_on::claim_on;
#[path = "support/never_ends.rs"]
mod never_ends;

/// How long a test waits for a message that must arrive.
const PATIENCE: Duration = Duration::from_secs(60);

/// How long it waits to see that one does not.
const NOT_LONG: Duration = Duration::from_millis(400);

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

fn own() -> ServoUrl {
    url("http://www.own.example/page.html")
}

fn other() -> ServoUrl {
    url("https://shop.other.example/basket")
}

fn origin(url: &ServoUrl) -> ImmutableOrigin {
    url.origin()
}

/// A process that holds one site and nothing else.
fn holding_one_site() -> Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    record.hold_url(&own());
    // The page that the requests of the tests are for, in the tab that they name.
    record.hold_pipeline(pipeline(900), TEST_WEBVIEW_ID, &own());
    record
}

/// The namespace that numbers are made in is one for each thread, and each test runs on a thread
/// of its own. The numbers of cookie listeners and history states are owned for the whole
/// program (checks 20 and 21), so each thread takes a namespace that no other test has.
fn a_namespace_of_its_own() {
    static NEXT_NAMESPACE: AtomicU32 = AtomicU32::new(40_000);
    thread_local! {
        static INSTALLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    INSTALLED.with(|installed| {
        if !installed.replace(true) {
            let namespace = NEXT_NAMESPACE.fetch_add(1, Ordering::Relaxed);
            PipelineNamespace::install(PipelineNamespaceId(namespace));
        }
    });
}

fn cookie_store_id() -> CookieStoreId {
    a_namespace_of_its_own();
    CookieStoreId::new()
}

fn history_state_id() -> HistoryStateId {
    a_namespace_of_its_own();
    HistoryStateId::new()
}

fn webview() -> WebViewId {
    a_namespace_of_its_own();
    static NEXT_PAINTER: AtomicU32 = AtomicU32::new(100);
    WebViewId::new(PainterId::from(IdNamespace(
        NEXT_PAINTER.fetch_add(1, Ordering::Relaxed),
    )))
}

fn pipeline(index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(7),
        index: Index::new(index).expect("an index"),
    }
}

fn refused_as(result: Result<(), Refused>, message: &str) -> String {
    let refused = result.expect_err(&format!("{message} must be refused"));
    assert_eq!(refused.message, message);
    refused.reason
}

// ---------------------------------------------------------------------------------------------
// Check 19: requests.

/// A `Fetch` that the process makes and the first process passes on: the id of its request.
fn fetch_of(record: &Arc<ProcessRecord>) -> RequestId {
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(own()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(origin(&own()));
    let id = builder.id;
    assert!(
        resource::rule(
            record,
            CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch)
        )
        .is_some(),
        "a request for the process's own origin is passed on"
    );
    id
}

/// Check 19, `requests_of_the_process` in `src/resource.rs`: `Cancel` and
/// `SetResponseBackpressure` name only requests that the process made.
#[test]
fn check_19_a_request_that_the_process_did_not_make_is_not_its_to_cancel() {
    let mine = holding_one_site();
    let another = holding_one_site();
    let made = fetch_of(&mine);
    let theirs = fetch_of(&another);
    let never = RequestId::default();

    type Arm = (&'static str, fn(Vec<RequestId>) -> CoreResourceMsg);
    let arms: [Arm; 2] = [
        ("Cancel", CoreResourceMsg::Cancel),
        ("SetResponseBackpressure", |ids| {
            CoreResourceMsg::SetResponseBackpressure(ids[0], 4096)
        }),
    ];
    for (name, message) in arms {
        resource::check(&mine, &message(vec![made]))
            .unwrap_or_else(|refused| panic!("{name} of its own request: {}", refused.reason));
        // Another process's request, and one that nobody made: refused, with the number named.
        for foreign in [theirs, never] {
            let reason = refused_as(resource::check(&mine, &message(vec![foreign])), name);
            assert!(reason.contains(&foreign.0.to_string()), "{reason}");
        }
        // One foreign request among its own is refused as a whole (`Cancel` takes a list).
        refused_as(resource::check(&mine, &message(vec![theirs, made])), name);
        // And so is a list whose first request is its own (`Cancel` names all of them).
        if name == "Cancel" {
            refused_as(resource::check(&mine, &message(vec![made, theirs])), name);
        }
        // And the other process, which made the other request, may not name this one.
        refused_as(resource::check(&another, &message(vec![made])), name);
        resource::check(&another, &message(vec![theirs]))
            .unwrap_or_else(|refused| panic!("{name} of the other's own: {}", refused.reason));
    }
    // A cancel of nothing is nothing.
    resource::check(&mine, &CoreResourceMsg::Cancel(Vec::new())).expect("nothing to cancel");

    // Through the gate's rule: refused and dropped, counted, and the process's own goes on.
    assert!(resource::rule(&mine, CoreResourceMsg::Cancel(vec![theirs])).is_none());
    assert_eq!(mine.refused(), 1);
    assert!(resource::rule(&mine, CoreResourceMsg::Cancel(vec![made])).is_some());
    assert_eq!(mine.refused(), 1);
}

/// Check 19, `note_passed` in `src/resource.rs` for `FetchRedirect`: a request that the process
/// follows a redirect with is its own as well, and a request that was refused is not.
#[test]
fn check_19_a_request_is_the_processs_when_it_was_passed_on_and_not_when_it_was_refused() {
    let record = holding_one_site();
    let (from, to) = (
        url("http://www.own.example/old"),
        url("http://b.example/new"),
    );
    let page = pipeline(1);
    record.hold_pipeline(page, TEST_WEBVIEW_ID, &own());
    record.hold_answer(page, &from, Some(&to));
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(from.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(origin(&own()))
    .mode(net_traits::request::RequestMode::Navigate)
    .pipeline_id(Some(page))
    .redirect_mode(net_traits::request::RedirectMode::Manual);
    let followed = builder.id;
    let answer = net_traits::response::ResponseInit {
        url: from,
        headers: http::HeaderMap::from_iter([(
            http::header::LOCATION,
            http::HeaderValue::from_str(to.as_str()).expect("a header"),
        )]),
        status_code: 302,
        referrer: None,
        location_url: Some(Ok(to)),
    };
    let callback = GenericCallback::new(|_| {}).expect("a callback");
    assert!(!record.made_request(&followed));
    let message = CoreResourceMsg::FetchRedirect(builder, answer, callback);
    assert!(resource::rule(&record, message).is_some());
    assert!(record.made_request(&followed));

    // A request that a rule refused is not remembered: a `file:` request of a page that is not a
    // `file:` page (check 4).
    let refused = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(url("file:///etc/passwd")).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(origin(&own()));
    let not_made = refused.id;
    let message = CoreResourceMsg::Fetch(refused, FetchChannels::Prefetch);
    assert!(resource::rule(&record, message).is_none());
    assert!(!record.made_request(&not_made));
}

// ---------------------------------------------------------------------------------------------
// Check 12: whose answer the network kept.

/// A request of a page at `own()`, for `of`. Its answer is kept under `keep`, and its client names
/// the numbers in `names` as kept answers, each for an address of its own.
fn preloading(of: &ServoUrl, keep: Option<&PreloadId>, names: &[&PreloadId]) -> CoreResourceMsg {
    let request = |address: &ServoUrl| {
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(address.clone()).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .mode(RequestMode::SameOrigin)
    };
    let preloaded_resources: PreloadedResources = names
        .iter()
        .enumerate()
        .map(|(index, id)| {
            let address = url(&format!("http://www.own.example/{index}.json"));
            (PreloadKey::new(&request(&address)), (*id).clone())
        })
        .collect();
    let mut builder = request(of).client(RequestClient {
        preloaded_resources,
        policy_container: Default::default(),
        origin: Origin::Origin(origin(&own())),
        is_nested_browsing_context: false,
        insecure_requests_policy: InsecureRequestsPolicy::DoNotUpgrade,
        upgrade_insecure_navigations_set: Default::default(),
        has_trustworthy_ancestor_origin: false,
        network_partition_key: None,
        top_level_url: None,
    });
    builder.preload_id = keep.cloned();
    let callback = GenericCallback::new(|_: Result<FetchResponseMsg, _>| {}).expect("a callback");
    CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback))
}

/// What goes to the network of `message`: the number that its answer is kept under, and the kept
/// answers that it names.
fn passed_on(
    record: &Arc<ProcessRecord>,
    message: CoreResourceMsg,
) -> (Option<PreloadId>, Vec<PreloadId>) {
    let Some(CoreResourceMsg::Fetch(builder, _)) = resource::rule(record, message) else {
        panic!("passed on: {:?}", record.refusals())
    };
    let client = builder.client.expect("the client goes on");
    let names = client.preloaded_resources.into_values().collect();
    (builder.preload_id, names)
}

/// The number that the network keeps the answer under which `record`'s process calls `id`.
fn kept_as(record: &Arc<ProcessRecord>, id: &PreloadId) -> PreloadId {
    let (kept, _) = passed_on(record, preloading(&own(), Some(id), &[]));
    kept.expect("the answer is kept")
}

/// The kept answers that a request of `record`'s process which names `names` goes on with.
fn names_passed_on(record: &Arc<ProcessRecord>, names: &[&PreloadId]) -> Vec<PreloadId> {
    passed_on(record, preloading(&own(), None, names)).1
}

/// Check 12, `number_kept_answers` in `src/resource.rs`: the network has one store of kept answers
/// for all processes, and the number of each is the first process's.
#[test]
fn check_12_an_answer_that_was_kept_for_another_process_is_neither_named_nor_replaced() {
    let (first, second) = (holding_one_site(), holding_one_site());
    let (one, two) = (PreloadId::default(), PreloadId::default());
    let (first_kept, second_kept) = (kept_as(&first, &one), kept_as(&second, &two));

    // The network is given a number that the process did not send.
    assert!(![&one, &two].contains(&&first_kept));
    assert!(![&one, &two].contains(&&second_kept));

    // Each goes on with its own answer only, also when it names the network's own numbers.
    let names = [&one, &two, &first_kept, &second_kept];
    assert_eq!(
        names_passed_on(&first, &names),
        std::slice::from_ref(&first_kept)
    );
    assert_eq!(
        names_passed_on(&second, &names),
        std::slice::from_ref(&second_kept)
    );

    // The second has an answer kept under the first's number, and under the network's: neither
    // takes the place of the first's answer, and each of them names only its own.
    for id in [&one, &first_kept] {
        let kept = kept_as(&second, id);
        assert!(![&one, &first_kept].contains(&&kept));
        assert_eq!(names_passed_on(&second, &[id]), [kept]);
        assert_eq!(
            names_passed_on(&first, &[&one]),
            std::slice::from_ref(&first_kept)
        );
    }

    // Nor does a prefetch, which goes to the network through a channel of its own: the number is
    // the first process's there too, and the names are translated.
    for id in [&one, &first_kept] {
        let CoreResourceMsg::Fetch(builder, _) =
            preloading(&own(), Some(id), &[&one, &first_kept, &two])
        else {
            unreachable!("a fetch")
        };
        let prefetch = CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch);
        let named_before = names_passed_on(&second, &[&one, &first_kept, &two]);
        let (kept, names) = passed_on(&second, prefetch);
        let kept = kept.expect("the answer is kept");
        assert!(![&one, &first_kept].contains(&&kept));
        assert!(!names.contains(&first_kept));
        assert_eq!(names.len(), named_before.len());
        assert!(names.iter().all(|name| named_before.contains(name)));
        assert_eq!(names_passed_on(&second, &[id]), [kept]);
        assert_eq!(
            names_passed_on(&first, &[&one]),
            std::slice::from_ref(&first_kept)
        );
    }

    // A number that the process uses again is a new one for the network, and means that one now.
    let again = kept_as(&first, &one);
    assert_ne!(again, first_kept);
    assert_eq!(
        names_passed_on(&first, &[&one]),
        std::slice::from_ref(&again)
    );

    // A request does not name its own answer, which it would wait for.
    let itself = PreloadId::default();
    let (kept, names) = passed_on(&first, preloading(&own(), Some(&itself), &[&itself]));
    assert!(kept.is_some());
    assert!(names.is_empty());
    assert_eq!((first.refused(), second.refused()), (0, 0));
}

/// Check 12, the memory of the record: the oldest kept answer is forgotten first.
#[test]
fn check_12_the_oldest_kept_answer_is_forgotten_first() {
    let record = holding_one_site();
    let ids: Vec<PreloadId> = (0..preck_broker::MOST_KEPT_ANSWERS + 1)
        .map(|_| PreloadId::default())
        .collect();
    let kept: Vec<PreloadId> = ids.iter().map(|id| kept_as(&record, id)).collect();
    assert_eq!(record.kept_answers(), preck_broker::MOST_KEPT_ANSWERS);
    let all: Vec<&PreloadId> = ids.iter().collect();
    let named = names_passed_on(&record, &all);
    assert_eq!(named.len(), preck_broker::MOST_KEPT_ANSWERS);
    assert!(!named.contains(&kept[0]), "the oldest is forgotten");
    assert!(kept[1..].iter().all(|id| named.contains(id)));

    // A number that is used again and again takes one place.
    for _ in 0..3 {
        kept_as(&record, &ids[1]);
    }
    assert_eq!(record.kept_answers(), preck_broker::MOST_KEPT_ANSWERS);
    assert_eq!(names_passed_on(&record, &[&ids[2]]), [kept[2].clone()]);
}

/// Check 12: a request that is refused leaves no number behind, and neither does a process that has
/// ended, nor one that sends its last messages after that.
#[test]
fn check_12_the_numbers_of_kept_answers_go_with_the_process() {
    let record = holding_one_site();
    // A navigation to an address that nobody named (check 8).
    let CoreResourceMsg::Fetch(builder, channels) =
        preloading(&own(), Some(&PreloadId::default()), &[])
    else {
        unreachable!("a fetch")
    };
    // It is for the process's own page in its own tab, so check 42 lets it through to check 8.
    let builder = builder
        .mode(RequestMode::Navigate)
        .redirect_mode(RedirectMode::Manual)
        .pipeline_id(Some(pipeline(900)));
    let navigation = CoreResourceMsg::Fetch(builder, channels);
    assert!(resource::rule(&record, navigation).is_none());
    let reason = &record.refusals()[0].reason;
    assert!(reason.contains("did not put in it"), "{reason}");
    assert_eq!(record.kept_answers(), 0);

    let id = PreloadId::default();
    kept_as(&record, &id);
    assert_eq!(record.kept_answers(), 1);
    record.close();
    assert_eq!(record.kept_answers(), 0);
    // Nothing is passed on for it any more (#532), and it notes nothing.
    assert!(resource::rule(&record, preloading(&own(), Some(&id), &[&id])).is_none());
    assert_ne!(record.keep_answer(&id), id);
    assert_eq!(record.kept_answers(), 0);
}

/// Check 12, `number_kept_answers`: a page notes the number of a preload that was refused as
/// well, and its later requests, which all name it, go on.
#[test]
fn check_12_a_preload_that_was_refused_does_not_stop_the_later_requests_of_its_page() {
    let record = holding_one_site();
    let id = PreloadId::default();
    let refused = preloading(&url("file:///etc/passwd"), Some(&id), &[]);
    assert!(resource::rule(&record, refused).is_none());
    assert!(names_passed_on(&record, &[&id]).is_empty());
}

/// Check 12, `number_kept_answers` for `FetchRedirect`: the network gets a new number here too.
#[test]
fn check_12_a_redirect_does_not_use_the_number_of_a_kept_answer_again() {
    let record = holding_one_site();
    let to = url("http://www.own.example/next.html");
    let page = pipeline(1);
    record.hold_pipeline(page, TEST_WEBVIEW_ID, &own());
    let redirect = |keep: &PreloadId| {
        let mut builder = RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(own()).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(origin(&own()))
        .mode(RequestMode::Navigate)
        .pipeline_id(Some(page))
        .redirect_mode(RedirectMode::Manual);
        builder.preload_id = Some(keep.clone());
        let answer = net_traits::response::ResponseInit {
            url: own(),
            headers: http::HeaderMap::from_iter([(
                http::header::LOCATION,
                http::HeaderValue::from_str(to.as_str()).expect("a header"),
            )]),
            status_code: 302,
            referrer: None,
            location_url: Some(Ok(to.clone())),
        };
        let callback =
            GenericCallback::new(|_: Result<FetchResponseMsg, _>| {}).expect("a callback");
        CoreResourceMsg::FetchRedirect(builder, answer, callback)
    };
    let id = PreloadId::default();
    let kept = kept_as(&record, &id);
    for sent in [&id, &kept] {
        record.hold_answer(page, &own(), Some(&to));
        let Some(CoreResourceMsg::FetchRedirect(builder, ..)) =
            resource::rule(&record, redirect(sent))
        else {
            panic!("passed on: {:?}", record.refusals())
        };
        let number = builder.preload_id.expect("the answer is kept");
        assert!(![&id, &kept].contains(&&number));
    }
}

/// Check 19, the memory of the record: the oldest request is forgotten first, and the number that
/// is kept does not grow with the requests that are made.
#[test]
fn check_19_the_oldest_request_is_forgotten_first() {
    let record = holding_one_site();
    let first = RequestId::default();
    record.note_request(first);
    let mut last = first;
    for _ in 0..preck_broker::MOST_REQUESTS {
        last = RequestId::default();
        record.note_request(last);
    }
    assert!(!record.made_request(&first));
    assert!(record.made_request(&last));
    // Noting a request again does not make it newer, or twice as heavy.
    record.note_request(last);
    assert!(record.made_request(&last));
}

/// Check 19, `pipeline_of_the_process` in `src/resource.rs`: the keep-alive records of a page.
#[test]
fn check_19_the_keep_alive_records_of_another_processs_page_are_not_asked_about() {
    let record = holding_one_site();
    let (webview, page, foreign) = (webview(), pipeline(1), pipeline(2));
    record.hold_pipeline(page, webview, &own());
    let message = |pipeline| {
        let (reply, answer) = channel::<u64>().expect("a channel");
        (
            CoreResourceMsg::TotalSizeOfInFlightKeepAliveRecords(pipeline, reply),
            answer,
        )
    };
    let (asked, _answer) = message(page);
    resource::check(&record, &asked).expect("its own page");
    let (asked, answer) = message(foreign);
    let reason = refused_as(
        resource::check(&record, &asked),
        "TotalSizeOfInFlightKeepAliveRecords",
    );
    assert!(reason.contains("did not put in it"), "{reason}");
    // The page that asks is answered (with nothing in flight), and the question is not passed on.
    assert!(resource::rule(&record, asked).is_none());
    assert_eq!(
        answer.try_recv_timeout(PATIENCE).ok().expect("an answer"),
        0
    );
}

// ---------------------------------------------------------------------------------------------
// Check 20: cookie listeners.

type ListenerArm = (&'static str, fn(CookieStoreId) -> CoreResourceMsg);

fn listener_arms() -> [ListenerArm; 4] {
    [
        ("GetCookieDataForUrlAsync", |id| {
            CoreResourceMsg::GetCookieDataForUrlAsync(id, own(), None)
        }),
        ("GetAllCookieDataForUrlAsync", |id| {
            CoreResourceMsg::GetAllCookieDataForUrlAsync(id, own(), None)
        }),
        ("SetCookieForUrlAsync", |id| {
            CoreResourceMsg::SetCookieForUrlAsync(
                id,
                own(),
                Serde(Cookie::new("a", "b")),
                CookieSource::NonHTTP,
            )
        }),
        (
            "RemoveCookieListener",
            CoreResourceMsg::RemoveCookieListener,
        ),
    ]
}

fn new_cookie_listener(id: CookieStoreId) -> CoreResourceMsg {
    let callback = GenericCallback::new(|_| {}).expect("a callback");
    CoreResourceMsg::NewCookieListener(id, callback, own())
}

/// Check 20, `cookie_listener_of_the_process` and `cookie_listener_that_is_free` in
/// `src/resource.rs`.
#[test]
fn check_20_a_cookie_listener_that_another_process_registered_is_not_the_processs_to_use() {
    let (first, second) = (holding_one_site(), holding_one_site());
    let id = cookie_store_id();
    let unregistered = cookie_store_id();

    // Nobody has it yet: nobody may use it, and either may register it.
    for (name, message) in listener_arms() {
        refused_as(resource::check(&first, &message(id)), name);
    }
    resource::check(&second, &new_cookie_listener(id)).expect("a number that nobody has");
    // The first registers it, through the rule of the gate.
    assert!(resource::rule(&first, new_cookie_listener(id)).is_some());
    assert!(first.owns_cookie_listener(&id));

    for (name, message) in listener_arms() {
        resource::check(&first, &message(id))
            .unwrap_or_else(|refused| panic!("{name} of its own listener: {}", refused.reason));
        let reason = refused_as(resource::check(&second, &message(id)), name);
        assert!(reason.contains("did not register"), "{reason}");
        // A number that nobody registered is nobody's.
        refused_as(resource::check(&first, &message(unregistered)), name);
    }
    // The second may not take the first's number over: the first's listener would be replaced, and
    // the answers about the first's cookies would go to the second.
    let reason = refused_as(
        resource::check(&second, &new_cookie_listener(id)),
        "NewCookieListener",
    );
    assert!(reason.contains("another process"), "{reason}");
    assert!(resource::rule(&second, new_cookie_listener(id)).is_none());
    assert_eq!(second.refused(), 1);
    assert!(first.owns_cookie_listener(&id));
    assert!(!second.owns_cookie_listener(&id));

    // Two processes that register one number at once both pass the check above; the claim is what
    // decides, and the one that comes second does not get it.
    assert!(!second.claim_cookie_listener(id));
    assert!(first.owns_cookie_listener(&id));
    assert!(!second.owns_cookie_listener(&id));

    // The first removes it: it is nobody's, and the second may register the number.
    assert!(resource::rule(&first, CoreResourceMsg::RemoveCookieListener(id)).is_some());
    assert!(!first.owns_cookie_listener(&id));
    resource::check(&second, &new_cookie_listener(id)).expect("a number that nobody has now");
}

/// Check 20: the listeners of a process go with it.
#[test]
fn check_20_the_listeners_of_a_process_go_when_it_does() {
    let (first, second) = (holding_one_site(), holding_one_site());
    let id = cookie_store_id();
    assert!(resource::rule(&first, new_cookie_listener(id)).is_some());
    assert!(resource::check(&second, &new_cookie_listener(id)).is_err());
    first.close();
    assert!(!first.owns_cookie_listener(&id));
    assert!(resource::check(&second, &new_cookie_listener(id)).is_ok());
}

/// Check 20, `cookie_listener_of_the_process_or_left_behind` in `src/resource.rs`. The constellation
/// lets go of a process (`close`) just after it tells it to end, and the process's cookie store
/// removes its listeners as it ends: that message arrives after the record gave the listeners up
/// (it failed the Windows run of the first version).
#[test]
fn check_20_a_process_that_is_closed_may_still_remove_what_it_registered() {
    let (ending, another) = (holding_one_site(), holding_one_site());
    let (id, others, nobodys) = (cookie_store_id(), cookie_store_id(), cookie_store_id());
    assert!(resource::rule(&ending, new_cookie_listener(id)).is_some());
    assert!(resource::rule(&another, new_cookie_listener(others)).is_some());
    let remove = CoreResourceMsg::RemoveCookieListener;

    // While it runs, a number that nobody holds is not the process's to remove.
    assert!(!ending.is_closed());
    assert!(resource::rule(&ending, remove(nobodys)).is_none());
    assert_eq!(ending.refused(), 1);

    ending.close();
    assert!(ending.is_closed());
    assert!(!another.is_closed());
    assert!(!ending.owns_cookie_listener(&id));
    // Its own removal, which arrives after `close`, is passed on, and it is not refused.
    assert!(resource::rule(&ending, remove(id)).is_some());
    assert_eq!(ending.refused(), 1, "only the removal before `close`");
    // Another process's listener is still not its to remove, and none of the other messages that
    // name a listener is passed on for a closed process.
    let reason = refused_as(
        resource::check(&ending, &remove(others)),
        "RemoveCookieListener",
    );
    assert!(reason.contains("did not register"), "{reason}");
    assert!(another.owns_cookie_listener(&others));
    for (name, message) in listener_arms() {
        if name != "RemoveCookieListener" {
            refused_as(resource::check(&ending, &message(id)), name);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Check 21: history states.

/// A message of the network about a history state, and the receiver of the answer that the process
/// is waiting for (only `GetHistoryState` has one).
type HistoryArm = (
    &'static str,
    fn(HistoryStateId) -> (CoreResourceMsg, mpsc::Receiver<Option<Vec<u8>>>),
);

fn history_arms() -> [HistoryArm; 3] {
    fn get(id: HistoryStateId) -> (CoreResourceMsg, mpsc::Receiver<Option<Vec<u8>>>) {
        let (reply, answer) = watched::<Option<Vec<u8>>>();
        (CoreResourceMsg::GetHistoryState(id, reply), answer)
    }
    fn set(id: HistoryStateId) -> (CoreResourceMsg, mpsc::Receiver<Option<Vec<u8>>>) {
        (
            CoreResourceMsg::SetHistoryState(id, vec![1, 2, 3], watched::<()>().0),
            mpsc::channel().1,
        )
    }
    fn remove(id: HistoryStateId) -> (CoreResourceMsg, mpsc::Receiver<Option<Vec<u8>>>) {
        (
            CoreResourceMsg::RemoveHistoryStates(vec![id]),
            mpsc::channel().1,
        )
    }
    [
        ("GetHistoryState", get),
        ("SetHistoryState", set),
        ("RemoveHistoryStates", remove),
    ]
}

/// Check 21, `history_state_of_the_process` and `history_state_that_is_free` in
/// `src/resource.rs`.
#[test]
fn check_21_a_history_state_that_another_process_set_is_not_the_processs_to_use() {
    let (first, second) = (holding_one_site(), holding_one_site());
    let id = history_state_id();
    let nobodys = history_state_id();

    // A state that nobody set cannot be read or removed (there is nothing to), and either process
    // may set it.
    for (name, arm) in history_arms() {
        let (message, _) = arm(nobodys);
        let result = resource::check(&first, &message);
        if name == "SetHistoryState" {
            result.expect("a number that nobody has is free to set");
        } else {
            refused_as(result, name);
        }
    }
    // The first sets it, through the rule of the gate.
    let (message, _) = history_arms()[1].1(id);
    assert!(resource::rule(&first, message).is_some());
    assert!(first.owns_history_state(&id));

    for (name, arm) in history_arms() {
        let (message, _) = arm(id);
        resource::check(&first, &message)
            .unwrap_or_else(|refused| panic!("{name} of its own state: {}", refused.reason));
        let (message, _) = arm(id);
        let reason = refused_as(resource::check(&second, &message), name);
        assert!(
            reason.contains("did not set") || reason.contains("another process"),
            "{reason}"
        );
    }
    // A list is refused as a whole if one of the states in it is another process's.
    let both = CoreResourceMsg::RemoveHistoryStates(vec![id, nobodys]);
    refused_as(resource::check(&first, &both), "RemoveHistoryStates");
    resource::check(&first, &CoreResourceMsg::RemoveHistoryStates(Vec::new()))
        .expect("nothing to remove");

    // The question of the second process is answered with no state, as for a page that has none,
    // and is not passed on.
    let (message, answer) = history_arms()[0].1(id);
    assert!(resource::rule(&second, message).is_none());
    assert_eq!(second.refused(), 1);
    assert_eq!(answer.recv_timeout(PATIENCE).expect("an answer"), None);

    // So is its setting of the number: a page waits for that answer too (#2923).
    let (stored, answer) = watched::<()>();
    let set = CoreResourceMsg::SetHistoryState(id, Vec::new(), stored);
    assert!(resource::rule(&second, set).is_none());
    answer.recv_timeout(PATIENCE).expect("an answer");

    // Two processes that set one number at once both pass the check; the claim decides, and the
    // one that comes second does not get it.
    assert!(!second.claim_history_state(id));
    assert!(first.owns_history_state(&id));
    assert!(!second.owns_history_state(&id));

    // Removing it lets it go: the first no longer has it, and the second may set the number.
    let (message, _) = history_arms()[2].1(id);
    assert!(resource::rule(&first, message).is_some());
    assert!(!first.owns_history_state(&id));
    let (message, _) = history_arms()[1].1(id);
    resource::check(&second, &message).expect("free again");
}

/// Check 20 and 21, `may_make_numbers_in` in `src/record.rs`, used by `cookie_listener_that_is_free`
/// and `history_state_that_is_free` in `src/resource.rs`. The numbers of a counter are made in the
/// sending process's namespace, so the next ones of another process are easy to guess; a process
/// that takes them first leaves the other without its back and forward state and its cookie store
/// (found by the second review).
#[test]
fn check_21_a_process_cannot_take_the_history_state_or_cookie_store_numbers_of_another() {
    // The numbers of the victim: made in the namespace of this thread, which is the victim's.
    let (victims_history, victims_cookies) = (history_state_id(), cookie_store_id());
    let victim = holding_one_site();
    victim.set_own_namespace(victims_history.namespace_id);
    assert_eq!(victims_history.namespace_id, victims_cookies.namespace_id);
    let attacker = holding_one_site();
    attacker.set_own_namespace(PipelineNamespaceId(victims_history.namespace_id.0 + 1));

    let set = |id| CoreResourceMsg::SetHistoryState(id, vec![1, 2, 3], watched::<()>().0);
    let listen = |id| {
        let listener = GenericCallback::new(|_| {}).expect("a callback");
        CoreResourceMsg::NewCookieListener(id, listener, own())
    };
    let get = |id| {
        let (reply, answer) = watched::<Option<Vec<u8>>>();
        (CoreResourceMsg::GetHistoryState(id, reply), answer)
    };

    // The process that is not the victim takes the numbers: refused, and not its own afterwards.
    let reason = refused_as(
        resource::check(&attacker, &set(victims_history)),
        "SetHistoryState",
    );
    assert!(reason.contains("namespace that is not its own"), "{reason}");
    let reason = refused_as(
        resource::check(&attacker, &listen(victims_cookies)),
        "NewCookieListener",
    );
    assert!(reason.contains("namespace that is not its own"), "{reason}");
    assert!(resource::rule(&attacker, set(victims_history)).is_none());
    assert!(resource::rule(&attacker, listen(victims_cookies)).is_none());
    assert_eq!(attacker.refused(), 2);
    assert!(!attacker.owns_history_state(&victims_history));
    assert!(!attacker.owns_cookie_listener(&victims_cookies));

    // Nor may it name the number to the constellation, which stores and deletes states by the
    // numbers that it is told (#1600).
    let pushed = |id| {
        let message = ScriptToConstellationMessage::PushHistoryState(
            id,
            own(),
            own(),
            HistoryEntryKey::new(),
        );
        (TEST_WEBVIEW_ID, pipeline(900), message)
    };
    let replaced = |id| {
        let message = ScriptToConstellationMessage::ReplaceHistoryState(id, own());
        (TEST_WEBVIEW_ID, pipeline(900), message)
    };
    for (name, message) in [
        ("PushHistoryState", pushed(victims_history)),
        ("ReplaceHistoryState", replaced(victims_history)),
    ] {
        let reason = refused_as(constellation::check(&attacker, &message), name);
        assert!(reason.contains("namespace that is not its own"), "{reason}");
    }
    assert!(constellation::check(&victim, &pushed(victims_history)).is_ok());
    assert!(constellation::check(&victim, &replaced(victims_history)).is_ok());

    // The victim's own set, get and listener pass.
    assert!(resource::rule(&victim, set(victims_history)).is_some());
    let (message, answer) = get(victims_history);
    assert!(resource::rule(&victim, message).is_some());
    drop(answer);
    assert!(resource::rule(&victim, listen(victims_cookies)).is_some());
    assert_eq!(victim.refused(), 0);
    assert!(victim.owns_history_state(&victims_history));
    assert!(victim.owns_cookie_listener(&victims_cookies));

    // A record with no namespace (a worker's manager) is not told its numbers' namespace.
    let (unnamed, history, cookies) = (holding_one_site(), history_state_id(), cookie_store_id());
    assert!(resource::check(&unnamed, &set(history)).is_ok());
    assert!(resource::check(&unnamed, &listen(cookies)).is_ok());
}

// ---------------------------------------------------------------------------------------------
// Check 22: the session storage of a web view.

/// Check 22, `copy_that_the_constellation_allowed` in `src/storage.rs`. The session storage of a
/// tab is replaced whole by a copy, so holding a page of both web views is not enough: a frame of
/// another site in the victim's tab is a page of that web view too (found by the second review).
#[test]
fn check_22_a_frame_cannot_replace_the_session_storage_of_its_tab() {
    let record = holding_one_site();
    // The process holds a tab of its own and an ad frame in the victim's tab (a page of each).
    let (own_tab, victims_tab, opened, foreign) = (webview(), webview(), webview(), webview());
    record.hold_pipeline(pipeline(1), own_tab, &own());
    record.hold_pipeline(pipeline(2), victims_tab, &own());
    record.hold_pipeline(pipeline(3), opened, &own());
    // The constellation made `opened` for a window that a page of `own_tab` opened.
    record.allow_session_storage_copy(own_tab, opened, pipeline(3));

    let clone = |src, dest| {
        let (sender, answer) = channel::<()>().expect("a channel");
        (WebStorageThreadMsg::Clone { sender, src, dest }, answer)
    };

    // (what the row says, source, destination)
    let refused_rows = [
        (
            "a copy into the tab that a frame of the process sits in",
            own_tab,
            victims_tab,
        ),
        ("the victim's tab as the source", victims_tab, own_tab),
        (
            "the tab of the opened window the wrong way",
            opened,
            own_tab,
        ),
        (
            "the opener of a window that the frame did not open",
            victims_tab,
            opened,
        ),
        ("the same web view", own_tab, own_tab),
        (
            "a web view of another process as the source",
            foreign,
            opened,
        ),
        (
            "a web view of another process as the destination",
            own_tab,
            foreign,
        ),
    ];
    let mut refused = 0;
    for (row, src, dest) in refused_rows {
        let (message, answer) = clone(src, dest);
        let result = storage::check_web_storage(&record, &message);
        let reason = refused_as_clone(result, row);
        assert!(reason.contains("not a window"), "{row}: {reason}");
        // Not passed on, counted, and the page that waits for the copy is answered.
        assert!(
            storage::web_storage_rule(&record, message).is_none(),
            "{row}"
        );
        refused += 1;
        assert_eq!(record.refused(), refused, "{row}");
        answer
            .try_recv_timeout(PATIENCE)
            .ok()
            .unwrap_or_else(|| panic!("{row}: an answer"));
    }

    // The copy for the window that the page opened is passed on, once.
    let (message, _) = clone(own_tab, opened);
    storage::check_web_storage(&record, &message).expect("the window that a page opened");
    // (Looking does not use it up.)
    storage::check_web_storage(&record, &message).expect("looked at again");
    assert!(storage::web_storage_rule(&record, message).is_some());
    assert_eq!(record.refused(), refused);
    let (message, answer) = clone(own_tab, opened);
    refused_as_clone(
        storage::check_web_storage(&record, &message),
        "the same copy again",
    );
    assert!(storage::web_storage_rule(&record, message).is_none());
    answer.try_recv_timeout(PATIENCE).ok().expect("an answer");
    assert_eq!(record.refused(), refused + 1);

    // A process that the constellation made no window in is allowed none, though it holds pages.
    let (other_process, theirs) = (holding_one_site(), webview());
    other_process.hold_pipeline(pipeline(4), own_tab, &own());
    other_process.hold_pipeline(pipeline(5), theirs, &own());
    let (message, _) = clone(own_tab, theirs);
    refused_as_clone(
        storage::check_web_storage(&other_process, &message),
        "a process that opened no window",
    );
}

/// Check 22, the permission of a copy ends with the first page of the window (found by the second
/// review, round 2). A process that holds the copy back (or never asks for it, because it opened
/// the window with no opener) must not be able to use it later, when the window shows a bank.
#[test]
fn check_22_a_copy_is_not_allowed_once_the_window_has_left_the_process() {
    let clone = |src, dest| {
        let (sender, answer) = channel::<()>().expect("a channel");
        (WebStorageThreadMsg::Clone { sender, src, dest }, answer)
    };
    // The process opens a window: the constellation gives the window a first page in it.
    let setup = || {
        let record = holding_one_site();
        let (own_tab, opened) = (webview(), webview());
        record.hold_pipeline(pipeline(1), own_tab, &own());
        record.hold_pipeline(pipeline(3), opened, &own());
        record.allow_session_storage_copy(own_tab, opened, pipeline(3));
        (record, own_tab, opened)
    };

    // Control: with the first page held, the copy passes, once.
    let (record, own_tab, opened) = setup();
    let (message, _) = clone(own_tab, opened);
    storage::check_web_storage(&record, &message).expect("the first page is still held");
    assert!(storage::web_storage_rule(&record, message).is_some());
    assert_eq!(record.refused(), 0);
    let (message, answer) = clone(own_tab, opened);
    assert!(storage::web_storage_rule(&record, message).is_none());
    answer.try_recv_timeout(PATIENCE).ok().expect("an answer");
    assert_eq!(record.refused(), 1);

    // The scenario: the window leaves the process (the constellation closes its first page here)
    // and a page of another site is shown in it, in a process that gives the pages of the tab to
    // the second record. The process, which held the copy back, now asks for it.
    let (record, own_tab, opened) = setup();
    let another_process = holding_one_site();
    another_process.hold_pipeline(pipeline(8), opened, &own());
    record.release_pipeline(pipeline(3));
    // The permission is gone though the pair is the one that was allowed, and the web view is
    // still one that the process held a page of a moment ago.
    let (message, answer) = clone(own_tab, opened);
    let reason = refused_as_clone(
        storage::check_web_storage(&record, &message),
        "the window has left the process",
    );
    assert!(reason.contains("not a window"), "{reason}");
    assert!(storage::web_storage_rule(&record, message).is_none());
    answer.try_recv_timeout(PATIENCE).ok().expect("an answer");
    assert_eq!(record.refused(), 1);
    // The page of the window held again later (a second page of that web view, or the first one
    // put back) does not bring the permission back.
    record.hold_pipeline(pipeline(9), opened, &own());
    record.hold_pipeline(pipeline(3), opened, &own());
    let (message, answer) = clone(own_tab, opened);
    refused_as_clone(
        storage::check_web_storage(&record, &message),
        "a second page of the window",
    );
    assert!(storage::web_storage_rule(&record, message).is_none());
    answer.try_recv_timeout(PATIENCE).ok().expect("an answer");
    assert_eq!(record.refused(), 2);
    // Nor has the process that now shows the window's page any permission to copy into it.
    let (message, answer) = clone(own_tab, opened);
    refused_as_clone(
        storage::check_web_storage(&another_process, &message),
        "the process that shows the window",
    );
    assert!(storage::web_storage_rule(&another_process, message).is_none());
    answer.try_recv_timeout(PATIENCE).ok().expect("an answer");
}

/// Check 22, the second end of the permission: the window shows another page than its first one,
/// though the first stays held (a process that asks for its navigation to be a push keeps the
/// first page in the session history). The constellation tells the record
/// (`end_session_storage_copy_into`) when the window's page changes.
#[test]
fn check_22_a_copy_is_not_allowed_once_the_window_shows_another_page() {
    let clone = |src, dest| {
        let (sender, answer) = channel::<()>().expect("a channel");
        (WebStorageThreadMsg::Clone { sender, src, dest }, answer)
    };
    let record = holding_one_site();
    let (own_tab, opened, other_window) = (webview(), webview(), webview());
    record.hold_pipeline(pipeline(1), own_tab, &own());
    record.hold_pipeline(pipeline(3), opened, &own());
    record.hold_pipeline(pipeline(4), other_window, &own());
    record.allow_session_storage_copy(own_tab, opened, pipeline(3));
    record.allow_session_storage_copy(own_tab, other_window, pipeline(4));

    // The window shows another page: its permission ends, and the first page is still held.
    record.end_session_storage_copy_into(opened);
    assert!(record.holds_live_pipeline(pipeline(3)));
    let (message, answer) = clone(own_tab, opened);
    refused_as_clone(
        storage::check_web_storage(&record, &message),
        "the window shows another page",
    );
    assert!(storage::web_storage_rule(&record, message).is_none());
    answer.try_recv_timeout(PATIENCE).ok().expect("an answer");
    assert_eq!(record.refused(), 1);

    // Another window of the same page is not affected.
    let (message, _) = clone(own_tab, other_window);
    storage::check_web_storage(&record, &message).expect("a window whose page has not changed");
    assert!(storage::web_storage_rule(&record, message).is_some());
    assert_eq!(record.refused(), 1);
}

fn refused_as_clone(result: Result<(), Refused>, row: &str) -> String {
    let refused = result.expect_err(row);
    assert_eq!(refused.message, "Clone", "{row}");
    refused.reason
}

// ---------------------------------------------------------------------------------------------
// Check 23: blobs and files.

/// What a refused message of the file manager is answered with, and how the test sees it.
type Answered = Box<dyn Fn() -> bool>;

fn answered_with_an_origin_error<T>(
    receiver: mpsc::Receiver<Result<T, BlobURLStoreError>>,
) -> Answered
where
    T: 'static,
{
    Box::new(move || {
        matches!(
            receiver.recv_timeout(PATIENCE),
            Ok(Err(BlobURLStoreError::InvalidOrigin))
        )
    })
}

/// Pipe what arrives at a channel of the engine to a channel of the test.
fn watched<T>() -> (GenericSender<T>, mpsc::Receiver<T>)
where
    T: serde::Serialize + for<'de> serde::Deserialize<'de> + Send + 'static,
{
    let (sender, port) = channel::<T>().expect("a channel");
    let (forward, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(message) = port.recv() {
            if forward.send(message).is_err() {
                break;
            }
        }
    });
    (sender, receiver)
}

/// One message of the file manager for each kind that names an origin, made for `of`, and the way
/// to see that the process that sent it is answered when it is refused.
fn blob_arms(of: &ImmutableOrigin) -> Vec<(&'static str, CoreResourceMsg, Answered)> {
    let id = Uuid::new_v4();
    let o = || of.clone();
    let (read, read_answer) = mpsc::channel();
    let read = profile_traits::generic_callback::GenericCallback::new(move |message| {
        if let Ok(message) = message {
            let _ = read.send(message);
        }
    })
    .expect("a callback");
    let (slice, slice_answer) = watched::<Result<Uuid, BlobURLStoreError>>();
    let (dec_ref, dec_ref_answer) = watched::<Result<(), BlobURLStoreError>>();
    let (activate, activate_answer) = watched::<Result<(), BlobURLStoreError>>();
    let (revoke, revoke_answer) = watched::<Result<(), BlobURLStoreError>>();
    vec![
        (
            "ReadFile",
            CoreResourceMsg::ToFileManager(FileManagerThreadMsg::ReadFile(
                read,
                id,
                RelativePos::full_range(),
                o(),
            )),
            Box::new(move || {
                matches!(
                    read_answer.recv_timeout(PATIENCE),
                    Ok(Err(FileManagerThreadError::BlobURLStoreError(
                        BlobURLStoreError::InvalidOrigin
                    )))
                )
            }),
        ),
        (
            "PromoteMemory",
            CoreResourceMsg::ToFileManager(FileManagerThreadMsg::PromoteMemory(
                id,
                BlobBuf {
                    filename: None,
                    type_string: "text/plain".to_owned(),
                    size: 0,
                    bytes: bytes::Bytes::new(),
                },
                true,
                o(),
                None,
            )),
            // Nothing waits for it.
            Box::new(|| true),
        ),
        (
            "AddSlicedURLEntry",
            CoreResourceMsg::ToFileManager(FileManagerThreadMsg::AddSlicedURLEntry(
                id,
                RelativePos::full_range(),
                String::new(),
                slice,
                o(),
                None,
            )),
            answered_with_an_origin_error(slice_answer),
        ),
        (
            "DecRef",
            CoreResourceMsg::ToFileManager(FileManagerThreadMsg::DecRef(id, o(), dec_ref)),
            answered_with_an_origin_error(dec_ref_answer),
        ),
        (
            "SetBlobURLPolicy",
            CoreResourceMsg::ToFileManager(FileManagerThreadMsg::SetBlobURLPolicy(
                id,
                Box::new(BlobUrlPolicy {
                    policy_container: Default::default(),
                    insecure_requests_policy: InsecureRequestsPolicy::DoNotUpgrade,
                    upgrade_insecure_navigations_set: Default::default(),
                }),
                o(),
            )),
            // Nothing waits for it.
            Box::new(|| true),
        ),
        (
            "ActivateBlobURL",
            CoreResourceMsg::ToFileManager(FileManagerThreadMsg::ActivateBlobURL(
                id,
                activate,
                o(),
                None,
            )),
            answered_with_an_origin_error(activate_answer),
        ),
        (
            "RevokeBlobURL",
            CoreResourceMsg::ToFileManager(FileManagerThreadMsg::RevokeBlobURL(
                id,
                o(),
                revoke,
                None,
            )),
            answered_with_an_origin_error(revoke_answer),
        ),
    ]
}

/// Check 23, `blob_of_a_held_origin` in `src/files.rs`.
#[test]
fn check_23_a_blob_of_an_origin_the_process_does_not_hold_is_not_its_to_name() {
    let record = holding_one_site();
    let held = [
        ("its own origin", origin(&own())),
        (
            "another origin of its site",
            origin(&url("https://login.own.example:8443/")),
        ),
        ("an opaque origin", ImmutableOrigin::new_opaque()),
    ];
    for (row, of) in &held {
        for (name, message, _) in blob_arms(of) {
            let CoreResourceMsg::ToFileManager(message) = message else {
                unreachable!()
            };
            files::check(&record, &message)
                .unwrap_or_else(|refused| panic!("{name} for {row}: {}", refused.reason));
        }
    }
    let foreign = origin(&other());
    let mut refused = 0;
    for (name, message, answered) in blob_arms(&foreign) {
        let CoreResourceMsg::ToFileManager(inner) = &message else {
            unreachable!()
        };
        let reason = refused_as(files::check(&record, inner), name);
        assert!(reason.contains("other.example"), "{reason}");
        assert!(reason.contains("own.example"), "{reason}");
        // Through the rule of the gate: not passed on, counted, and answered.
        assert!(resource::rule(&record, message).is_none(), "{name}");
        refused += 1;
        assert_eq!(record.refused(), refused);
        assert!(answered(), "{name} must be answered with an error");
    }
}

/// A `Fetch` of `claim`, made for `origin` in the mode of an image, and what the process is told
/// of it.
fn blob_fetch(
    claim: UrlWithBlobClaim,
    list: Vec<UrlWithBlobClaim>,
    origin: ImmutableOrigin,
) -> (CoreResourceMsg, mpsc::Receiver<FetchResponseMsg>) {
    let (to_the_test, told) = mpsc::channel();
    let callback = GenericCallback::new(move |message| {
        if let Ok(message) = message {
            let _ = to_the_test.send(message);
        }
    })
    .expect("a callback");
    let builder = RequestBuilder::new(Some(TEST_WEBVIEW_ID), claim, Referrer::NoReferrer)
        .origin(origin)
        .mode(RequestMode::NoCors)
        .url_list(list);
    (
        CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)),
        told,
    )
}

/// Check 23 and 24, `blob_of_a_held_site` in `src/resource.rs`. A request for a `blob:` address
/// reads the file or the memory blob for the origin that the address or the claim says; the file
/// manager only compares that origin with the entry's, so it is the origin that the process writes
/// that chooses whose file it reads. A request for the blob of a site that the process does not
/// hold is refused whatever claim it carries, and a claim is refused unless its token is one that
/// the first process gave (found by the second review: with no claim, or with a token that the
/// process was given and the victim's origin written into it, the file of another site was read).
#[test]
fn check_23_a_fetch_of_a_blob_url_of_another_site_is_refused() {
    let record = holding_one_site();
    let (mine, theirs) = (origin(&own()), origin(&other()));
    let (my_file, their_file) = (Uuid::new_v4(), Uuid::new_v4());
    let blob = |of: &ImmutableOrigin, file: Uuid| {
        url(&format!("blob:{}/{file}", of.ascii_serialization()))
    };
    let (my_blob, their_blob) = (blob(&mine, my_file), blob(&theirs, their_file));
    // The tokens that the first process gave it: one for each file.
    let (my_token, their_token) = (Uuid::new_v4(), Uuid::new_v4());
    record.grant_token(my_file, my_token);
    record.grant_token(their_file, their_token);
    let unclaimed = |address: &ServoUrl| {
        UrlWithBlobClaim::from_url_without_having_claimed_blob(address.clone())
    };

    type Row<'a> = (
        &'a str,
        UrlWithBlobClaim,
        Vec<UrlWithBlobClaim>,
        Option<&'a str>,
    );
    // (what the row says, the claim, the list of addresses, the reason if it is refused)
    let rows: Vec<Row> = vec![
        // What it may do: its own blob, with a claim that it was given the token of, or none.
        (
            "its own blob, claimed",
            claim_on(&my_blob, mine.clone(), my_token),
            vec![],
            None,
        ),
        (
            "its own blob, not claimed",
            unclaimed(&my_blob),
            vec![],
            None,
        ),
        // (a) the victim's blob with no claim: the network makes a token for the address's origin.
        (
            "the blob of another site, not claimed",
            unclaimed(&their_blob),
            vec![],
            Some("other.example"),
        ),
        // (b) the victim's blob with a token that it was given for itself, the victim's origin
        // written into the claim.
        (
            "the blob of another site, with a token it was given and that site's origin",
            claim_on(&their_blob, theirs.clone(), their_token),
            vec![],
            Some("other.example"),
        ),
        // A blob of another site hidden in the list of addresses: the network fetches the last.
        (
            "the blob of another site, in the list of addresses",
            claim_on(&my_blob, mine.clone(), my_token),
            vec![unclaimed(&their_blob)],
            Some("other.example"),
        ),
        // A token that it was not given.
        (
            "its own blob, with a token that it was not given",
            claim_on(&my_blob, mine.clone(), Uuid::new_v4()),
            vec![],
            Some("did not give it"),
        ),
        // A memory blob of the other site (made by `PromoteMemory`) has an address like a file's.
        (
            "a memory blob of another site",
            unclaimed(&blob(&theirs, Uuid::new_v4())),
            vec![],
            Some("other.example"),
        ),
    ];

    let mut refused = 0;
    for (row, claim, list, reason) in rows {
        let (message, told) = blob_fetch(claim, list, mine.clone());
        let checked = resource::check(&record, &message);
        match reason {
            None => {
                checked.unwrap_or_else(|refused| panic!("{row}: {}", refused.reason));
                // Kept: a request that the network drops unanswered is ended (#1656).
                let passed_on = resource::rule(&record, message);
                assert!(passed_on.is_some(), "{row}");
                assert!(
                    told.recv_timeout(NOT_LONG).is_err(),
                    "{row}: nothing told yet"
                );
            },
            Some(reason) => {
                let said = refused_as(checked, "Fetch");
                assert!(said.contains(reason), "{row}: {said}");
                assert!(resource::rule(&record, message).is_none(), "{row}");
                refused += 1;
                assert_eq!(record.refused(), refused, "{row}");
                // The process is told of a network error, and no byte of the blob.
                match told.recv_timeout(PATIENCE) {
                    Ok(FetchResponseMsg::ProcessResponse(_, Err(error))) => {
                        assert!(
                            format!("{error:?}").contains("refused by the broker"),
                            "{row}"
                        );
                    },
                    other => panic!("{row}: a network error was expected, not {other:?}"),
                }
            },
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Check 24: file tokens.

fn revoke(blob: Uuid, token: Uuid) -> CoreResourceMsg {
    CoreResourceMsg::RevokeTokenForFile(BlobTokenRevocationRequest {
        blob_id: blob,
        token,
    })
}

fn refresh(blob: Uuid) -> (CoreResourceMsg, mpsc::Receiver<Uuid>) {
    let (new_token_sender, answer) = watched::<Uuid>();
    (
        CoreResourceMsg::RefreshTokenForFile(BlobTokenRefreshRequest {
            blob_id: blob,
            new_token_sender,
        }),
        answer,
    )
}

/// Check 24, `token_held` and `blob_with_a_token` in `src/files.rs`, for the messages and the
/// arms that name a token.
#[test]
fn check_24_a_token_that_the_process_was_not_given_is_not_its_to_revoke_or_refresh() {
    let (mine, another) = (holding_one_site(), holding_one_site());
    let (blob, token) = (Uuid::new_v4(), Uuid::new_v4());
    mine.grant_token(blob, token);
    let (other_blob, other_token) = (Uuid::new_v4(), Uuid::new_v4());

    type Arm = (&'static str, fn(Uuid, Uuid) -> CoreResourceMsg);
    let arms: [Arm; 2] = [
        ("RevokeTokenForFile (the network's)", revoke),
        ("RefreshTokenForFile", |blob, _| refresh(blob).0),
    ];
    for (row, message) in arms {
        let name = row.split(' ').next().expect("a name");
        let check =
            |record: &ProcessRecord, blob, token| resource::check(record, &message(blob, token));
        check(&mine, blob, token).unwrap_or_else(|refused| panic!("{row}: {}", refused.reason));
        // A blob that it was given no token of; another process, which was given none at all.
        refused_as(check(&mine, other_blob, token), name);
        refused_as(check(&another, blob, token), name);
        // A token that it was not given for a blob that it was given another of: a revocation
        // names the token (the refresh of a blob that it holds a token of is passed on whatever the
        // old token is: the message does not name one).
        let result = check(&mine, blob, other_token);
        if name == "RefreshTokenForFile" {
            result.expect("a refresh names a blob, not a token");
        } else {
            refused_as(result, name);
        }
    }
}

/// Check 24, `files::check`: the file manager's own `RevokeTokenForFile` is refused for a token that
/// the process holds too. Nothing sends it, and passed on it would revoke a token that the record
/// still holds, so that a refresh of it reached an `unreachable!()` in the network (found by the
/// first review).
#[test]
fn check_24_a_token_is_not_revoked_through_the_file_manager() {
    let record = holding_one_site();
    let (blob, token) = (Uuid::new_v4(), Uuid::new_v4());
    record.grant_token(blob, token);
    let through_the_file_manager = |blob, token| {
        CoreResourceMsg::ToFileManager(FileManagerThreadMsg::RevokeTokenForFile(token, blob))
    };

    // A token that it holds, one that it does not, and a blob that it holds none of.
    for (blob, token) in [
        (blob, token),
        (blob, Uuid::new_v4()),
        (Uuid::new_v4(), token),
    ] {
        let reason = refused_as(
            resource::check(&record, &through_the_file_manager(blob, token)),
            "RevokeTokenForFile",
        );
        assert!(reason.contains("file manager"), "{reason}");
        assert!(resource::rule(&record, through_the_file_manager(blob, token)).is_none());
    }
    assert_eq!(record.refused(), 3);
    // The record still holds the token, which the network did not revoke, and so a refresh through
    // the gate is a refresh of a token that is there.
    assert!(record.holds_token(blob, token));
    assert!(resource::check(&record, &refresh(blob).0).is_ok());
    // The revocation through the gate that the first process gave is what ends it.
    assert!(resource::rule(&record, revoke(blob, token)).is_some());
    assert!(!record.holds_token(blob, token));
    refused_as(
        resource::check(&record, &refresh(blob).0),
        "RefreshTokenForFile",
    );
}

/// Check 24, `interpose` and `token_rule` in `src/files.rs`: the answer to a request for a token
/// holds the gates of the process in place of the file manager's own senders, and the token is
/// the process's from then on.
#[test]
fn check_24_the_token_that_the_first_process_gave_is_the_processs_and_its_senders_are_gates() {
    let record = holding_one_site();
    let (blob, token) = (Uuid::new_v4(), Uuid::new_v4());
    // What the file manager's own channels for revoking and refreshing end in.
    let (network_revoke, revoked) = channel::<CoreResourceMsg>().expect("a channel");
    let (network_refresh, refreshed) = channel::<CoreResourceMsg>().expect("a channel");

    // The process asks for a token; the first process passes the question on with a channel of its
    // own for the answer.
    let (reply, answer) = channel::<GetTokenForFileReply>().expect("a channel");
    let message =
        CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(blob, reply));
    let Some(CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(
        _,
        to_the_file_manager,
    ))) = resource::rule(&record, message)
    else {
        panic!("a request for a token is passed on");
    };
    assert!(!record.holds_token(blob, token));
    // The file manager answers.
    to_the_file_manager
        .send(GetTokenForFileReply {
            token: Some(token),
            revoke_sender: network_revoke,
            refresh_sender: network_refresh,
        })
        .expect("the first process takes the answer");
    let given = answer
        .try_recv_timeout(PATIENCE)
        .ok()
        .expect("the answer arrives");
    assert_eq!(given.token, Some(token));
    assert!(record.holds_token(blob, token));
    assert!(record.holds_a_token_of(blob));

    // Its revoke gate: a token that it was not given is refused and not passed on; the one it was
    // given is passed on, and forgotten. (The refused one was sent first: the one that arrives is
    // the second, so the first did not.)
    let not_given = Uuid::new_v4();
    given
        .revoke_sender
        .send(revoke(blob, not_given))
        .expect("the gate takes it");
    given
        .revoke_sender
        .send(revoke(blob, token))
        .expect("the gate takes it");
    match revoked.try_recv_timeout(PATIENCE).ok() {
        Some(CoreResourceMsg::RevokeTokenForFile(request)) => {
            assert_eq!((request.blob_id, request.token), (blob, token));
        },
        other => panic!("the network was not told to revoke the token it gave: {other:?}"),
    }
    assert!(revoked.try_recv_timeout(NOT_LONG).is_err());
    assert!(!record.holds_token(blob, token));
    assert_eq!(record.refused(), 1);
    let refusals = record.refusals();
    assert_eq!(refusals[0].channel, "file-token");
    assert_eq!(refusals[0].message, "RevokeTokenForFile");

    // Its refresh gate: a blob that it holds no token of is refused, and not passed on; one that
    // it holds a token of is passed on. (The refused one was sent first, and the gate takes them
    // in order: the one that arrives is the second.)
    record.grant_token(blob, Uuid::new_v4());
    let (message, _) = refresh(Uuid::new_v4());
    given
        .refresh_sender
        .send(message)
        .expect("the gate takes it");
    let (message, new_token) = refresh(blob);
    given
        .refresh_sender
        .send(message)
        .expect("the gate takes it");
    let CoreResourceMsg::RefreshTokenForFile(request) = refreshed
        .try_recv_timeout(PATIENCE)
        .ok()
        .expect("the refresh is passed on")
    else {
        panic!("not a refresh");
    };
    assert_eq!(request.blob_id, blob);
    assert_eq!(record.refused(), 2);
    // The network answers with a token: it reaches the process, and it is the process's.
    let refreshed_token = Uuid::new_v4();
    assert!(!record.holds_token(blob, refreshed_token));
    request
        .new_token_sender
        .send(refreshed_token)
        .expect("the first process takes the answer");
    assert_eq!(
        new_token.recv_timeout(PATIENCE).expect("the new token"),
        refreshed_token
    );
    assert!(record.holds_token(blob, refreshed_token));

    // A message of another kind is not the business of these channels. (A revocation that is
    // passed on follows it, and tells that it was taken first.)
    given
        .revoke_sender
        .send(CoreResourceMsg::Cancel(Vec::new()))
        .expect("the gate takes it");
    given
        .revoke_sender
        .send(revoke(blob, refreshed_token))
        .expect("the gate takes it");
    match revoked.try_recv_timeout(PATIENCE).ok() {
        Some(CoreResourceMsg::RevokeTokenForFile(request)) => {
            assert_eq!((request.blob_id, request.token), (blob, refreshed_token));
        },
        other => panic!("the revocation of the new token was not passed on: {other:?}"),
    }
    assert_eq!(record.refused(), 3);
    assert!(!record.holds_token(blob, refreshed_token));
}

/// The claim on a blob address of a process that was given the gates `revoke_sender` and
/// `refresh_sender` with `token`, as `BlobResolver` makes it.
fn claim_through(
    address: &ServoUrl,
    token: Uuid,
    revoke_sender: GenericSender<CoreResourceMsg>,
    refresh_sender: GenericSender<CoreResourceMsg>,
) -> UrlWithBlobClaim {
    let (to_the_file_manager, requests) = channel::<CoreResourceMsg>().expect("a channel");
    thread::spawn(move || {
        if let Ok(CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(_, reply))) =
            requests.recv()
        {
            let _ = reply.send(GetTokenForFileReply {
                token: Some(token),
                revoke_sender,
                refresh_sender,
            });
        }
    });
    let resource_threads = ResourceThreads::new(to_the_file_manager);
    let guard = BlobResolver {
        origin: origin(&own()),
        resource_threads: &resource_threads,
    }
    .acquire_blob_token_for(address)
    .expect("a token for a blob address");
    UrlWithBlobClaim::new(address.clone(), Some(guard))
}

/// Ask for a token of `blob` for the process of `record`, as the engine does, and answer as the
/// file manager would: what the process is given.
fn give_a_token(
    record: &Arc<ProcessRecord>,
    blob: Uuid,
    token: Uuid,
    revoke_sender: GenericSender<CoreResourceMsg>,
    refresh_sender: GenericSender<CoreResourceMsg>,
) -> GetTokenForFileReply {
    let (reply, answer) = channel::<GetTokenForFileReply>().expect("a channel");
    let message =
        CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(blob, reply));
    let Some(CoreResourceMsg::ToFileManager(FileManagerThreadMsg::GetTokenForFile(
        _,
        to_the_file_manager,
    ))) = resource::rule(record, message)
    else {
        panic!("a request for a token is passed on");
    };
    to_the_file_manager
        .send(GetTokenForFileReply {
            token: Some(token),
            revoke_sender,
            refresh_sender,
        })
        .expect("the first process takes the answer");
    answer
        .try_recv_timeout(PATIENCE)
        .ok()
        .expect("the answer arrives")
}

/// The network's side of one refresh: answer it with `token`.
fn answer_refresh(network: &mpsc::Receiver<CoreResourceMsg>, token: Uuid) {
    match network.recv_timeout(PATIENCE) {
        Ok(CoreResourceMsg::RefreshTokenForFile(request)) => request
            .new_token_sender
            .send(token)
            .expect("the first process takes the answer"),
        other => panic!("a refresh was expected, not {other:?}"),
    }
}

/// Check 24, `hand_over_claim` in `src/files.rs`: the claim on a blob address that a page sends to
/// a shared worker becomes the worker manager's. The manager renews it after the page's process
/// has gone; the page keeps nothing of it; a claim that the page was not given is not handed over.
#[test]
fn check_24_a_claim_sent_to_a_shared_worker_is_the_managers_and_no_other() {
    let (page, manager) = (holding_one_site(), holding_one_site());
    let blob = Uuid::new_v4();
    let address = url(&format!(
        "blob:{}/{blob}",
        origin(&own()).ascii_serialization()
    ));
    let (network_revoke, revoked) = watched::<CoreResourceMsg>();
    let (network_refresh, refreshed) = watched::<CoreResourceMsg>();

    // The page is given its gates and a token, as it is in the engine.
    let first = Uuid::new_v4();
    let given = give_a_token(&page, blob, first, network_revoke, network_refresh);
    let claim = claim_through(&address, first, given.revoke_sender, given.refresh_sender);

    // The page sends it to a shared worker: a token of its own for the way.
    let sent = Uuid::new_v4();
    let transfer = thread::spawn(move || claim.into_transfer());
    answer_refresh(&refreshed, sent);
    let transfer = transfer.join().expect("the transfer");
    assert!(page.holds_token(blob, sent));

    assert!(files::hand_over_claim(&page, &manager, &transfer));
    assert!(
        !page.holds_token(blob, sent),
        "the page keeps nothing of it"
    );
    assert!(manager.holds_token(blob, sent));
    assert!(!manager.holds_token(blob, first), "no other");
    refused_as(
        resource::check(&manager, &refresh(Uuid::new_v4()).0),
        "RefreshTokenForFile",
    );

    // The page's process goes. The manager renews the claim through gates of its own.
    page.close();
    let claim = transfer.into_url();
    let renewed = Uuid::new_v4();
    let transfer = thread::spawn(move || claim.into_transfer());
    answer_refresh(&refreshed, renewed);
    let transfer = transfer.join().expect("the transfer");
    assert!(manager.holds_token(blob, renewed));
    assert_eq!(transfer.with_claim(|claim| claim.token), Some(renewed));
    assert_eq!(manager.refused(), 0, "{:?}", manager.refusals());

    // And it revokes it through them.
    drop(transfer.into_url());
    loop {
        match revoked.recv_timeout(PATIENCE) {
            Ok(CoreResourceMsg::RevokeTokenForFile(request)) if request.token == renewed => break,
            Ok(_) => {},
            Err(error) => panic!("the manager's revocation did not arrive: {error}"),
        }
    }

    // A claim with a token that the page was not given is not handed over, although the page
    // was given gates and another token of the same file.
    let another = holding_one_site();
    let (its_own, not_given) = (Uuid::new_v4(), Uuid::new_v4());
    let (network_revoke, _network_revokes) = watched::<CoreResourceMsg>();
    let (network_refresh, _network_refreshes) = watched::<CoreResourceMsg>();
    give_a_token(&another, blob, its_own, network_revoke, network_refresh);
    let (revoke_sender, _revokes) = channel::<CoreResourceMsg>().expect("a channel");
    let (refresh_sender, refreshes) = watched::<CoreResourceMsg>();
    let claim = claim_through(&address, first, revoke_sender, refresh_sender);
    let transfer = thread::spawn(move || claim.into_transfer());
    answer_refresh(&refreshes, not_given);
    let transfer = transfer.join().expect("the transfer");
    assert!(!files::hand_over_claim(&another, &manager, &transfer));
    assert!(!manager.holds_token(blob, not_given));
    assert!(another.holds_token(blob, its_own));
    assert_eq!(another.refused(), 1);
}

/// Check 24, `take_back_claim` in `src/files.rs` (issue #1143): the claim that was handed to a
/// shared worker manager that did not start is revoked, although the manager's record is closed
/// before the request with the claim is dropped.
#[test]
fn check_24_a_claim_of_a_manager_that_did_not_start_is_revoked() {
    let (page, manager) = (holding_one_site(), holding_one_site());
    let blob = Uuid::new_v4();
    let address = url(&format!(
        "blob:{}/{blob}",
        origin(&own()).ascii_serialization()
    ));
    let (network_revoke, revoked) = watched::<CoreResourceMsg>();
    let (network_refresh, refreshed) = watched::<CoreResourceMsg>();
    let first = Uuid::new_v4();
    let given = give_a_token(&page, blob, first, network_revoke, network_refresh);
    let claim = claim_through(&address, first, given.revoke_sender, given.refresh_sender);
    let sent = Uuid::new_v4();
    let transfer = thread::spawn(move || claim.into_transfer());
    answer_refresh(&refreshed, sent);
    let transfer = transfer.join().expect("the transfer");
    assert!(files::hand_over_claim(&page, &manager, &transfer));

    let guard = transfer.transfer_guard();
    files::take_back_claim(&manager, &guard);
    assert!(!manager.holds_token(blob, sent));
    manager.close();
    drop(transfer);
    drop(guard);
    loop {
        match revoked.recv_timeout(PATIENCE) {
            Ok(CoreResourceMsg::RevokeTokenForFile(request)) if request.token == sent => break,
            Ok(_) => {},
            Err(error) => panic!("the token was not revoked: {error}"),
        }
    }
}

/// Check 24, `token_rule` and `pass_token_message` in `src/files.rs` (issue #1143): as the test
/// below, with the revocation on the page's own gate for tokens, which a thread of the first
/// process reads.
#[test]
fn check_24_a_token_revoked_through_its_gate_while_handed_over_goes_one_way_only() {
    const ROUNDS: usize = 2_000;
    let (page, manager) = (holding_one_site(), holding_one_site());
    // Each round is refused once, more times than end a process, and all of them are to run.
    page.never_end_for_testing();
    let blob = Uuid::new_v4();
    let address = url(&format!(
        "blob:{}/{blob}",
        origin(&own()).ascii_serialization()
    ));
    let (network_revoke, revoked) = watched::<CoreResourceMsg>();
    let (network_refresh, refreshed) = watched::<CoreResourceMsg>();
    let first = Uuid::new_v4();
    let given = give_a_token(&page, blob, first, network_revoke, network_refresh);
    let gate = given.revoke_sender.clone();
    let claim = claim_through(&address, first, given.revoke_sender, given.refresh_sender);
    let sent = Uuid::new_v4();
    let transfer = thread::spawn(move || claim.into_transfer());
    answer_refresh(&refreshed, sent);
    let transfer = transfer.join().expect("the transfer");

    // The gate takes a moment to read, which differs from machine to machine. The hand-over
    // waits longer after a round that it won and shorter after one that it lost, so that it
    // comes to run at the time at which the gate does.
    let mut delay = Duration::ZERO;
    let step = Duration::from_micros(2);
    let (mut handed_over_rounds, mut revoked_rounds) = (0, 0);
    for round in 1..=ROUNDS {
        let marker = Uuid::new_v4();
        page.grant_token(blob, sent);
        page.grant_token(blob, marker);
        manager.take_token(blob, sent);
        gate.send(revoke(blob, sent)).expect("the gate");
        gate.send(revoke(blob, marker)).expect("the gate");
        let start = Instant::now();
        while start.elapsed() < delay {
            std::hint::spin_loop();
        }
        let handed_over = files::hand_over_claim(&page, &manager, &transfer);
        // The gate reads in order: at the marker's revocation the one before it has been
        // passed on or refused.
        let mut passed_on = false;
        loop {
            match revoked.recv_timeout(PATIENCE) {
                Ok(CoreResourceMsg::RevokeTokenForFile(request)) if request.token == marker => {
                    break;
                },
                Ok(CoreResourceMsg::RevokeTokenForFile(request)) if request.token == sent => {
                    passed_on = true;
                },
                Ok(_) => {},
                Err(error) => panic!("round {round}: the gate passes nothing on: {error}"),
            }
        }
        assert_ne!(
            handed_over, passed_on,
            "round {round}: the token went both ways, or no way"
        );
        if handed_over {
            handed_over_rounds += 1;
            delay += step;
        } else {
            revoked_rounds += 1;
            delay = delay.saturating_sub(step);
        }
    }
    assert!(
        handed_over_rounds > 0 && revoked_rounds > 0,
        "one side won every round: {handed_over_rounds} and {revoked_rounds}"
    );
}

/// Check 24, `hand_over_claim` and `pass_token_message` in `src/files.rs` (issue #1099): a page's
/// process revokes a token while the first process hands it to a shared worker's manager, each on
/// a thread of its own. The token is taken once: either the revocation is passed on and nothing is
/// handed over, or the manager is given the token and the revocation is refused. Never both, which
/// would leave the manager with a token that the network has revoked.
#[test]
fn check_24_a_token_that_is_revoked_while_it_is_handed_over_goes_one_way_only() {
    // Not more than `MOST_FILE_TOKENS`: every round gives the same token again, so the record's
    // list of the order in which tokens were given grows by one each round, and past twice that
    // number every further gift would go through the whole list.
    const ROUNDS: usize = 60_000;
    let (page, manager) = (holding_one_site(), holding_one_site());
    let blob = Uuid::new_v4();
    let address = url(&format!(
        "blob:{}/{blob}",
        origin(&own()).ascii_serialization()
    ));
    let (network_revoke, _revoked) = watched::<CoreResourceMsg>();
    let (network_refresh, refreshed) = watched::<CoreResourceMsg>();
    let first = Uuid::new_v4();
    let given = give_a_token(&page, blob, first, network_revoke, network_refresh);
    let claim = claim_through(&address, first, given.revoke_sender, given.refresh_sender);
    let sent = Uuid::new_v4();
    let transfer = thread::spawn(move || claim.into_transfer());
    answer_refresh(&refreshed, sent);
    let transfer = transfer.join().expect("the transfer");

    // The two threads start each round together. They spin, to start within a few instructions
    // of each other, and yield now and then for a machine with few processors.
    let (started, finished) = (AtomicUsize::new(0), AtomicUsize::new(0));
    // A round that does not end, because a thread has failed or hangs, fails the test.
    let wait_for = |counter: &AtomicUsize, round: usize| {
        let since = Instant::now();
        let mut spins = 0u32;
        while counter.load(Ordering::Acquire) < round {
            spins += 1;
            if spins.is_multiple_of(1024) {
                assert!(
                    since.elapsed() < PATIENCE,
                    "round {round}: the other thread did not get there"
                );
                thread::yield_now();
            }
            std::hint::spin_loop();
        }
    };
    let revoked = AtomicBool::new(false);
    let (mut both, mut neither) = (0, 0);
    thread::scope(|scope| {
        scope.spawn(|| {
            for round in 1..=ROUNDS {
                wait_for(&started, round);
                // A different moment in each round.
                for _ in 0..round % 64 {
                    std::hint::spin_loop();
                }
                let passed_on = resource::rule(&page, revoke(blob, sent)).is_some();
                revoked.store(passed_on, Ordering::Relaxed);
                finished.store(round, Ordering::Release);
            }
        });
        for round in 1..=ROUNDS {
            page.grant_token(blob, sent);
            manager.take_token(blob, sent);
            started.store(round, Ordering::Release);
            let handed_over = files::hand_over_claim(&page, &manager, &transfer);
            wait_for(&finished, round);
            match (handed_over, revoked.load(Ordering::Relaxed)) {
                (true, true) => both += 1,
                (false, false) => neither += 1,
                _ => {},
            }
        }
    });
    assert_eq!(
        (both, neither),
        (0, 0),
        "rounds in which the token went both ways, and no way"
    );
}

/// Check 24, `interpose_replies` in `src/resource.rs`: the same two messages on the process's main
/// channel to the network are held to the same rule: a revocation of a token that the process was
/// given is passed on and the token forgotten, a refresh of a blob that it holds a token of is
/// passed on with an answer that makes the new token the process's, and the others are refused.
#[test]
fn check_24_the_same_messages_on_the_main_channel_are_held_to_the_same_rule() {
    let record = holding_one_site();
    let (blob, token) = (Uuid::new_v4(), Uuid::new_v4());

    // Neither is passed on while the process holds no token of the blob.
    assert!(resource::rule(&record, revoke(blob, token)).is_none());
    let (message, _) = refresh(blob);
    assert!(resource::rule(&record, message).is_none());
    assert_eq!(record.refused(), 2);

    // A refresh of a blob that it holds a token of is passed on, and what answers it is the
    // process's.
    record.grant_token(blob, token);
    let (message, answer) = refresh(blob);
    let Some(CoreResourceMsg::RefreshTokenForFile(request)) = resource::rule(&record, message)
    else {
        panic!("a refresh of a blob that it holds a token of is passed on");
    };
    let new_token = Uuid::new_v4();
    assert!(!record.holds_token(blob, new_token));
    request
        .new_token_sender
        .send(new_token)
        .expect("the first process takes the answer");
    assert_eq!(
        answer.recv_timeout(PATIENCE).expect("the new token"),
        new_token
    );
    assert!(record.holds_token(blob, new_token));

    // A revocation of a token that it holds is passed on, and the token is forgotten.
    assert!(matches!(
        resource::rule(&record, revoke(blob, new_token)),
        Some(CoreResourceMsg::RevokeTokenForFile(_))
    ));
    assert!(!record.holds_token(blob, new_token));
    assert_eq!(record.refused(), 2);
}

/// Check 24: the tokens that are remembered are as many as the cap says, the oldest forgotten
/// first, and tokens that are given and revoked do not make the record grow.
#[test]
fn check_24_the_oldest_token_is_forgotten_first() {
    let record = holding_one_site();
    let blob = Uuid::new_v4();
    let first = Uuid::new_v4();
    record.grant_token(blob, first);
    let mut last = first;
    for _ in 0..preck_broker::MOST_FILE_TOKENS {
        last = Uuid::new_v4();
        record.grant_token(blob, last);
    }
    assert!(!record.holds_token(blob, first));
    assert!(record.holds_token(blob, last));
    // Given and revoked, again and again, in a record that holds one token.
    let other_blob = Uuid::new_v4();
    for _ in 0..3 * preck_broker::MOST_FILE_TOKENS {
        let token = Uuid::new_v4();
        record.grant_token(other_blob, token);
        assert!(record.take_token(other_blob, token));
        assert!(!record.take_token(other_blob, token), "it has gone");
    }
    assert!(!record.holds_a_token_of(other_blob));
    assert!(record.holds_token(blob, last));
}

// ---------------------------------------------------------------------------------------------
// Check 25: the file picker.

/// `name` as a path. One that begins with `/` is absolute, also on Windows.
fn path(name: &str) -> PathBuf {
    if cfg!(windows) && name.starts_with('/') {
        PathBuf::from(format!("C:{name}"))
    } else {
        PathBuf::from(name)
    }
}

fn picker(
    control: EmbedderControlId,
    of: &ImmutableOrigin,
    for_testing: bool,
) -> (CoreResourceMsg, mpsc::Receiver<EmbedderControlResponse>) {
    let (sender, answer) = mpsc::channel();
    let callback = profile_traits::generic_callback::GenericCallback::new(move |message| {
        if let Ok(message) = message {
            let _ = sender.send(message);
        }
    })
    .expect("a callback");
    let request = FilePickerRequest {
        origin: of.clone(),
        // A picker without the flag names no paths.
        current_paths: if for_testing {
            vec![path("/etc/passwd")]
        } else {
            Vec::new()
        },
        filter_patterns: Vec::new(),
        allow_select_multiple: false,
        accept_current_paths_for_testing: for_testing,
        select_directory: false,
    };
    (
        CoreResourceMsg::ToFileManager(FileManagerThreadMsg::SelectFiles(
            control, request, callback,
        )),
        answer,
    )
}

/// Check 25, `picker_of_a_page_of_the_process` in `src/files.rs`.
#[test]
fn check_25_a_process_cannot_have_files_selected_for_a_page_or_a_path_it_was_not_given() {
    let (page_view, foreign_view) = (webview(), webview());
    let (page, foreign_page) = (pipeline(1), pipeline(2));
    let control = |webview_id, pipeline_id| EmbedderControlId {
        webview_id,
        pipeline_id,
        index: Epoch(1),
    };
    let own_control = control(page_view, page);

    // (what the row says, control, origin, asked to select the named paths, a WebDriver session
    // named them for the page, passed on)
    let rows = [
        (
            "an ordinary picker for its own page",
            own_control,
            origin(&own()),
            false,
            false,
            true,
        ),
        (
            "the same after WebDriver named files",
            own_control,
            origin(&own()),
            false,
            true,
            true,
        ),
        (
            "the paths that WebDriver named",
            own_control,
            origin(&own()),
            true,
            true,
            true,
        ),
        (
            "paths that WebDriver did not name",
            own_control,
            origin(&own()),
            true,
            false,
            false,
        ),
        (
            "a page of another process",
            control(foreign_view, foreign_page),
            origin(&own()),
            false,
            false,
            false,
        ),
        (
            "its page in another web view",
            control(foreign_view, page),
            origin(&own()),
            false,
            false,
            false,
        ),
        (
            "another page of its web view",
            control(page_view, foreign_page),
            origin(&own()),
            false,
            false,
            false,
        ),
        (
            "an origin that it does not hold",
            own_control,
            origin(&other()),
            false,
            false,
            false,
        ),
        (
            "an origin that it does not hold, for paths that WebDriver named",
            own_control,
            origin(&other()),
            true,
            true,
            false,
        ),
    ];
    for (row, control, of, naming_paths, named, passed) in rows {
        let record = holding_one_site();
        record.hold_pipeline(page, page_view, &own());
        if named {
            record.name_files(page, vec![path("/etc/passwd")]);
        }
        let (message, answer) = picker(control, &of, naming_paths);
        let CoreResourceMsg::ToFileManager(inner) = &message else {
            unreachable!()
        };
        let result = files::check(&record, inner);
        assert_eq!(result.is_ok(), passed, "{row}: {result:?}");
        if passed {
            assert!(resource::rule(&record, message).is_some(), "{row}");
        } else {
            assert_eq!(result.unwrap_err().message, "SelectFiles", "{row}");
            // Not passed on, and the page is told that nothing was chosen.
            assert!(resource::rule(&record, message).is_none(), "{row}");
            assert_eq!(record.refused(), 1, "{row}");
            assert!(
                matches!(
                    answer.recv_timeout(PATIENCE),
                    Ok(EmbedderControlResponse::FilePicker(None))
                ),
                "{row}"
            );
        }
    }
    // A session is not a test session unless the first process says so.
    assert!(!holding_one_site().may_select_files_for_testing());
}

/// Check 25: the files that a WebDriver session named for a page are given to that page, as they
/// were named, once.
#[test]
fn check_25_a_process_is_given_only_the_files_that_webdriver_named() {
    let view = webview();
    let (page, other_page) = (pipeline(1), pipeline(2));
    let paths = |names: &[&str]| names.iter().copied().map(path).collect::<Vec<_>>();
    let asks = |record: &Arc<ProcessRecord>, for_testing: bool, names: &[&str]| {
        let control = EmbedderControlId {
            webview_id: view,
            pipeline_id: page,
            index: Epoch(1),
        };
        let (mut message, _answer) = picker(control, &origin(&own()), for_testing);
        if let CoreResourceMsg::ToFileManager(FileManagerThreadMsg::SelectFiles(_, request, _)) =
            &mut message
        {
            request.current_paths = paths(names);
        }
        resource::rule(record, message).is_some()
    };
    let held = || {
        let record = holding_one_site();
        record.hold_pipeline(page, view, &own());
        record.hold_pipeline(other_page, view, &own());
        record
    };

    // What the session named, once.
    let record = held();
    record.name_files(page, paths(&["/a", "/b"]));
    assert!(asks(&record, true, &["/a", "/b"]));
    assert!(!asks(&record, true, &["/a", "/b"]), "a second time");

    // Not another path, more or fewer of them, or what was named for another page.
    let record = held();
    record.name_files(page, paths(&["/a", "/b"]));
    for names in [&["/etc/passwd"][..], &["/a"], &["/a", "/b", "/c"]] {
        assert!(!asks(&record, true, names), "{names:?}");
    }
    record.name_files(other_page, paths(&["/c"]));
    assert!(!asks(&record, true, &["/c"]), "named for another page");

    // The next command takes the place of the one before it.
    record.name_files(page, paths(&["/d"]));
    assert!(!asks(&record, true, &["/a", "/b"]));
    assert!(asks(&record, true, &["/d"]));

    // A relative path is not named: it would be read from the first process's working directory.
    record.name_files(page, paths(&["a"]));
    assert!(!asks(&record, true, &["a"]), "a relative path");

    // A picker for a person has no paths selected already, named or not.
    record.name_files(page, paths(&["/a"]));
    assert!(!asks(&record, false, &["/a"]));
    assert!(asks(&record, false, &[]));

    // A refusal is held against the process, unless a page's script can ask for paths.
    for (bindings, counts) in [(false, true), (true, false)] {
        let record = held();
        record.allow_file_selection_for_testing(bindings);
        let control = EmbedderControlId {
            webview_id: view,
            pipeline_id: page,
            index: Epoch(1),
        };
        let (message, _answer) = picker(control, &origin(&own()), true);
        let CoreResourceMsg::ToFileManager(message) = &message else {
            unreachable!()
        };
        let refused = files::check(&record, message).expect_err("not named");
        assert_eq!(refused.counts, counts, "bindings: {bindings}");
    }
}

/// Check 50: a file picker for a page that the process had and that was closed longer ago than the
/// grace is refused and does not end the process. One for a page that was put into another process
/// does.
#[test]
fn check_50_a_page_that_has_closed_and_still_asks_for_files_does_not_end_its_process() {
    // `picker_of_a_page_of_the_process` in `src/files.rs`.
    let record = holding_one_site();
    let (page_view, closed) = (webview(), pipeline(1));
    let own_namespace = PipelineNamespaceId(8);
    record.set_own_namespace(own_namespace);
    let made = |index| PipelineId {
        namespace_id: own_namespace,
        ..pipeline(index)
    };
    let given_away = made(2);
    record.give_away_pipeline(given_away);
    // The window has another page of the process, so only the page itself is missing.
    record.hold_pipeline(pipeline(3), page_view, &own());
    record.hold_pipeline(closed, page_view, &own());
    // A frame of the same site, whose number the process made, in a window with no other page of
    // it (#1425).
    let (frame_view, own_frame, never_a_page) = (webview(), made(3), made(4));
    record.hold_pipeline_as(own_frame, frame_view, &own(), true, true);
    let long_ago = Instant::now() - RELEASED_GRACE * 2;
    record.release_pipeline_at(closed, long_ago);
    record.release_pipeline_at(own_frame, long_ago);
    let refused = |webview_id, pipeline_id| {
        let control = EmbedderControlId {
            webview_id,
            pipeline_id,
            index: Epoch(1),
        };
        let (message, _answer) = picker(control, &origin(&own()), false);
        assert!(resource::rule(&record, message).is_none());
    };

    never_ends::never_ends(&record, || refused(page_view, closed));
    never_ends::never_ends(&record, || refused(frame_view, own_frame));
    // A third of what ends the process for each of the three that count, so that all have to.
    // The last is a window that the process never held a page of (#1489).
    let never_held = webview();
    for _ in 0..MOST_REFUSALS_IN_WINDOW.div_ceil(3) {
        refused(page_view, given_away);
        refused(frame_view, never_a_page);
        refused(never_held, closed);
    }
    assert!(record.why_to_end(Duration::from_secs(60)).is_some());
}

/// A waker that wakes nothing: `admit` needs one for the process's way to the embedder.
struct NoWaker;

impl EventLoopWaker for NoWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(NoWaker)
    }

    fn wake(&self) {}
}

/// Check 25, `admit` in `src/admit.rs`: a process is admitted as one of a test or WebDriver
/// session only when the first process's preference says so, which WebDriver turns on. The one
/// test of this program that sets the preference, and it puts it back.
#[test]
fn check_25_a_process_is_admitted_to_select_files_for_testing_only_when_the_preference_is_on() {
    let admitted = || {
        let resource_threads = ResourceThreads::new(channel().expect("a channel").0);
        let storage_threads = StorageThreads::new(
            channel().expect("a channel").0,
            channel().expect("a channel").0,
            channel().expect("a channel").0,
            channel().expect("a channel").0,
        );
        let (embedder, _port) = crossbeam_channel::unbounded::<EmbedderMsg>();
        admit(
            "test".to_owned(),
            false,
            &resource_threads,
            &storage_threads,
            embedder,
            Box::new(NoWaker),
        )
        .record
    };
    let original = servo_config::prefs::get().clone();
    let mut webdriver = original.clone();
    webdriver.dom_testing_html_input_element_select_files_enabled = true;

    assert!(!admitted().may_select_files_for_testing());
    servo_config::prefs::set(webdriver);
    let testing = admitted().may_select_files_for_testing();
    servo_config::prefs::set(original);
    assert!(testing);
    assert!(!admitted().may_select_files_for_testing());
}
