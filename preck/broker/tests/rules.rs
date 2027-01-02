// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rules of the first process, one check to a test (issue #95).
//!
//! Each test says what a content process that holds one site may ask for and may not, for every
//! message that its check covers. Take the check out of the code (the function named in the
//! comment of each test) and its test fails, and the others do not: that is how each one was shown
//! to be needed. The table of `docs/design/process-broker.md` lists the checks by the same
//! numbers.

use std::collections::HashSet;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use cookie::Cookie;
use embedder_traits::{
    ClipboardReader, EmbedderMsg, MediaSessionEvent, MediaSessionPlaybackState, PermissionAnswer,
    PermissionFeature, PermissionSource,
};
use fonts_traits::SystemFontServiceMessage;
use hyper_serde::Serde;
use ipc_channel::ipc;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::http_status::HttpStatus;
use net_traits::policy_container::PolicyContainer;
use net_traits::request::{
    BodySource, Destination, InsecureRequestsPolicy, Origin, PreloadId, PreloadKey,
    PreloadedResources, RedirectMode, Referrer, RequestBody, RequestBuilder, RequestClient,
    RequestMode,
};
use net_traits::{
    CookieSource, CoreResourceMsg, FetchChannels, FetchMetadata, FetchResponseMsg,
    FilteredMetadata, Metadata, NetworkError, ResourceFetchTiming, ResourceThreads,
    ResourceTimingType,
};
use preck_broker::{
    MOST_WAITING_REDIRECT_BYTES, MOST_WAITING_REDIRECTS, ProcessRecord, RELEASED_GRACE,
    RedirectPlace, UserInput, admit_worker, constellation, embedder, fonts, may_start_worker,
    resource, storage, worker_origin,
};
use servo_base::generic_channel::{GenericCallback, channel};
use servo_base::id::{
    CookieStoreId, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, TEST_PIPELINE_ID,
    TEST_WEBVIEW_ID, WebViewId,
};
use servo_constellation_traits::{LoadData, ScriptToConstellationMessage, ServiceWorkerAlgorithm};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::{ImmutableOrigin, ServoUrl};
use storage_traits::cache_storage::CacheStorageThreadMessage;
use storage_traits::client_storage::{
    ClientStorageThreadHandle, ClientStorageThreadMessage, StorageIdentifier, StorageKey,
    StorageProxyMap, StorageType,
};
use storage_traits::indexeddb::{IndexedDBThreadMsg, SyncOperation};
use storage_traits::webstorage_thread::{WebStorageThreadMsg, WebStorageType};
use uuid::Uuid;
use webrender_api::IdNamespace;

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

fn key(url: &ServoUrl) -> StorageKey {
    StorageKey::new(url.origin()).expect("a storage key")
}

/// A process that holds one site: the pages that the tests navigate, in one tab.
fn holding_one_site() -> std::sync::Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    record.hold_url(&own());
    for page in [PAGE, pipeline(2), pipeline(3), pipeline(4)] {
        record.hold_pipeline(page, TEST_WEBVIEW_ID, &own());
    }
    record
}

fn cookie_store_id() -> CookieStoreId {
    // The namespace of ids is one for each thread, and each test runs on a thread of its own. The
    // numbers of cookie listeners are owned for the whole program (check 20), so each thread
    // takes a namespace of its own, which no other test has.
    static NEXT_NAMESPACE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(20_000);
    thread_local! {
        static INSTALLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    INSTALLED.with(|installed| {
        if !installed.replace(true) {
            let namespace = NEXT_NAMESPACE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            PipelineNamespace::install(PipelineNamespaceId(namespace));
        }
    });
    CookieStoreId::new()
}

/// A cookie store of `record`'s process: its number is the process's own (check 20).
fn registered_cookie_store_id(record: &ProcessRecord) -> CookieStoreId {
    let id = cookie_store_id();
    assert!(record.claim_cookie_listener(id));
    id
}

fn proxy(bottle_id: i64) -> StorageProxyMap {
    let (handle, _port) = channel::<ClientStorageThreadMessage>().expect("a channel");
    StorageProxyMap {
        bottle_id,
        handle: ClientStorageThreadHandle::new(handle),
    }
}

/// One message of the network for each kind that asks for the cookies of an address. (Not
/// `DeleteCookie`: check 6 refuses it from a content process whatever the address.)
///
/// The messages that name a cookie store name one that the process `record` registered.
fn cookie_messages(
    record: &ProcessRecord,
    of: &ServoUrl,
    source: CookieSource,
) -> Vec<(&'static str, CoreResourceMsg)> {
    let (string_reply, _a) = channel().expect("a channel");
    let (list_reply, _b) = channel().expect("a channel");
    let (confirm_reply, _c) = channel().expect("a channel");
    let listener = GenericCallback::new(|_| {}).expect("a callback");
    vec![
        (
            "SetCookieForUrl",
            CoreResourceMsg::SetCookieForUrl(
                of.clone(),
                Serde(Cookie::new("a", "b")),
                source,
                Some(confirm_reply),
            ),
        ),
        (
            "SetCookiesForUrl",
            CoreResourceMsg::SetCookiesForUrl(of.clone(), Vec::new(), source),
        ),
        (
            "SetCookieForUrlAsync",
            CoreResourceMsg::SetCookieForUrlAsync(
                registered_cookie_store_id(record),
                of.clone(),
                Serde(Cookie::new("a", "b")),
                source,
            ),
        ),
        (
            "GetCookieStringForUrl",
            CoreResourceMsg::GetCookieStringForUrl(of.clone(), string_reply, source),
        ),
        (
            "GetCookiesForUrl",
            CoreResourceMsg::GetCookiesForUrl(of.clone(), list_reply, source),
        ),
        (
            "GetCookieDataForUrlAsync",
            CoreResourceMsg::GetCookieDataForUrlAsync(
                registered_cookie_store_id(record),
                of.clone(),
                None,
            ),
        ),
        (
            "GetAllCookieDataForUrlAsync",
            CoreResourceMsg::GetAllCookieDataForUrlAsync(
                registered_cookie_store_id(record),
                of.clone(),
                None,
            ),
        ),
        (
            "NewCookieListener",
            CoreResourceMsg::NewCookieListener(cookie_store_id(), listener, of.clone()),
        ),
    ]
}

/// A client of a request, whose origin is `origin`.
fn client_of(origin: Origin) -> RequestClient {
    RequestClient {
        preloaded_resources: PreloadedResources::default(),
        policy_container: Arc::new(PolicyContainer::default()),
        origin,
        is_nested_browsing_context: false,
        insecure_requests_policy: InsecureRequestsPolicy::DoNotUpgrade,
        upgrade_insecure_navigations_set: HashSet::new(),
        has_trustworthy_ancestor_origin: false,
        network_partition_key: None,
        top_level_url: None,
    }
}

fn fetch(of: &str) -> CoreResourceMsg {
    CoreResourceMsg::Fetch(
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url(of)).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        // A request that is made for the process's own origin, as a page's requests are. One whose
        // origin is its client's names a client (check 7).
        .origin(origin(&own())),
        FetchChannels::Prefetch,
    )
}

#[path = "support/claim_on.rs"]
mod claim_on;
#[path = "support/never_ends.rs"]
mod never_ends;
#[path = "support/register.rs"]
mod register;

/// Check 50: addresses that a page may name and may not have.
#[test]
fn check_50_a_page_that_fetches_what_it_may_not_does_not_end_its_process() {
    let record = holding_one_site();
    for address in ["file:///etc/hostname", "chrome:allowcert"] {
        never_ends::never_ends(&record, || {
            assert!(resource::rule(&record, fetch(address)).is_none());
        });
    }
}

/// Check 50: a request that was refused is not noted, and the engine still cancels it when the
/// page's script aborts it.
#[test]
fn check_50_a_page_that_aborts_fetches_that_were_refused_does_not_end_its_process() {
    let record = holding_one_site();
    let mut ids = Vec::new();
    never_ends::never_ends(&record, || {
        let message = fetch("file:///etc/hostname");
        if let CoreResourceMsg::Fetch(request, _) = &message {
            ids.push(request.id);
        }
        assert!(resource::rule(&record, message).is_none());
    });
    let mut ids = ids.into_iter();
    never_ends::never_ends(&record, || {
        let id = ids.next().expect("a fetch for each");
        assert!(resource::rule(&record, CoreResourceMsg::Cancel(vec![id])).is_none());
    });
}

/// Check 50: what the first process remembers of a process is bounded. What it has forgotten is
/// refused, and that does not end the process; before it has forgotten anything, it does.
#[test]
fn check_50_what_was_forgotten_to_make_room_does_not_end_a_process() {
    use net_traits::{BlobTokenRevocationRequest, CoreResourceMsg as C};
    use preck_broker::MOST_FILE_TOKENS;

    let ends = |record: &Arc<ProcessRecord>, refused: &dyn Fn() -> CoreResourceMsg| {
        for _ in 0..preck_broker::MOST_REFUSALS_IN_WINDOW {
            assert!(resource::rule(record, refused()).is_none());
        }
        record.why_to_end(Duration::from_secs(60)).is_some()
    };
    let not_given = || {
        C::RevokeTokenForFile(BlobTokenRevocationRequest {
            blob_id: Uuid::new_v4(),
            token: Uuid::new_v4(),
        })
    };
    let unnamed = || {
        navigation_to(
            "http://www.own.example/never",
            Some(PAGE),
            RedirectMode::Manual,
        )
    };

    for refused in [&not_given as &dyn Fn() -> CoreResourceMsg, &unnamed] {
        assert!(ends(&holding_one_site(), refused));
    }

    let record = holding_one_site();
    for _ in 0..=MOST_FILE_TOKENS {
        record.grant_token(Uuid::new_v4(), Uuid::new_v4());
    }
    never_ends::never_ends(&record, || {
        assert!(resource::rule(&record, not_given()).is_none());
    });

    // More names than the record keeps (1,024).
    let record = holding_one_site();
    for _ in 0..2000 {
        record.name_page(PAGE, &own());
    }
    never_ends::never_ends(&record, || {
        assert!(resource::rule(&record, unnamed()).is_none());
    });
}

/// Check 50, one list at a time: `forget` makes the record forget something, and `refused` is
/// then not held against the process. Before, it is.
fn forgotten_does_not_end(forget: impl Fn(&ProcessRecord), refused: impl Fn() -> CoreResourceMsg) {
    let record = holding_one_site();
    for _ in 0..preck_broker::MOST_REFUSALS_IN_WINDOW {
        assert!(resource::rule(&record, refused()).is_none());
    }
    assert!(record.why_to_end(Duration::from_secs(60)).is_some());

    let record = holding_one_site();
    forget(&record);
    never_ends::never_ends(&record, || {
        assert!(resource::rule(&record, refused()).is_none());
    });
}

fn unnamed_navigation() -> CoreResourceMsg {
    navigation_to(
        "http://www.own.example/never",
        Some(PAGE),
        RedirectMode::Manual,
    )
}

/// Check 50: a navigation is made for the initiator that the constellation named. When the record
/// has forgotten the name, the refusal of the navigation does not end the process.
#[test]
fn check_50_a_forgotten_initiator_of_a_navigation_does_not_end_a_process() {
    forgotten_does_not_end(
        |record| {
            for page in 0..2000 {
                record.name_initiator(pipeline(100 + page), &own(), &origin(&own()));
            }
        },
        || {
            let mut message = unnamed_navigation();
            if let CoreResourceMsg::Fetch(request, _) = &mut message {
                request.origin = Origin::Origin(origin(&other()));
            }
            message
        },
    );
}

/// Check 50: an answer of the network that the process has not followed, forgotten.
#[test]
fn check_50_a_forgotten_answer_does_not_end_a_process() {
    forgotten_does_not_end(
        |record| {
            for number in 0..2000 {
                let to = url(&format!("http://www.own.example/{number}"));
                record.hold_answer(PAGE, &own(), Some(&to));
            }
        },
        || {
            let location = Some(Ok(url("http://www.own.example/never")));
            redirect_to(own().as_str(), location, RequestMode::Navigate).0
        },
    );
}

/// Check 50: an address that the network's answer gave a page, forgotten.
#[test]
fn check_50_a_forgotten_answered_address_does_not_end_a_process() {
    forgotten_does_not_end(
        |record| {
            for number in 0..2000 {
                let at = url(&format!("http://www.own.example/{number}"));
                record.hold_answer_for_pipeline(PAGE, &at);
            }
        },
        unnamed_navigation,
    );
}

/// Check 50: a claim on a `blob` URL with a token that the record has forgotten.
#[test]
fn check_50_a_claim_with_a_forgotten_token_does_not_end_a_process() {
    let blob = url("blob:http://www.own.example/0b8a7c0e-0d0a-4d3e-9a57-6d3e3f1a2b4c");
    let claim = claim_on::claim_on(&blob, origin(&own()), Uuid::new_v4());
    forgotten_does_not_end(
        |record| {
            for _ in 0..=preck_broker::MOST_FILE_TOKENS {
                record.grant_token(Uuid::new_v4(), Uuid::new_v4());
            }
        },
        || {
            let mut message = fetch("http://www.own.example/");
            if let CoreResourceMsg::Fetch(request, _) = &mut message {
                request.url = claim.clone();
                request.url_list = vec![claim.clone()];
            }
            message
        },
    );
}

/// Check 50: with service workers off, no honest engine registers one, and a registration that
/// is made by hand excuses nothing.
#[test]
fn check_50_a_service_worker_registration_counts_for_nothing_while_they_are_off() {
    assert!(!servo_config::pref!(dom_serviceworker_enabled));
    PipelineNamespace::install(PipelineNamespaceId(9));
    let webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let (page, stays) = (pipeline(20), pipeline(21));
    // An iframe's page. The constellation's gate counts no refusal for a closed page, whatever
    // registered (#1281, #1425), but while the window keeps a page that was left, the number
    // passes and is refused as not shown (check 44).
    let process = |keeps_a_left_page: bool| {
        let record = ProcessRecord::quiet("test");
        record.set_own_namespace(page.namespace_id);
        record.hold_url(&own());
        record.hold_pipeline(page, webview, &own());
        record.hold_pipeline(stays, TEST_WEBVIEW_ID, &own());
        if keeps_a_left_page {
            record.hold_pipeline(pipeline(22), webview, &own());
            record.leave_tab_at(
                pipeline(22),
                Instant::now() - RELEASED_GRACE - Duration::from_secs(1),
            );
        }
        let registration = (webview, page, register::registration());
        assert!(constellation::rule(&record, registration).is_none());
        record.release_pipeline_at(
            page,
            Instant::now() - RELEASED_GRACE - Duration::from_secs(1),
        );
        record
    };

    let record = process(true);
    for _ in 0..preck_broker::MOST_REFUSALS_IN_WINDOW {
        let message = ScriptToConstellationMessage::MediaSessionEvent(
            page,
            MediaSessionEvent::PlaybackStateChange(MediaSessionPlaybackState::Playing),
        );
        assert!(constellation::rule(&record, (webview, page, message)).is_none());
    }
    assert!(record.why_to_end(Duration::from_secs(60)).is_some());

    let record = process(false);
    for _ in 0..preck_broker::MOST_REFUSALS_IN_WINDOW {
        let painter = PainterId::from(webview);
        let message = SystemFontServiceMessage::PrefetchFontKeys(painter);
        assert!(fonts::rule(&record, message).is_none());
    }
    assert!(record.why_to_end(Duration::from_secs(60)).is_some());
}

/// Check 1, cookies: `cookies_of` in `src/resource.rs`.
#[test]
fn check_1_cookies_of_a_site_that_the_process_does_not_hold_are_refused() {
    let record = holding_one_site();
    for (name, message) in cookie_messages(&record, &other(), CookieSource::NonHTTP) {
        let refused = resource::check(&record, &message)
            .expect_err(&format!("{name} for another site must be refused"));
        assert_eq!(refused.message, name);
        assert!(
            refused.reason.contains("other.example"),
            "{}",
            refused.reason
        );
        assert!(refused.reason.contains("own.example"), "{}", refused.reason);
    }
    // Its own site, on another host of it, is allowed for every one of them.
    for of in [own(), url("https://login.own.example/")] {
        for (name, message) in cookie_messages(&record, &of, CookieSource::NonHTTP) {
            resource::check(&record, &message)
                .unwrap_or_else(|refused| panic!("{name} for {of}: {}", refused.reason));
        }
    }
    // An address that names no site names no other site's cookies.
    for (name, message) in
        cookie_messages(&record, &url("data:text/plain,hi"), CookieSource::NonHTTP)
    {
        resource::check(&record, &message)
            .unwrap_or_else(|refused| panic!("{name}: {}", refused.reason));
    }
}

/// Check 1, the source: `cookie_source` in `src/resource.rs`. A content process cannot read or
/// set an `HttpOnly` cookie, not even of a site that it holds.
#[test]
fn check_1_a_content_process_cannot_read_or_set_an_httponly_cookie_of_a_site_it_holds() {
    let record = holding_one_site();
    let has_a_source = [
        "SetCookieForUrl",
        "SetCookiesForUrl",
        "SetCookieForUrlAsync",
        "GetCookieStringForUrl",
        "GetCookiesForUrl",
    ];
    let mut refused_count = 0;
    for (name, message) in cookie_messages(&record, &own(), CookieSource::HTTP) {
        let result = resource::check(&record, &message);
        if has_a_source.contains(&name) {
            let refused = result.expect_err(&format!("{name} with the HTTP source"));
            assert_eq!(refused.message, name);
            assert!(refused.reason.contains("HttpOnly"), "{}", refused.reason);
            refused_count += 1;
        } else {
            // The messages that have no source are the other half of check 1's business.
            result.unwrap_or_else(|refused| panic!("{name}: {}", refused.reason));
        }
    }
    assert_eq!(refused_count, has_a_source.len());
    // The same messages as a script sends them are passed on.
    for (name, message) in cookie_messages(&record, &own(), CookieSource::NonHTTP) {
        resource::check(&record, &message)
            .unwrap_or_else(|refused| panic!("{name}: {}", refused.reason));
    }

    // Through the channel that a content process is given: its question about its own site's
    // cookies with the HTTP source is answered with nothing, counted, and not passed on; the
    // same question as a script asks it goes on.
    let (core, core_port) = channel::<CoreResourceMsg>().expect("a channel");
    let worker = admit_worker(
        "test http source".to_owned(),
        &origin(&own()),
        &ResourceThreads::new(core),
        false,
    );
    // As a shared worker's manager: it holds the page that connected (#2390).
    worker.record.hold_pipeline(PAGE, TEST_WEBVIEW_ID, &own());
    let patience = Duration::from_secs(60);
    let (reply, answer) = channel().expect("a channel");
    worker
        .resource_threads
        .core_thread
        .send(CoreResourceMsg::GetCookieStringForUrl(
            own(),
            reply,
            CookieSource::HTTP,
        ))
        .expect("the gate takes the message");
    match answer.try_recv_timeout(patience) {
        Ok(answered) => assert_eq!(answered, None),
        Err(_) => panic!("the gate did not answer the refused request"),
    }
    assert_eq!(worker.record.refused(), 1);
    let (reply, _answer) = channel().expect("a channel");
    worker
        .resource_threads
        .core_thread
        .send(CoreResourceMsg::GetCookieStringForUrl(
            own(),
            reply,
            CookieSource::NonHTTP,
        ))
        .expect("the gate takes the message");
    match core_port.try_recv_timeout(patience) {
        Ok(CoreResourceMsg::GetCookieStringForUrl(asked, _, source)) => {
            assert_eq!(asked, own());
            assert_eq!(source, CookieSource::NonHTTP);
        },
        _ => panic!("the network was not asked for the cookies of the process's own site"),
    }
}

/// Check 2, storage by origin: `storage_of` in `src/storage.rs`.
#[test]
fn check_2_storage_of_an_origin_that_the_process_does_not_hold_is_refused() {
    let record = holding_one_site();
    let web_storage = |of: &ServoUrl| {
        let o = origin(of);
        let (length, _a) = channel().expect("a channel");
        let (key, _b) = channel().expect("a channel");
        let (keys, _c) = channel().expect("a channel");
        let (get, _d) = channel().expect("a channel");
        let (set, _e) = channel().expect("a channel");
        let (remove, _f) = channel().expect("a channel");
        let (clear, _g) = channel().expect("a channel");
        vec![
            (
                "Length",
                WebStorageThreadMsg::Length(
                    length,
                    WebStorageType::Local,
                    TEST_WEBVIEW_ID,
                    o.clone(),
                ),
            ),
            (
                "Key",
                WebStorageThreadMsg::Key(key, WebStorageType::Local, TEST_WEBVIEW_ID, o.clone(), 0),
            ),
            (
                "Keys",
                WebStorageThreadMsg::Keys(
                    keys,
                    WebStorageType::Session,
                    TEST_WEBVIEW_ID,
                    o.clone(),
                ),
            ),
            (
                "GetItem",
                WebStorageThreadMsg::GetItem(
                    get,
                    WebStorageType::Local,
                    TEST_WEBVIEW_ID,
                    o.clone(),
                    "k".to_owned(),
                ),
            ),
            (
                "SetItem",
                WebStorageThreadMsg::SetItem(
                    set,
                    WebStorageType::Local,
                    TEST_WEBVIEW_ID,
                    o.clone(),
                    "k".to_owned(),
                    "v".to_owned(),
                ),
            ),
            (
                "RemoveItem",
                WebStorageThreadMsg::RemoveItem(
                    remove,
                    WebStorageType::Local,
                    TEST_WEBVIEW_ID,
                    o.clone(),
                    "k".to_owned(),
                ),
            ),
            (
                "Clear",
                WebStorageThreadMsg::Clear(clear, WebStorageType::Local, TEST_WEBVIEW_ID, o),
            ),
        ]
    };
    for (name, message) in web_storage(&other()) {
        let refused = storage::check_web_storage(&record, &message)
            .expect_err(&format!("{name} on another origin must be refused"));
        assert_eq!(refused.message, name);
        assert!(
            refused.reason.contains("https://shop.other.example"),
            "{}",
            refused.reason
        );
    }
    for (name, message) in web_storage(&own()) {
        storage::check_web_storage(&record, &message)
            .unwrap_or_else(|refused| panic!("{name}: {}", refused.reason));
    }

    // IndexedDB, the client-storage thread's questions about an origin, and the Cache API.
    let databases = |of: &ServoUrl| {
        let callback =
            profile_traits::generic_callback::GenericCallback::new(|_| {}).expect("a callback");
        IndexedDBThreadMsg::Sync(SyncOperation::GetDatabases(callback, key(of)))
    };
    assert!(storage::check_indexed_db(&record, &databases(&other())).is_err());
    assert!(storage::check_indexed_db(&record, &databases(&own())).is_ok());

    let bottle = |of: &ServoUrl| {
        let (sender, _r) = channel().expect("a channel");
        ClientStorageThreadMessage::ObtainBottleMap {
            storage_type: StorageType::Local,
            webview: None,
            storage_key: key(of),
            storage_identifier: StorageIdentifier::LocalStorage,
            sender,
        }
    };
    assert!(storage::check_client_storage(&record, &bottle(&other())).is_err());
    assert!(storage::check_client_storage(&record, &bottle(&own())).is_ok());

    let names = |of: &ServoUrl| {
        let (callback, _r) = GenericCallback::new_blocking().expect("a callback");
        CacheStorageThreadMessage::CacheNames {
            storage_key: key(of),
            callback,
        }
    };
    assert!(storage::check_cache_storage(&record, &names(&other())).is_err());
    assert!(storage::check_cache_storage(&record, &names(&own())).is_ok());

    // An opaque origin names no site.
    let (reply, _r) = channel().expect("a channel");
    assert!(
        storage::check_web_storage(
            &record,
            &WebStorageThreadMsg::Length(
                reply,
                WebStorageType::Local,
                TEST_WEBVIEW_ID,
                ImmutableOrigin::new_opaque()
            )
        )
        .is_ok()
    );
}

/// Check 62: while service workers are off, none is registered, unregistered or looked up, which
/// would each start the manager of the origin's workers. Each try is counted.
#[test]
fn check_62_no_service_worker_is_started_while_they_are_off() {
    // The default, which no test of this program changes.
    assert!(!servo_config::pref!(dom_serviceworker_enabled));
    let record = holding_one_site();
    let ScriptToConstellationMessage::ServiceWorkerAlgorithm(
        ServiceWorkerAlgorithm::StartRegister(job),
    ) = register::registration()
    else {
        panic!("not a registration")
    };
    let algorithms = [
        register::registration(),
        ScriptToConstellationMessage::ServiceWorkerAlgorithm(ServiceWorkerAlgorithm::Unregister(
            job,
        )),
        ScriptToConstellationMessage::ServiceWorkerAlgorithm(
            ServiceWorkerAlgorithm::MatchServiceWorkerRegistration {
                storage_key: key(&own()),
                client_url: own(),
                result_handler: GenericCallback::new(|_| {}).expect("a callback"),
            },
        ),
    ];
    for (count, algorithm) in algorithms.into_iter().enumerate() {
        assert!(constellation::rule(&record, (TEST_WEBVIEW_ID, PAGE, algorithm)).is_none());
        assert_eq!(record.refused(), count + 1);
    }
}

/// Check 2, the handle of a cache: `no_handle_to_a_cache` in `src/storage.rs`. What is sent
/// through the handle does not come past a gate, so no process is given one, not even for its own
/// origin and a bottle of its own. With the Cache API off no honest page asks, so it counts.
#[test]
fn check_2_no_handle_to_a_cache_is_given_while_the_cache_api_is_off() {
    // The default, which no test of this program changes.
    assert!(!servo_config::pref!(dom_serviceworker_enabled));
    let record = holding_one_site();
    record.grant_bottle(41);
    let (callback, _answers) = GenericCallback::new_blocking().expect("a callback");
    let open = CacheStorageThreadMessage::OpenCache {
        storage_key: key(&own()),
        cache_name: "c".encode_utf16().collect(),
        proxy: proxy(41),
        callback,
        writer: Default::default(),
    };
    let refused = storage::check_cache_storage(&record, &open).expect_err("no gate looks at it");
    assert_eq!(refused.message, "OpenCache");
    assert!(refused.counts);
    // The gate's rule drops it and counts it.
    assert!(storage::cache_storage_rule(&record, open).is_none());
    assert_eq!(record.refused(), 1);

    let (callback, _answers) = GenericCallback::new_blocking().expect("a callback");
    let all = CacheStorageThreadMessage::CachesForMatch {
        storage_key: key(&own()),
        cache_name: None,
        callback,
        writer: Default::default(),
    };
    let refused = storage::check_cache_storage(&record, &all).expect_err("no gate looks at it");
    assert_eq!(refused.message, "CachesForMatch");
    assert!(refused.counts);
    assert!(storage::cache_storage_rule(&record, all).is_none());
    assert_eq!(record.refused(), 2);
}

/// Check 3, bottles: `bottle_of` in `src/storage.rs`.
#[test]
fn check_3_a_bottle_that_the_first_process_did_not_give_is_refused() {
    let record = holding_one_site();
    let (reply, _a) = channel().expect("a channel");
    let create = ClientStorageThreadMessage::CreateDatabase {
        bottle_id: 41,
        name: "d".to_owned(),
        sender: reply,
    };
    let refused =
        storage::check_client_storage(&record, &create).expect_err("a bottle it was not given");
    assert!(refused.reason.contains("41"), "{}", refused.reason);

    let callback =
        profile_traits::generic_callback::GenericCallback::new(|_| {}).expect("a callback");
    let open = IndexedDBThreadMsg::Sync(SyncOperation::OpenDatabase(
        callback,
        key(&own()),
        "d".to_owned(),
        None,
        Uuid::nil(),
        proxy(41),
    ));
    assert!(
        storage::check_indexed_db(&record, &open).is_err(),
        "its own origin, a bottle it was not given"
    );

    let (callback, _c) = GenericCallback::new_blocking().expect("a callback");
    let has = CacheStorageThreadMessage::HasCache {
        storage_key: key(&own()),
        cache_name: "c".encode_utf16().collect(),
        proxy: proxy(41),
        callback,
    };
    assert!(storage::check_cache_storage(&record, &has).is_err());

    // Once the first process has given it the bottle, all three pass.
    record.grant_bottle(41);
    let (reply, _d) = channel().expect("a channel");
    let create = ClientStorageThreadMessage::CreateDatabase {
        bottle_id: 41,
        name: "d".to_owned(),
        sender: reply,
    };
    assert!(storage::check_client_storage(&record, &create).is_ok());
    let (callback, _e) = GenericCallback::new_blocking().expect("a callback");
    let has = CacheStorageThreadMessage::HasCache {
        storage_key: key(&own()),
        cache_name: "c".encode_utf16().collect(),
        proxy: proxy(41),
        callback,
    };
    assert!(storage::check_cache_storage(&record, &has).is_ok());
}

/// Check 4, `file:`: `file_request` in `src/resource.rs`.
#[test]
fn check_4_a_file_request_from_a_page_that_is_not_a_file_page_is_refused() {
    let record = holding_one_site();
    let refused =
        resource::check(&record, &fetch("file:///etc/hostname")).expect_err("a file: request");
    assert_eq!(refused.message, "Fetch");
    assert!(
        refused.reason.contains("file:///etc/hostname"),
        "{}",
        refused.reason
    );
    assert!(resource::check(&record, &fetch("http://www.own.example/picture.png")).is_ok());
    assert!(resource::check(&record, &fetch("https://shop.other.example/picture.png")).is_ok());

    // The same for the request of a redirect.
    let (callback, _r) = GenericCallback::new_blocking().expect("a callback");
    let redirect = CoreResourceMsg::FetchRedirect(
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url("file:///etc/hostname")).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(origin(&own())),
        net_traits::response::ResponseInit {
            url: url("http://www.own.example/"),
            headers: http::HeaderMap::new(),
            status_code: 302,
            referrer: None,
            location_url: None,
        },
        callback,
    );
    let refused = resource::check(&record, &redirect).expect_err("a redirect to a file: address");
    assert!(
        refused.reason.contains("file:///etc/hostname") && refused.reason.contains("no file: page"),
        "{}",
        refused.reason
    );

    // A request whose `url` is its own and whose address list is another's is for the list's: the
    // network fetches the last address of the list and uses `url` only if the list is empty.
    let listed = CoreResourceMsg::Fetch(
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url("http://www.own.example/picture.png"))
                .expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(origin(&own()))
        .url_list(vec![
            UrlWithBlobClaim::for_url(url("file:///etc/hostname")).expect("not a blob address"),
        ]),
        FetchChannels::Prefetch,
    );
    let refused = resource::check(&record, &listed).expect_err("a file: address in the list");
    assert!(
        refused.reason.contains("file:///etc/hostname"),
        "{}",
        refused.reason
    );

    // A process that holds a file: page may ask for file: resources.
    record.hold_url(&url("file:///home/user/page.html"));
    assert!(resource::check(&record, &fetch("file:///home/user/picture.png")).is_ok());
}

/// Check 40, the browser's own addresses: `no_address_of_the_browser` in `src/resource.rs`.
///
/// A process that has been taken over asks for `chrome:allowcert` with a body that it never
/// writes. The request is not passed on, so the network never asks for the body.
#[test]
fn check_40_a_content_process_cannot_ask_for_the_address_that_allows_a_certificate() {
    let record = holding_one_site();
    // It does not matter what else the process holds.
    record.hold_url(&url("file:///home/user/page.html"));

    let builder = |at: &str| {
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url(at)).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(origin(&own()))
        // A mode with which the network would run the handler.
        .mode(RequestMode::NoCors)
    };
    let callback = || {
        let (sender, receiver) = mpsc::channel();
        let callback = GenericCallback::new(move |message| {
            let _ = sender.send(message.expect("an answer that reads"));
        })
        .expect("a callback");
        (callback, receiver)
    };

    for at in [
        "chrome:allowcert",
        "chrome://allowcert",
        "chrome:allowcert?a#b",
    ] {
        let (body_sender, body_receiver) = ipc::channel().expect("a channel");
        let (callback, received) = callback();
        let request = builder(at).body(Some(RequestBody::new(
            body_sender,
            BodySource::Object,
            None,
        )));
        let passed = resource::rule(
            &record,
            CoreResourceMsg::Fetch(request, FetchChannels::ResponseMsg(callback)),
        );
        assert!(passed.is_none(), "{at} was passed on to the network");
        let answer = received
            .recv_timeout(Duration::from_secs(10))
            .expect("the process is answered");
        assert!(
            matches!(
                &answer,
                FetchResponseMsg::ProcessResponse(_, Err(NetworkError::ResourceLoadError(reason)))
                    if reason.contains("refused by the broker") &&
                        reason.contains("not for a content process")
            ),
            "{at}: {answer:?}"
        );
        assert!(
            body_receiver.try_recv().is_err(),
            "{at}: the first process asked for the body"
        );
    }

    // The network fetches the last address of the list, not `url`.
    let listed = CoreResourceMsg::Fetch(
        builder("http://www.own.example/").url_list(vec![
            UrlWithBlobClaim::for_url(url("chrome:allowcert")).expect("not a blob address"),
        ]),
        FetchChannels::Prefetch,
    );
    let refused = resource::check(&record, &listed).expect_err("chrome: in the address list");
    assert!(
        refused.reason.contains("chrome:allowcert"),
        "{}",
        refused.reason
    );

    // The request of a redirect.
    let (callback, _received) = callback();
    let redirect = CoreResourceMsg::FetchRedirect(
        builder("chrome:allowcert"),
        net_traits::response::ResponseInit {
            url: url("http://www.own.example/"),
            headers: http::HeaderMap::new(),
            status_code: 302,
            referrer: None,
            location_url: None,
        },
        callback,
    );
    let refused = resource::check(&record, &redirect).expect_err("a redirect of a chrome: request");
    assert!(
        refused.reason.contains("not for a content process"),
        "{}",
        refused.reason
    );
}

/// Check 7, on whose behalf a request is made: `made_for_a_held_origin` in `src/resource.rs`.
#[test]
fn check_7_a_request_made_for_an_origin_that_the_process_does_not_hold_is_refused() {
    let record = holding_one_site();
    let request_for = |origin_of: &ServoUrl| {
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url("https://shop.other.example/api"))
                .expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(origin(origin_of))
    };
    let fetch = |builder| CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch);

    // Another site's address, asked for by a page of its own site: an ordinary request.
    assert!(resource::check(&record, &fetch(request_for(&own()))).is_ok());
    // The same request, made for another site's origin, would carry that site's cookies.
    let refused = resource::check(&record, &fetch(request_for(&other())))
        .expect_err("a request made for another origin");
    assert_eq!(refused.message, "Fetch");
    assert!(
        refused.reason.contains("https://shop.other.example"),
        "{}",
        refused.reason
    );
    // An opaque origin names no site.
    assert!(resource::check(&record, &fetch(request_for(&url("data:text/plain,hi")))).is_ok());

    // An origin that is the client's must have a client: the network panics on a request that
    // says `Origin::Client` and names none.
    let no_client = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(url("https://shop.other.example/api")).expect("not a blob"),
        Referrer::NoReferrer,
    );
    assert!(matches!(no_client.origin, Origin::Client) && no_client.client.is_none());
    let refused = resource::check(&record, &fetch(no_client.clone()))
        .expect_err("an origin that is the client's, and no client");
    assert!(
        refused.reason.contains("named no client"),
        "{}",
        refused.reason
    );
    // With a client of its own site it is an ordinary request.
    assert!(
        resource::check(
            &record,
            &fetch(
                no_client
                    .clone()
                    .client(client_of(Origin::Origin(origin(&own()))))
            )
        )
        .is_ok()
    );

    // The origin of a client is an origin, never "the client's": the network panics on a request
    // whose client says `Origin::Client`, so it is refused in both shapes, whatever the request
    // says its own origin is (and the same request with an origin as the client's is passed).
    for (shape, builder) in [
        ("origin of the request is the client's", no_client),
        ("origin of the request is its own", request_for(&own())),
    ] {
        let refused = resource::check(&record, &fetch(builder.client(client_of(Origin::Client))))
            .expect_err(&format!("a client whose origin is the client's: {shape}"));
        assert!(
            refused.reason.contains("which no client has"),
            "{shape}: {}",
            refused.reason
        );
    }

    // The origin of the client is held to the same rule, whatever the origin of the request says.
    let own_request = request_for(&own());
    let refused = resource::check(
        &record,
        &fetch(
            own_request
                .clone()
                .client(client_of(Origin::Origin(origin(&other())))),
        ),
    )
    .expect_err("a client of another site's origin");
    assert!(
        refused.reason.contains("https://shop.other.example"),
        "{}",
        refused.reason
    );
    assert!(
        resource::check(
            &record,
            &fetch(own_request.client(client_of(Origin::Origin(origin(&own())))))
        )
        .is_ok()
    );

    // An IP address is a site of its own: a process that holds one loopback address does not
    // hold another.
    let by_ip = ProcessRecord::quiet("test");
    by_ip.hold_url(&url("http://127.0.0.1:8000/page.html"));
    by_ip.hold_pipeline(
        PAGE,
        TEST_WEBVIEW_ID,
        &url("http://127.0.0.1:8000/page.html"),
    );
    assert!(
        resource::check(&by_ip, &fetch(request_for(&url("http://127.0.0.1:9000/")))).is_ok(),
        "the same host on another port is the same site"
    );
    let refused = resource::check(&by_ip, &fetch(request_for(&url("http://127.0.0.2:8000/"))))
        .expect_err("another IP address");
    assert!(refused.reason.contains("127.0.0.2"), "{}", refused.reason);
    assert!(
        resource::check(
            &by_ip,
            &CoreResourceMsg::GetCookieStringForUrl(
                url("http://127.0.0.2:8000/"),
                channel().expect("a channel").0,
                CookieSource::NonHTTP
            )
        )
        .is_err()
    );
}

/// The page that the constellation put into the process of the tests, which the navigations of
/// the tests are made for.
const PAGE: PipelineId = TEST_PIPELINE_ID;

/// Another page of the same process, or of another.
fn pipeline(index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(7),
        index: servo_base::id::Index::new(index).expect("an index"),
    }
}

/// A request in mode `mode` of the process of the tests, for the page `PAGE`, with a callback that
/// writes down what is sent to it. A navigation is made as the engine makes it: with the redirect
/// mode `manual`.
fn watched_fetch(
    of: &str,
    mode: RequestMode,
) -> (CoreResourceMsg, mpsc::Receiver<FetchResponseMsg>) {
    watched_navigation(of, mode, PAGE, RedirectMode::Manual)
}

fn watched_navigation(
    of: &str,
    mode: RequestMode,
    pipeline: PipelineId,
    redirect_mode: RedirectMode,
) -> (CoreResourceMsg, mpsc::Receiver<FetchResponseMsg>) {
    let (sender, receiver) = mpsc::channel();
    let callback = GenericCallback::new(move |message| {
        if let Ok(message) = message {
            let _ = sender.send(message);
        }
    })
    .expect("a callback");
    let message = CoreResourceMsg::Fetch(
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url(of)).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(origin(&own()))
        .mode(mode)
        .pipeline_id(Some(pipeline))
        .redirect_mode(redirect_mode),
        FetchChannels::ResponseMsg(callback),
    );
    (message, receiver)
}

/// The callback that the network answers a request that the gate passed on with.
fn network_side(passed: CoreResourceMsg) -> GenericCallback<FetchResponseMsg> {
    match passed {
        CoreResourceMsg::Fetch(_, FetchChannels::ResponseMsg(callback)) |
        CoreResourceMsg::FetchRedirect(_, _, callback) => callback,
        other => panic!("not a request that is answered: {other:?}"),
    }
}

/// The network answers a navigation that was passed on: the response at `at`, which redirects to
/// `to`, if it does.
fn network_answers(network: &GenericCallback<FetchResponseMsg>, at: &str, to: Option<&ServoUrl>) {
    let mut metadata = Metadata::default(url(at));
    metadata.location_url = to.map(|to| Ok(to.clone()));
    network
        .send(FetchResponseMsg::ProcessResponse(
            net_traits::request::RequestId::default(),
            Ok(FetchMetadata::Unfiltered(metadata)),
        ))
        .expect("the answer");
}

/// What a content process asks to follow a redirect with, for the page `PAGE`: the answer was at
/// `request_for`, which is also the address that the request is at.
fn redirect_to(
    request_for: &str,
    location: Option<Result<ServoUrl, String>>,
    mode: RequestMode,
) -> (CoreResourceMsg, mpsc::Receiver<FetchResponseMsg>) {
    redirect_with(request_for, location, mode, PAGE, RedirectMode::Manual)
}

fn redirect_with(
    request_for: &str,
    location: Option<Result<ServoUrl, String>>,
    mode: RequestMode,
    pipeline: PipelineId,
    redirect_mode: RedirectMode,
) -> (CoreResourceMsg, mpsc::Receiver<FetchResponseMsg>) {
    let (sender, receiver) = mpsc::channel();
    let callback = GenericCallback::new(move |message| {
        if let Ok(message) = message {
            let _ = sender.send(message);
        }
    })
    .expect("a callback");
    let message = CoreResourceMsg::FetchRedirect(
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url(request_for)).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(origin(&own()))
        .mode(mode)
        .pipeline_id(Some(pipeline))
        .redirect_mode(redirect_mode),
        net_traits::response::ResponseInit {
            url: url(request_for),
            headers: location_header(&location),
            status_code: 302,
            referrer: None,
            location_url: location,
        },
        callback,
    );
    (message, receiver)
}

/// The headers of an answer that redirects to `location`.
fn location_header(location: &Option<Result<ServoUrl, String>>) -> http::HeaderMap {
    let mut headers = http::HeaderMap::new();
    if let Some(Ok(to)) = location {
        let value = http::HeaderValue::from_str(to.as_str()).expect("a header");
        headers.insert(http::header::LOCATION, value);
    }
    headers
}

/// Check 8: the gate reads a redirect that the process sends back as the network does.
#[test]
fn check_8_the_gate_reads_a_redirect_as_the_network_does() {
    let page = "http://www.own.example/redirect.html";
    let next = url("https://login.own.example/next");
    let follows = |header: Option<&str>, status: u16| {
        let record = holding_one_site();
        record.hold_answer(PAGE, &url(page), Some(&next));
        let (message, _answered) = redirect_to(page, Some(Ok(next.clone())), RequestMode::Navigate);
        let CoreResourceMsg::FetchRedirect(builder, mut answer, callback) = message else {
            panic!("a redirect");
        };
        answer.status_code = status;
        answer.headers.clear();
        if let Some(header) = header {
            let value = http::HeaderValue::from_str(header).expect("a header");
            answer.headers.insert(http::header::LOCATION, value);
        }
        let message = CoreResourceMsg::FetchRedirect(builder, answer, callback);
        resource::rule(&record, message).is_some()
    };
    for status in [301, 302, 303, 307, 308] {
        assert!(follows(Some(next.as_str()), status), "{status}");
    }
    // A fragment is not a difference; another scheme, host or path is.
    assert!(follows(Some("https://login.own.example/next#part"), 302));
    assert!(!follows(Some("//login.own.example/next"), 302));
    assert!(!follows(Some(other().as_str()), 302));
    assert!(!follows(Some("/next"), 302));
    assert!(!follows(None, 302));
    for status in [200, 300, 304] {
        assert!(!follows(Some(next.as_str()), status), "{status}");
    }
}

/// Check 8, the redirect within the site: the constellation is told its status.
#[test]
fn check_8_the_constellation_hears_the_status_of_a_redirect_within_the_site() {
    let record = holding_one_site();
    let (tell, told) = mpsc::channel();
    record.on_redirect_within_the_site(move |page, status, _| {
        let _ = tell.send((page, status));
    });
    let page = "http://www.own.example/redirect.html";
    let next = url("https://login.own.example/next");
    record.name_page(PAGE, &url(page));
    let (message, _answered) = watched_fetch(page, RequestMode::Navigate);
    let network = network_side(resource::rule(&record, message).expect("the named page"));
    network_redirects(&network, page, &next, 303);
    assert_eq!(told.recv_timeout(Duration::from_secs(10)), Ok((PAGE, 303)));
}

fn answered_with_an_error(received: &mpsc::Receiver<FetchResponseMsg>) -> bool {
    matches!(
        received.try_recv(),
        Ok(FetchResponseMsg::ProcessResponse(_, Err(NetworkError::ResourceLoadError(reason))))
            if reason.contains("refused by the broker")
    )
}

/// A navigation (a request of mode `Navigate`) to `to`, for `pipeline`, as the checks look at it.
fn navigation_to(
    to: &str,
    pipeline: Option<PipelineId>,
    redirect_mode: RedirectMode,
) -> CoreResourceMsg {
    CoreResourceMsg::Fetch(
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url(to)).expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(origin(&own()))
        .mode(RequestMode::Navigate)
        .pipeline_id(pipeline)
        .redirect_mode(redirect_mode),
        FetchChannels::Prefetch,
    )
}

/// Check 8, navigation: `navigation_to_a_named_address` in `src/resource.rs`.
#[test]
fn check_8_a_navigation_to_a_page_that_the_first_process_did_not_put_there_is_refused() {
    let record = holding_one_site();
    record.name_page(PAGE, &own());
    let navigation = |to: &str| navigation_to(to, Some(PAGE), RedirectMode::Manual);
    let fetch = |to: &str| {
        CoreResourceMsg::Fetch(
            RequestBuilder::new(
                Some(TEST_WEBVIEW_ID),
                UrlWithBlobClaim::for_url(url(to)).expect("not a blob address"),
                Referrer::NoReferrer,
            )
            .origin(origin(&own()))
            .mode(RequestMode::NoCors),
            FetchChannels::Prefetch,
        )
    };
    // The page that the constellation put in the process is named.
    assert!(resource::check(&record, &navigation("http://www.own.example/page.html")).is_ok());
    // A fragment is not fetched, and does not make another address.
    assert!(resource::check(&record, &navigation("http://www.own.example/page.html#a")).is_ok());
    // Another page of the same site is not: the process names no address of its own.
    let refused = resource::check(&record, &navigation("http://www.own.example/next.html"))
        .expect_err("a navigation to a page of its own site that was not named");
    assert!(
        refused.reason.contains("navigated to"),
        "{}",
        refused.reason
    );
    // Nor is another site's.
    assert!(resource::check(&record, &navigation("https://shop.other.example/basket")).is_err());
    // Another site's address asked for by a request that is no navigation is not this check's.
    assert!(resource::check(&record, &fetch("https://shop.other.example/basket")).is_ok());
    // A name is for the page that the constellation made it for: not for another page, and not
    // for a navigation that names no page.
    let refused = resource::check(
        &record,
        &navigation_to(
            "http://www.own.example/page.html",
            Some(pipeline(2)),
            RedirectMode::Manual,
        ),
    )
    .expect_err("a name is for one page");
    assert!(
        refused.reason.contains("navigated to"),
        "{}",
        refused.reason
    );
    assert!(
        resource::check(
            &record,
            &navigation_to(
                "http://www.own.example/page.html",
                None,
                RedirectMode::Manual
            )
        )
        .is_err()
    );
    // Once the constellation has put a page at that address in the process, it is named.
    record.name_page(pipeline(2), &url("https://shop.other.example/basket"));
    assert!(
        resource::check(
            &record,
            &navigation_to(
                "https://shop.other.example/basket",
                Some(pipeline(2)),
                RedirectMode::Manual
            )
        )
        .is_ok()
    );
    assert!(resource::check(&record, &navigation("https://shop.other.example/basket")).is_err());
    // A navigation whose address list names another page than its `url` is for the list's.
    let listed = CoreResourceMsg::Fetch(
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url("http://www.own.example/page.html"))
                .expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(origin(&own()))
        .mode(RequestMode::Navigate)
        .pipeline_id(Some(PAGE))
        .redirect_mode(RedirectMode::Manual)
        .url_list(vec![
            UrlWithBlobClaim::for_url(url("http://www.own.example/page.html"))
                .expect("not a blob address"),
            UrlWithBlobClaim::for_url(url("http://www.own.example/elsewhere.html"))
                .expect("not a blob address"),
        ]),
        FetchChannels::Prefetch,
    );
    let refused = resource::check(&record, &listed).expect_err("an address of the list");
    assert!(
        refused.reason.contains("elsewhere.html"),
        "{}",
        refused.reason
    );
    // ... and so is one whose list ends at the named address but starts at another: the network
    // fetches the last, and the others are not for the process to choose either.
    let listed_first = CoreResourceMsg::Fetch(
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url("http://www.own.example/page.html"))
                .expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(origin(&own()))
        .mode(RequestMode::Navigate)
        .pipeline_id(Some(PAGE))
        .redirect_mode(RedirectMode::Manual)
        .url_list(vec![
            UrlWithBlobClaim::for_url(url("http://www.own.example/elsewhere.html"))
                .expect("not a blob address"),
            UrlWithBlobClaim::for_url(url("http://www.own.example/page.html"))
                .expect("not a blob address"),
        ]),
        FetchChannels::Prefetch,
    );
    let refused = resource::check(&record, &listed_first).expect_err("an address of the list");
    assert!(
        refused.reason.contains("elsewhere.html"),
        "{}",
        refused.reason
    );
}

/// Check 8, a name is used up: `Use::UseUp` in `src/resource.rs` and `ProcessRecord::use_up_name`.
/// A process that asked for its named page again would ask its own server, which answers as it
/// likes the second time.
#[test]
fn check_8_a_named_page_is_fetched_once() {
    let record = holding_one_site();
    let page = "http://www.own.example/page.html";
    record.name_page(PAGE, &url(page));

    // A navigation that is refused uses up nothing: not one with a redirect mode that is
    // refused, not one for another page.
    let (follow, answered) =
        watched_navigation(page, RequestMode::Navigate, PAGE, RedirectMode::Follow);
    assert!(resource::rule(&record, follow).is_none());
    assert!(answered_with_an_error(&answered));
    let (other_page, answered) = watched_navigation(
        page,
        RequestMode::Navigate,
        pipeline(2),
        RedirectMode::Manual,
    );
    assert!(resource::rule(&record, other_page).is_none());
    assert!(answered_with_an_error(&answered));
    assert!(record.is_named(PAGE, &url(page)));

    // The navigation that it was named for is passed on, and uses the name up.
    let (first, _answered) = watched_fetch(page, RequestMode::Navigate);
    assert!(resource::rule(&record, first).is_some());
    assert!(!record.is_named(PAGE, &url(page)));
    // The same address again is refused, and answered.
    let (again, answered) = watched_fetch(page, RequestMode::Navigate);
    assert!(resource::rule(&record, again).is_none());
    assert!(answered_with_an_error(&answered));
    let refusals = record.refusals();
    assert!(
        refusals
            .last()
            .is_some_and(|refusal| refusal.reason.contains("has fetched already")),
        "{refusals:?}"
    );
    // Two pages that were put at the same address are two navigations.
    record.name_page(pipeline(3), &url(page));
    record.name_page(pipeline(4), &url(page));
    for page_of in [pipeline(4), pipeline(3)] {
        let (message, _answered) =
            watched_navigation(page, RequestMode::Navigate, page_of, RedirectMode::Manual);
        assert!(resource::rule(&record, message).is_some());
    }
    let (message, _answered) = watched_navigation(
        page,
        RequestMode::Navigate,
        pipeline(3),
        RedirectMode::Manual,
    );
    assert!(resource::rule(&record, message).is_none());
}

/// Check 8, who follows the redirects: `redirects_are_the_processs_to_follow` in
/// `src/resource.rs`. A navigation with the redirect mode `follow` has the network follow a
/// redirect itself: the process would be given another site's page with that site's cookies, and
/// the first process would see none of it.
#[test]
fn check_8_a_navigation_whose_redirects_the_network_would_follow_is_refused() {
    let record = holding_one_site();
    let page = "http://www.own.example/page.html";
    record.name_page(PAGE, &url(page));
    record.hold_answer(PAGE, &url(page), Some(&other()));
    for mode in [RedirectMode::Follow, RedirectMode::Error] {
        let message = navigation_to(page, Some(PAGE), mode);
        let refused = resource::check(&record, &message).expect_err("a redirect mode");
        assert!(
            refused.reason.contains("redirect mode"),
            "{}",
            refused.reason
        );
        // And the redirect itself, which the process follows only if the network does not.
        let (message, _r) =
            redirect_with(page, Some(Ok(other())), RequestMode::Navigate, PAGE, mode);
        let refused = resource::check(&record, &message).expect_err("a redirect mode");
        assert!(
            refused.reason.contains("redirect mode"),
            "{}",
            refused.reason
        );
    }
    // `manual` is what the engine makes.
    assert!(
        resource::check(
            &record,
            &navigation_to(page, Some(PAGE), RedirectMode::Manual)
        )
        .is_ok()
    );
    let (message, _r) = redirect_with(
        page,
        Some(Ok(other())),
        RequestMode::Navigate,
        PAGE,
        RedirectMode::Manual,
    );
    assert!(resource::check(&record, &message).is_ok());
}

/// Check 8, the redirect: `redirect_that_the_network_answered` in `src/resource.rs`, and
/// `ProcessRecord::hold_answer`.
#[test]
fn check_8_a_redirect_is_followed_only_if_the_network_answered_a_navigation_with_it() {
    let record = holding_one_site();
    let own_page = "http://www.own.example/page.html";
    let target = other();
    let (forged, _r) = redirect_to(own_page, Some(Ok(target.clone())), RequestMode::Navigate);
    let refused = resource::check(&record, &forged).expect_err("a redirect nothing answered");
    assert!(
        refused
            .reason
            .contains("which no answer of the network led"),
        "{}",
        refused.reason
    );
    // A redirect with no address, or an address that is not one, is not followed either.
    for location in [None, Some(Err("not an address".to_owned()))] {
        let (message, _r) = redirect_to(own_page, location, RequestMode::Navigate);
        assert!(resource::check(&record, &message).is_err());
    }
    // And a redirect is only for a navigation.
    record.hold_answer(PAGE, &url(own_page), Some(&target));
    let (message, _r) = redirect_to(own_page, Some(Ok(target.clone())), RequestMode::NoCors);
    let refused = resource::check(&record, &message).expect_err("not a navigation");
    assert!(
        refused.reason.contains("not a navigation"),
        "{}",
        refused.reason
    );
    // Once the network has answered with it, it is followed.
    let (message, _r) = redirect_to(own_page, Some(Ok(target.clone())), RequestMode::Navigate);
    assert!(resource::check(&record, &message).is_ok());
    // But only for the page that the network answered, and for the address that answered.
    let (message, _r) = redirect_with(
        own_page,
        Some(Ok(target.clone())),
        RequestMode::Navigate,
        pipeline(2),
        RedirectMode::Manual,
    );
    assert!(resource::check(&record, &message).is_err());
    let (message, _r) = redirect_to(
        "http://www.own.example/not-named.html",
        Some(Ok(target.clone())),
        RequestMode::Navigate,
    );
    assert!(resource::check(&record, &message).is_err());
    let (message, _r) = redirect_to(
        own_page,
        Some(Ok(url("http://www.own.example/x"))),
        RequestMode::Navigate,
    );
    assert!(resource::check(&record, &message).is_err());
    // The request must be at the address that answered: the network fetches the last address of
    // the list.
    let (message, _r) = redirect_to(own_page, Some(Ok(target.clone())), RequestMode::Navigate);
    let CoreResourceMsg::FetchRedirect(builder, answer, callback) = message else {
        panic!("a redirect");
    };
    let elsewhere = builder.url_list(vec![
        UrlWithBlobClaim::for_url(url("http://www.own.example/not-named.html"))
            .expect("not a blob address"),
    ]);
    let refused = resource::check(
        &record,
        &CoreResourceMsg::FetchRedirect(elsewhere, answer, callback),
    )
    .expect_err("a request at another address");
    assert!(
        refused.reason.contains("for a request that is at"),
        "{}",
        refused.reason
    );
    // Following it uses the answer up.
    let (message, _r) = redirect_to(own_page, Some(Ok(target.clone())), RequestMode::Navigate);
    assert!(resource::rule(&record, message).is_some());
    let (message, answered) = redirect_to(own_page, Some(Ok(target)), RequestMode::Navigate);
    assert!(resource::rule(&record, message).is_none());
    assert!(answered_with_an_error(&answered));
    let refusals = record.refusals();
    assert!(
        refusals
            .last()
            .is_some_and(|refusal| refusal.reason.contains("has followed already")),
        "{refusals:?}"
    );
}

/// Check 8 as a whole (issue #395, and the second review of it): the page that a taken-over
/// process was given is its own server's, which redirects to another site. The process must not
/// come to read that site with its cookies by fetching the page again, by fetching the other site
/// itself, or by asking the network to follow the redirect.
#[test]
fn check_8_a_named_page_that_redirects_is_not_a_way_to_read_another_site() {
    let record = holding_one_site();
    let bank = other();
    let page = "http://www.own.example/redirect.html";
    record.name_page(PAGE, &url(page));

    // The page that it was given: its server redirects to the bank.
    let (message, _answered) = watched_fetch(page, RequestMode::Navigate);
    let network = network_side(resource::rule(&record, message).expect("the named page"));
    network_answers(&network, page, Some(&bank));
    // F17 (#941): the bank's page runs in the bank's process, and this one does not come to hold
    // the site.
    thread::sleep(Duration::from_millis(500));
    assert!(!record.holds_site_of_url(&bank), "{:?}", record.sites());

    // It asks for the same page again, and has the network follow the redirect: refused, so the
    // bank's page with the bank's cookies does not reach it.
    let (message, answered) =
        watched_navigation(page, RequestMode::Navigate, PAGE, RedirectMode::Follow);
    assert!(resource::rule(&record, message).is_none());
    assert!(answered_with_an_error(&answered));
    // The same page again, as the engine asks: refused, the name is used up.
    let (message, answered) = watched_fetch(page, RequestMode::Navigate);
    assert!(resource::rule(&record, message).is_none());
    assert!(answered_with_an_error(&answered));
    // The bank's address itself.
    let (message, answered) = watched_fetch(bank.as_str(), RequestMode::Navigate);
    assert!(resource::rule(&record, message).is_none());
    assert!(answered_with_an_error(&answered));
    // And the redirect that the network answered with is not this process's to follow.
    let (message, answered) = redirect_to(page, Some(Ok(bank)), RequestMode::Navigate);
    assert!(resource::rule(&record, message).is_none());
    assert!(answered_with_an_error(&answered));
}

/// The answer of the network to a navigation: a redirect with `status` from `at` to `to`, with
/// the headers of a redirect that keeps something to itself.
fn network_redirects(
    network: &GenericCallback<FetchResponseMsg>,
    at: &str,
    to: &ServoUrl,
    status: u16,
) {
    let mut metadata = Metadata::default(url(at));
    metadata.location_url = Some(Ok(to.clone()));
    metadata.status = HttpStatus::new_raw(status, vec![]);
    let mut headers = http::HeaderMap::new();
    for (name, value) in [
        (http::header::SET_COOKIE, "sid=secret"),
        (http::header::REFERRER_POLICY, "origin"),
    ] {
        headers.insert(name, http::HeaderValue::from_static(value));
    }
    metadata.headers = Some(Serde(headers));
    network
        .send(FetchResponseMsg::ProcessResponse(
            net_traits::request::RequestId::default(),
            Ok(FetchMetadata::Unfiltered(metadata)),
        ))
        .expect("the answer");
}

/// Check 8, a redirect to another site (#941): the constellation is told, with what the request
/// that follows it needs, and the process is told nothing and is given nothing.
#[test]
fn check_8_a_redirect_to_another_site_is_told_to_the_constellation_and_not_to_the_process() {
    for status in [302, 307, 308] {
        let record = holding_one_site();
        let (tell, told) = mpsc::channel();
        record.on_redirect_to_another_site(move |page, redirect, _| {
            let _ = tell.send((page, redirect));
        });
        let page = "http://www.own.example/redirect.html";
        let bank = other();
        record.name_page(PAGE, &url(page));
        let (message, answered) = watched_fetch(page, RequestMode::Navigate);
        let network = network_side(resource::rule(&record, message).expect("the named page"));
        network_redirects(&network, page, &bank, status);

        let (redirected, redirect) = told
            .recv_timeout(Duration::from_secs(10))
            .expect("the constellation is told");
        assert_eq!(redirected, PAGE);
        assert_eq!(redirect.response.url, url(page));
        assert_eq!(redirect.response.location_url, Some(Ok(bank.clone())));
        assert_eq!(redirect.response.status_code, status);
        assert_eq!(redirect.url_list, [url(page)]);
        let mut headers: Vec<&str> = redirect
            .response
            .headers
            .keys()
            .map(|name| name.as_str())
            .collect();
        headers.sort_unstable();
        assert_eq!(headers, ["location", "referrer-policy"]);
        // The network goes where this header says.
        assert_eq!(
            redirect.response.headers.get(http::header::LOCATION),
            Some(&http::HeaderValue::from_str(bank.as_str()).expect("a header"))
        );

        // Neither the redirect nor what comes after it reaches the process.
        network
            .send(FetchResponseMsg::ProcessResponseEOF(
                net_traits::request::RequestId::default(),
                Ok(()),
                ResourceFetchTiming::new(ResourceTimingType::Navigation),
            ))
            .expect("the end");
        assert!(answered.recv_timeout(Duration::from_millis(500)).is_err());
        assert!(!record.holds_site_of_url(&bank), "{:?}", record.sites());
        assert!(!record.is_answered_with(PAGE, &url(page), &bank));
        assert!(!record.may_be_final_url_of(PAGE, &bank));
    }

    // A redirect within the site is the process's to follow, as before.
    let record = holding_one_site();
    record.on_redirect_to_another_site(|_, _, _| panic!("this redirect stays"));
    let page = "http://www.own.example/redirect.html";
    let next = url("https://login.own.example/next");
    record.name_page(PAGE, &url(page));
    let (message, answered) = watched_fetch(page, RequestMode::Navigate);
    let network = network_side(resource::rule(&record, message).expect("the named page"));
    network_redirects(&network, page, &next, 307);
    assert!(answered.recv_timeout(Duration::from_secs(10)).is_ok());
    assert!(record.holds_site_of_url(&next));
    assert!(record.is_answered_with(PAGE, &url(page), &next));
}

/// The network answers a navigation of `record`'s page with a redirect to `to`: where the
/// process is answered.
fn navigation_redirected(
    record: &Arc<ProcessRecord>,
    to: &ServoUrl,
) -> mpsc::Receiver<FetchResponseMsg> {
    let page = "http://www.own.example/redirect.html";
    record.name_page(PAGE, &url(page));
    let (message, answered) = watched_fetch(page, RequestMode::Navigate);
    let network = network_side(resource::rule(record, message).expect("the named page"));
    network_redirects(&network, page, to, 302);
    answered
}

/// Whether the process is answered with the network error of a redirect that cannot wait.
fn ends_in_a_network_error(answered: mpsc::Receiver<FetchResponseMsg>) -> bool {
    matches!(
        answered.recv_timeout(Duration::from_secs(10)),
        Ok(FetchResponseMsg::ProcessResponse(
            _,
            Err(NetworkError::ConnectionFailure)
        ))
    )
}

/// A process's record, and what waits for a constellation that takes nothing.
fn unread_redirects() -> (Arc<ProcessRecord>, mpsc::Receiver<RedirectPlace>) {
    let record = holding_one_site();
    let (tell, waiting) = mpsc::channel();
    let within = tell.clone();
    record.on_redirect_to_another_site(move |_, _, place| {
        let _ = tell.send(place);
    });
    record.on_redirect_within_the_site(move |_, _, place| {
        let _ = within.send(place);
    });
    (record, waiting)
}

/// Redirect `number` navigations of the process to `to`, each of which the constellation is
/// told of and does not take.
fn leave_waiting(
    (record, waiting): &(Arc<ProcessRecord>, mpsc::Receiver<RedirectPlace>),
    number: usize,
    to: &ServoUrl,
) -> Vec<RedirectPlace> {
    (0..number)
        .map(|_| {
            navigation_redirected(record, to);
            waiting
                .recv_timeout(Duration::from_secs(10))
                .expect("the constellation is told")
        })
        .collect()
}

/// Check 8, what the constellation has not taken is bounded for each process (#719): a
/// constellation that takes nothing is told of no more than so many redirects, and of so many
/// bytes of them. The rest are answered with a network error.
#[test]
fn check_8_redirects_that_wait_for_the_constellation_are_bounded() {
    let next = url("https://login.own.example/next");
    let from = url("http://www.own.example/redirect.html");

    // In number.
    let full = unread_redirects();
    let held = leave_waiting(&full, MOST_WAITING_REDIRECTS, &other());
    assert!(ends_in_a_network_error(navigation_redirected(
        &full.0,
        &other()
    )));
    assert_eq!(full.0.refused(), 1);
    // A redirect within the site is not the process's to follow either: the constellation
    // has not heard of it.
    assert!(ends_in_a_network_error(navigation_redirected(
        &full.0, &next
    )));
    assert!(!full.0.is_answered_with(PAGE, &from, &next));
    assert!(full.1.try_recv().is_err(), "the constellation was told");

    // Another process's redirects are its own.
    leave_waiting(&unread_redirects(), 1, &other());

    // Those are taken now: there is room again.
    drop(held);
    leave_waiting(&full, 1, &next);

    // In bytes: each holds its address twice, as an address and as a header.
    let long = url(&format!(
        "https://shop.other.example/{}",
        "a".repeat(1 << 20)
    ));
    let full = unread_redirects();
    let _held = leave_waiting(&full, MOST_WAITING_REDIRECT_BYTES / (2 << 20) - 1, &long);
    assert!(ends_in_a_network_error(navigation_redirected(
        &full.0, &long
    )));
}

/// Check 8, the other end of a redirect to another site (#941): the process that the
/// constellation puts the page into follows the redirect, once. It is not given the address to
/// navigate to, and does not come to hold the site that redirected.
#[test]
fn check_8_the_process_of_the_other_site_follows_the_redirect_once() {
    let from = url("http://www.third.example/redirect.html");
    let record = holding_one_site();
    let load = LoadData::new_for_new_unrelated_webview(own());
    record.name_redirect(PAGE, &load, &from, &own());

    assert!(!record.holds_site_of_url(&from), "{:?}", record.sites());
    let (message, answered) = watched_fetch(own().as_str(), RequestMode::Navigate);
    assert!(resource::rule(&record, message).is_none());
    assert!(answered_with_an_error(&answered));
    let follow = || redirect_to(from.as_str(), Some(Ok(own())), RequestMode::Navigate);
    assert!(resource::rule(&record, follow().0).is_some());
    assert!(resource::rule(&record, follow().0).is_none());
}

/// Check 8 as a whole (issue #395): a process that starts a navigation of its own to a server that
/// redirects to another site is not given that site, and neither is the process of a page that
/// the constellation put there (#941).
#[test]
fn check_8_a_redirect_that_the_process_chose_leaves_it_without_the_other_sites_cookies_and_storage()
{
    let record = holding_one_site();
    let elsewhere = other();

    // What the process tries: a navigation to a redirecting page of a server of its own. The
    // address is its own site's but nobody named it. It is refused, and answered.
    let (attempt, answered) = watched_fetch(
        "http://www.own.example/redirect-to-the-bank.html",
        RequestMode::Navigate,
    );
    assert!(resource::rule(&record, attempt).is_none());
    assert!(answered_with_an_error(&answered));
    // It tries to follow the redirect that it made up.
    let (made_up, answered) = redirect_to(
        "http://www.own.example/page.html",
        Some(Ok(elsewhere.clone())),
        RequestMode::Navigate,
    );
    assert!(resource::rule(&record, made_up).is_none());
    assert!(answered_with_an_error(&answered));
    assert_eq!(record.refused(), 2);

    // It is refused that site's cookies, storage and origin, as before any of this.
    assert!(!record.holds_site_of_url(&elsewhere));
    for (name, message) in cookie_messages(&record, &elsewhere, CookieSource::NonHTTP) {
        resource::check(&record, &message)
            .expect_err(&format!("{name} for the site that no redirect led to"));
    }
    let (get, _g) = channel().expect("a channel");
    let get_item = WebStorageThreadMsg::GetItem(
        get,
        WebStorageType::Local,
        TEST_WEBVIEW_ID,
        origin(&elsewhere),
        "k".to_owned(),
    );
    assert!(storage::check_web_storage(&record, &get_item).is_err());
    // (A request for another site's address, made for the process's own origin, is check 12's.)
    let (message, _r) = watched_fetch(elsewhere.as_str(), RequestMode::NoCors);
    assert!(resource::check(&record, &message).is_ok());

    // The same redirect from a page that the constellation put in the process, as a link to
    // the page that the person clicked would be: the site is another process's (#941).
    let redirecting = url("http://www.own.example/redirect.html");
    record.hold_url(&redirecting);
    record.name_page(PAGE, &redirecting);
    let (message, _answered) = watched_fetch(
        "http://www.own.example/redirect.html",
        RequestMode::Navigate,
    );
    let passed = resource::rule(&record, message).expect("a named navigation is passed on");
    let network = network_side(passed);
    network_answers(&network, redirecting.as_str(), Some(&elsewhere));
    thread::sleep(Duration::from_millis(500));
    assert!(!record.holds_site_of_url(&elsewhere));
    assert!(!record.is_answered_with(PAGE, &redirecting, &elsewhere));
    let (follow, answered) = redirect_to(
        "http://www.own.example/redirect.html",
        Some(Ok(elsewhere)),
        RequestMode::Navigate,
    );
    assert!(resource::rule(&record, follow).is_none());
    assert!(answered_with_an_error(&answered));
}

/// A redirect to a `file:` address is the server's to send, and gives the process no `file:`
/// page: `ProcessRecord::hold_answer`.
#[test]
fn check_8_a_redirect_to_a_file_address_gives_no_file_page() {
    let record = holding_one_site();
    let redirecting = url("http://www.own.example/redirect.html");
    record.name_page(PAGE, &redirecting);
    let (message, _answered) = watched_fetch(redirecting.as_str(), RequestMode::Navigate);
    let network = network_side(resource::rule(&record, message).expect("passed on"));
    network_answers(
        &network,
        redirecting.as_str(),
        Some(&url("file:///etc/hostname")),
    );
    assert!(!record.holds_file_page());
    let (message, _r) = watched_fetch("file:///etc/hostname", RequestMode::NoCors);
    assert!(resource::check(&record, &message).is_err());
    let (message, _r) = redirect_to(
        "http://www.own.example/redirect.html",
        Some(Ok(url("file:///etc/hostname"))),
        RequestMode::Navigate,
    );
    assert!(resource::check(&record, &message).is_err());
}

/// The process of a frame of `other()`, framed by a page of `own()` (issue #408): it holds the
/// frame's site and not the site of the page that framed it, and the constellation put the frame's
/// page into it, at the frame's address.
fn process_of_a_frame_of_another_site() -> std::sync::Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("frame");
    record.hold_url(&other());
    for page in [PAGE, pipeline(2)] {
        record.hold_pipeline_as(page, TEST_WEBVIEW_ID, &other(), true, true);
    }
    record.name_page(PAGE, &other());
    record
}

/// A navigation to the frame's address, made for `for_origin` (as the request's origin, or as its
/// client's), in the mode `mode`, for the page `pipeline`.
fn frame_request(
    for_origin: &ServoUrl,
    as_client: bool,
    pipeline: PipelineId,
    mode: RequestMode,
) -> CoreResourceMsg {
    let builder = RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(other()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .mode(mode)
    .pipeline_id(Some(pipeline))
    .redirect_mode(RedirectMode::Manual);
    let builder = if as_client {
        let mut client = client_of(Origin::Origin(origin(for_origin)));
        client.is_nested_browsing_context = true;
        builder.client(client)
    } else {
        builder.origin(origin(for_origin))
    };
    CoreResourceMsg::Fetch(builder, FetchChannels::Prefetch)
}

/// Check 7, the navigation of a frame of another site (issue #408):
/// `named_initiator_of_navigation` in `src/resource.rs`, and `ProcessRecord::name_initiator`.
///
/// A navigation is made for its initiator, the page that framed the frame, whose site the frame's
/// process does not hold. The constellation names that origin for the one page, and only a
/// navigation of that page may be made for it. Check 7 still refuses every other origin, and every
/// other request, of the same process.
#[test]
fn check_7_a_frame_of_another_site_is_fetched_for_the_origin_that_the_constellation_named() {
    let record = process_of_a_frame_of_another_site();
    let parent = own();
    let request =
        |for_origin: &ServoUrl, pipeline, mode| frame_request(for_origin, false, pipeline, mode);

    // Nothing is named yet: the page that framed it is of a site that the process does not hold.
    let refused = resource::check(&record, &request(&parent, PAGE, RequestMode::Navigate))
        .expect_err("a request for an origin whose site the process does not hold");
    assert!(
        refused.reason.contains("whose site it does not hold"),
        "{}",
        refused.reason
    );

    // The constellation names the origin of the page that framed this one, for this page.
    record.name_initiator(PAGE, &own(), &origin(&parent));
    assert!(resource::check(&record, &request(&parent, PAGE, RequestMode::Navigate)).is_ok());
    // The origin of the request's client is held to the same rule, and is passed the same way.
    assert!(
        resource::check(
            &record,
            &frame_request(&parent, true, PAGE, RequestMode::Navigate)
        )
        .is_ok()
    );

    // It is the one origin that was named, not any other origin and not the site that holds it.
    let third = url("https://third.example/");
    for (what, message) in [
        (
            "another origin",
            request(&third, PAGE, RequestMode::Navigate),
        ),
        (
            "another origin as the client's",
            frame_request(&third, true, PAGE, RequestMode::Navigate),
        ),
    ] {
        assert!(resource::check(&record, &message).is_err(), "{what}");
    }
    // It is for the navigation of the page that it was named for: not for another page's, even
    // one that the constellation named an address for, and not for a request that is no
    // navigation.
    record.name_page(pipeline(2), &other());
    let refused = resource::check(
        &record,
        &request(&parent, pipeline(2), RequestMode::Navigate),
    )
    .expect_err("a navigation of a page that the origin was not named for");
    assert!(
        refused.reason.contains("whose site it does not hold"),
        "{}",
        refused.reason
    );
    for mode in [
        RequestMode::NoCors,
        RequestMode::CorsMode,
        RequestMode::SameOrigin,
    ] {
        let shown = format!("{mode:?}");
        assert!(
            resource::check(&record, &request(&parent, PAGE, mode)).is_err(),
            "a request in the mode {shown}"
        );
    }
    // A process of which the constellation named nothing is refused the same request.
    assert!(
        resource::check(
            &process_of_a_frame_of_another_site(),
            &request(&parent, PAGE, RequestMode::Navigate)
        )
        .is_err()
    );

    // The name is not a way to fetch another address: check 8 still decides what is fetched, and
    // once.
    let elsewhere = frame_request(&parent, false, PAGE, RequestMode::Navigate);
    let CoreResourceMsg::Fetch(mut builder, channels) = elsewhere else {
        panic!("a request");
    };
    builder.url = UrlWithBlobClaim::for_url(url("https://shop.other.example/elsewhere"))
        .expect("not a blob address");
    let refused = resource::check(&record, &CoreResourceMsg::Fetch(builder, channels))
        .expect_err("a navigation to an address that was not named");
    assert!(
        refused.reason.contains("navigated to"),
        "{}",
        refused.reason
    );
    let (first, _answered) = frame_navigation_with_callback(&parent);
    assert!(resource::rule(&record, first).is_some());
    let (again, answered) = frame_navigation_with_callback(&parent);
    assert!(resource::rule(&record, again).is_none());
    assert!(answered_with_an_error(&answered));
    assert!(
        record
            .refusals()
            .last()
            .is_some_and(|refusal| refusal.reason.contains("has fetched already")),
        "{:?}",
        record.refusals()
    );
}

/// The navigation of the frame's page, as the engine makes it: for `parent`, and with a callback
/// that writes down what is sent to it.
fn frame_navigation_with_callback(
    parent: &ServoUrl,
) -> (CoreResourceMsg, mpsc::Receiver<FetchResponseMsg>) {
    let (message, received) = watched_fetch(other().as_str(), RequestMode::Navigate);
    let CoreResourceMsg::Fetch(builder, channels) = message else {
        panic!("a request");
    };
    (
        CoreResourceMsg::Fetch(builder.origin(origin(parent)), channels),
        received,
    )
}

/// Check 7 and check 8 together, a redirect of a frame of another site (issue #408): the redirect
/// that the network answered the frame's navigation with is followed for the same origin as the
/// navigation was made for, and only that.
#[test]
fn check_7_the_redirect_of_a_frame_of_another_site_is_followed_for_the_same_origin() {
    let to = "https://shop.other.example/basket";
    let next = url("https://login.other.example/next");
    let redirect = |pipeline| {
        redirect_with(
            to,
            Some(Ok(next.clone())),
            RequestMode::Navigate,
            pipeline,
            RedirectMode::Manual,
        )
        .0
    };

    // The network answered with a redirect; the constellation named nothing for the page: the
    // request for the page that framed it is refused.
    let record = process_of_a_frame_of_another_site();
    record.hold_answer(PAGE, &url(to), Some(&next));
    let refused = resource::check(&record, &redirect(PAGE))
        .expect_err("a redirect for an origin whose site is not held");
    assert!(
        refused.reason.contains("whose site it does not hold"),
        "{}",
        refused.reason
    );

    // Named, it is followed (the helper makes the request for `own()`, the page that framed).
    record.name_initiator(PAGE, &own(), &origin(&own()));
    assert!(resource::check(&record, &redirect(PAGE)).is_ok());
    // ... for that page's answer only (check 8), and once.
    assert!(resource::check(&record, &redirect(pipeline(2))).is_err());
    assert!(resource::rule(&record, redirect(PAGE)).is_some());
    assert!(resource::rule(&record, redirect(PAGE)).is_none());
}

/// Check 12, opaque response blocking: `orb::judge` and `watch` in `src/resource.rs`.
#[test]
fn check_12_a_cookie_bearing_cross_site_answer_that_is_opaque_reaches_the_process_as_nothing() {
    let record = holding_one_site();
    let opaque = |content_type: &str, set_cookie: bool| {
        let mut metadata = Metadata::default(url("https://shop.other.example/account.json"));
        let mut headers = http::HeaderMap::new();
        headers.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_str(content_type).expect("a header value"),
        );
        if set_cookie {
            headers.insert(
                http::header::SET_COOKIE,
                http::HeaderValue::from_static("sid=secret; HttpOnly"),
            );
        }
        metadata.headers = Some(Serde(headers));
        FetchMetadata::Filtered {
            filtered: FilteredMetadata::Opaque,
            unsafe_: metadata,
        }
    };
    let id = net_traits::request::RequestId::default();
    let body: &'static [u8] = b"{\"name\":\"Ada\",\"balance\":100}";

    // A page of another site that carries the user's cookies (the network chooses them by the
    // address, not by the origin that the request is made for): a no-cors request made for the
    // process's own origin. The network answers with the whole body, as it does.
    let (message, received) = watched_fetch(
        "https://shop.other.example/account.json",
        RequestMode::NoCors,
    );
    let network = network_side(resource::rule(&record, message).expect("passed on"));
    network
        .send(FetchResponseMsg::ProcessResponse(
            id,
            Ok(opaque("application/json", true)),
        ))
        .expect("the answer");
    network
        .send(FetchResponseMsg::ProcessResponseChunk(id, body.into()))
        .expect("the body");
    network
        .send(FetchResponseMsg::ProcessResponseEOF(
            id,
            Ok(()),
            net_traits::ResourceFetchTiming::new(net_traits::ResourceTimingType::Resource),
        ))
        .expect("the end");
    let all: Vec<FetchResponseMsg> = received.try_iter().collect();
    assert_eq!(all.len(), 2, "{all:?}");
    assert!(
        matches!(&all[0], FetchResponseMsg::ProcessResponse(_, Err(_))),
        "{all:?}"
    );
    assert!(
        matches!(&all[1], FetchResponseMsg::ProcessResponseEOF(_, Err(_), _)),
        "{all:?}"
    );
    assert!(
        !all.iter()
            .any(|message| matches!(message, FetchResponseMsg::ProcessResponseChunk(..))),
        "no body"
    );

    // What a page of another site loads: an image goes on, whole, without the cookies that its
    // answer set.
    let (message, received) =
        watched_fetch("https://shop.other.example/logo.png", RequestMode::NoCors);
    let network = network_side(resource::rule(&record, message).expect("passed on"));
    network
        .send(FetchResponseMsg::ProcessResponse(
            id,
            Ok(opaque("image/png", true)),
        ))
        .expect("the answer");
    network
        .send(FetchResponseMsg::ProcessResponseChunk(
            id,
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..].to_vec().into(),
        ))
        .expect("the body");
    network
        .send(FetchResponseMsg::ProcessResponseChunk(
            id,
            vec![0u8; 1500].into(),
        ))
        .expect("the body");
    let all: Vec<FetchResponseMsg> = received.try_iter().collect();
    assert_eq!(all.len(), 3, "{all:?}");
    let FetchResponseMsg::ProcessResponse(_, Ok(FetchMetadata::Filtered { unsafe_, .. })) = &all[0]
    else {
        panic!("{all:?}");
    };
    assert!(
        unsafe_
            .headers
            .as_ref()
            .expect("headers")
            .0
            .get(http::header::SET_COOKIE)
            .is_none(),
        "the cookie that the other site set stays in the first process"
    );

    // A request of the process's own origin is the page's own: not touched.
    let (message, received) =
        watched_fetch("http://www.own.example/data.json", RequestMode::SameOrigin);
    let network = network_side(resource::rule(&record, message).expect("passed on"));
    network
        .send(FetchResponseMsg::ProcessResponse(
            id,
            Ok(FetchMetadata::Unfiltered(Metadata::default(url(
                "http://www.own.example/data.json",
            )))),
        ))
        .expect("the answer");
    network
        .send(FetchResponseMsg::ProcessResponseChunk(id, body.into()))
        .expect("the body");
    assert_eq!(received.try_iter().count(), 2);
}

/// Check 12, whichever mode the request names, and whether or not its client names an answer that
/// was kept: `watch` in `src/resource.rs`. The network answers a request whose client names a kept
/// answer (a preload) with that answer, opaque if the request that it was kept for was `no-cors`,
/// and does not compare the modes; a service worker could answer opaquely as well.
#[test]
fn check_12_an_opaque_answer_is_filtered_for_a_request_of_any_mode() {
    let record = holding_one_site();
    let id = net_traits::request::RequestId::default();
    let kept_at = "https://shop.other.example/account.json";
    let body: &'static [u8] = b"{\"name\":\"Ada\",\"balance\":100}";
    let asked = |mode: RequestMode, names_a_kept_answer: bool| {
        let (message, received) = watched_fetch(kept_at, mode);
        let CoreResourceMsg::Fetch(builder, channels) = message else {
            unreachable!("a fetch")
        };
        let mut client = client_of(Origin::Origin(origin(&own())));
        if names_a_kept_answer {
            let kept = PreloadId::default();
            record.keep_answer(&kept);
            client
                .preloaded_resources
                .insert(PreloadKey::new(&builder), kept);
        }
        let message = CoreResourceMsg::Fetch(builder.client(client), channels);
        let network = network_side(resource::rule(&record, message).expect("passed on"));
        (network, received)
    };
    let answer = |network: &GenericCallback<FetchResponseMsg>, metadata: FetchMetadata| {
        for message in [
            FetchResponseMsg::ProcessResponse(id, Ok(metadata)),
            FetchResponseMsg::ProcessResponseChunk(id, body.into()),
            FetchResponseMsg::ProcessResponseEOF(
                id,
                Ok(()),
                net_traits::ResourceFetchTiming::new(net_traits::ResourceTimingType::Resource),
            ),
        ] {
            network.send(message).expect("the answer");
        }
    };
    let json = || {
        let mut metadata = Metadata::default(url(kept_at));
        let mut headers = http::HeaderMap::new();
        headers.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("application/json"),
        );
        metadata.headers = Some(Serde(headers));
        metadata
    };
    for (mode, names_one) in [
        (RequestMode::SameOrigin, true),
        (RequestMode::CorsMode, true),
        (RequestMode::NoCors, true),
        (RequestMode::SameOrigin, false),
        (RequestMode::CorsMode, false),
        (RequestMode::NoCors, false),
    ] {
        // Another site's opaque answer: nothing of it goes on.
        let (network, received) = asked(mode.clone(), names_one);
        answer(
            &network,
            FetchMetadata::Filtered {
                filtered: FilteredMetadata::Opaque,
                unsafe_: json(),
            },
        );
        let all: Vec<FetchResponseMsg> = received.try_iter().collect();
        assert!(
            matches!(
                all[..],
                [
                    FetchResponseMsg::ProcessResponse(_, Err(_)),
                    FetchResponseMsg::ProcessResponseEOF(_, Err(_), _)
                ]
            ),
            "{mode:?}, {names_one}: {all:?}"
        );
        // An answer of the page's own site or allowed by CORS, an ordinary preload among them, is
        // the page's to read, and goes on whole.
        let exposed = || net_traits::ExposedMetadata::from(json());
        for readable in [
            FetchMetadata::Unfiltered(json()),
            FetchMetadata::Filtered {
                filtered: FilteredMetadata::Basic(exposed()),
                unsafe_: json(),
            },
            FetchMetadata::Filtered {
                filtered: FilteredMetadata::Cors(exposed()),
                unsafe_: json(),
            },
        ] {
            let said = format!("{readable:?}");
            let (network, received) = asked(mode.clone(), names_one);
            answer(&network, readable);
            let all: Vec<FetchResponseMsg> = received.try_iter().collect();
            let [
                FetchResponseMsg::ProcessResponse(_, Ok(metadata)),
                FetchResponseMsg::ProcessResponseChunk(_, chunk),
                FetchResponseMsg::ProcessResponseEOF(_, Ok(()), _),
            ] = &all[..]
            else {
                panic!("{mode:?}: {all:?}")
            };
            assert_eq!(format!("{metadata:?}"), said, "{mode:?}");
            assert_eq!(chunk[..], *body, "{mode:?}");
        }
    }
}

/// Check 12, the ways to send a request whose answer is not filtered: a navigation, and the
/// redirect of one, name no kept answer (`a_navigation_names_no_kept_answer` in
/// `src/resource.rs`).
#[test]
fn check_12_a_navigation_that_names_a_kept_answer_is_refused() {
    let next = url("http://www.own.example/next.html");
    let navigation = || {
        watched_navigation(
            own().as_str(),
            RequestMode::Navigate,
            PAGE,
            RedirectMode::Manual,
        )
    };
    let redirect = || {
        redirect_to(
            own().as_str(),
            Some(Ok(next.clone())),
            RequestMode::Navigate,
        )
    };
    let with_client = |message: CoreResourceMsg, names_one: bool| {
        let client = |builder: &RequestBuilder| {
            let mut client = client_of(Origin::Origin(origin(&own())));
            if names_one {
                client
                    .preloaded_resources
                    .insert(PreloadKey::new(builder), PreloadId::default());
            }
            client
        };
        match message {
            CoreResourceMsg::Fetch(builder, channels) => {
                let client = client(&builder);
                CoreResourceMsg::Fetch(builder.client(client), channels)
            },
            CoreResourceMsg::FetchRedirect(builder, answer, callback) => {
                let client = client(&builder);
                CoreResourceMsg::FetchRedirect(builder.client(client), answer, callback)
            },
            other => panic!("not a request: {other:?}"),
        }
    };
    for (name, (message, received), (honest, _honest_received)) in [
        ("Fetch", navigation(), navigation()),
        ("FetchRedirect", redirect(), redirect()),
    ] {
        let record = holding_one_site();
        record.name_page(PAGE, &own());
        record.hold_answer(PAGE, &own(), Some(&next));
        assert!(
            resource::rule(&record, with_client(message, true)).is_none(),
            "{name}"
        );
        assert!(answered_with_an_error(&received), "{name}");
        let refusals = record.refusals();
        assert!(
            refusals
                .last()
                .is_some_and(|refusal| refusal.reason.contains("named an answer that the network")),
            "{name}: {refusals:?}"
        );
        // The refusal used nothing up, and the same navigation that names none is passed on.
        assert!(
            resource::rule(&record, with_client(honest, false)).is_some(),
            "{name}: {:?}",
            record.refusals()
        );
    }
}

/// Check 12, an answer that is kept for the Cache API: the mark that asks for one is taken off a
/// request, which goes on without it (`keep_nothing_for_the_cache_api` in `src/resource.rs`). With
/// service workers switched on too: `arms.rs` and `tests/service_workers.rs`.
#[test]
fn check_12_no_answer_is_kept_for_the_cache_api_while_it_is_off() {
    // The default, which no test of this program changes.
    assert!(!servo_config::pref!(dom_serviceworker_enabled));
    let next = url("http://www.own.example/next.html");
    let (request, _received) = watched_fetch(own().as_str(), RequestMode::NoCors);
    let (redirect, _redirect_received) = redirect_to(
        own().as_str(),
        Some(Ok(next.clone())),
        RequestMode::Navigate,
    );
    for (name, mut message) in [("Fetch", request), ("FetchRedirect", redirect)] {
        let record = holding_one_site();
        record.name_page(PAGE, &own());
        record.hold_answer(PAGE, &own(), Some(&next));
        match &mut message {
            CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..) => {
                builder.retain_response_for_cache = true;
            },
            other => panic!("not a request: {other:?}"),
        }
        match resource::rule(&record, message) {
            Some(
                CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..),
            ) => assert!(!builder.retain_response_for_cache, "{name}"),
            other => panic!("{name}: {other:?}, {:?}", record.refusals()),
        }
    }
}

/// Check 12, a video of another site seeks (issue #940): after the gate has seen the start of the
/// file sniff as video, a part from its middle goes on. A part of an HTML or JSON answer does
/// not, although the request says that it is a media element's.
#[test]
fn check_12_a_video_of_another_site_seeks_and_nothing_else_is_read_in_parts() {
    let record = holding_one_site();
    let id = net_traits::request::RequestId::default();
    let part = |at: &str, content_type: &str, range: &str, body: &'static [u8]| {
        let (message, received) = watched_fetch(at, RequestMode::NoCors);
        let CoreResourceMsg::Fetch(builder, channels) = message else {
            unreachable!("a fetch")
        };
        let message = CoreResourceMsg::Fetch(builder.destination(Destination::Video), channels);
        let network = network_side(resource::rule(&record, message).expect("passed on"));
        let mut metadata = Metadata::default(url(at));
        let mut headers = http::HeaderMap::new();
        headers.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_str(content_type).expect("a header value"),
        );
        headers.insert(
            http::header::CONTENT_RANGE,
            http::HeaderValue::from_str(range).expect("a header value"),
        );
        metadata.headers = Some(Serde(headers));
        metadata.status = net_traits::http_status::HttpStatus::new_raw(206, Vec::new());
        for message in [
            FetchResponseMsg::ProcessResponse(
                id,
                Ok(FetchMetadata::Filtered {
                    filtered: FilteredMetadata::Opaque,
                    unsafe_: metadata,
                }),
            ),
            FetchResponseMsg::ProcessResponseChunk(id, body.into()),
            FetchResponseMsg::ProcessResponseEOF(
                id,
                Ok(()),
                net_traits::ResourceFetchTiming::new(net_traits::ResourceTimingType::Resource),
            ),
        ] {
            network.send(message).expect("the answer");
        }
        let all: Vec<FetchResponseMsg> = received.try_iter().collect();
        matches!(
            all[..],
            [
                FetchResponseMsg::ProcessResponse(_, Ok(_)),
                FetchResponseMsg::ProcessResponseChunk(..),
                FetchResponseMsg::ProcessResponseEOF(_, Ok(()), _)
            ]
        )
    };
    let clip = "https://shop.other.example/clip.mp4";
    let start: &[u8] = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom";
    let later = "bytes 5000-5999/9000";

    // Nothing is known of the address yet: the middle of it is refused.
    assert!(!part(clip, "video/mp4", later, b"frames"));
    assert!(part(clip, "video/mp4", "bytes 0-23/9000", start));
    assert!(part(clip, "video/mp4", later, b"frames"));
    for (at, content_type, body) in [
        ("account.html", "text/html", &b"<html>balance 100"[..]),
        ("account.json", "application/json", b"{\"balance\":100}"),
    ] {
        let at = format!("https://shop.other.example/{at}");
        for range in ["bytes 0-16/17", later] {
            assert!(!part(&at, content_type, range, body), "{at} {range}");
        }
        // Also from the address that began as video.
        assert!(!part(clip, content_type, later, body), "{content_type}");
    }
}

/// Check 12, the step that needs a JavaScript parser: `orb::judge` (`Verdict::Empty`) and
/// `OpaqueResponseBlocking`. A plain-text answer of another site, which the specification would
/// allow if it parses as JavaScript and block if it does not, reaches the process as a successful
/// opaque answer with no body and no headers, whatever it holds: a page's `fetch` of it is
/// resolved (as the web platform tests of `fetch` expect for `top.txt`), and nothing of it is
/// read by a process that has been taken over.
#[test]
fn check_12_a_plain_text_answer_of_another_site_reaches_the_process_empty() {
    let record = holding_one_site();
    let id = net_traits::request::RequestId::default();
    for body in [&b"top"[..], b"balance=100", b"{\"balance\":100}"] {
        let (message, received) =
            watched_fetch("https://shop.other.example/top.txt", RequestMode::NoCors);
        let network = network_side(resource::rule(&record, message).expect("passed on"));
        let mut metadata = Metadata::default(url("https://shop.other.example/top.txt"));
        let mut headers = http::HeaderMap::new();
        headers.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("text/plain"),
        );
        headers.insert(
            http::header::SET_COOKIE,
            http::HeaderValue::from_static("sid=secret; HttpOnly"),
        );
        metadata.headers = Some(Serde(headers));
        network
            .send(FetchResponseMsg::ProcessResponse(
                id,
                Ok(FetchMetadata::Filtered {
                    filtered: FilteredMetadata::Opaque,
                    unsafe_: metadata,
                }),
            ))
            .expect("the answer");
        network
            .send(FetchResponseMsg::ProcessResponseChunk(id, body.into()))
            .expect("the body");
        network
            .send(FetchResponseMsg::ProcessResponseEOF(
                id,
                Ok(()),
                net_traits::ResourceFetchTiming::new(net_traits::ResourceTimingType::Resource),
            ))
            .expect("the end");
        let all: Vec<FetchResponseMsg> = received.try_iter().collect();
        assert_eq!(all.len(), 2, "{all:?}");
        let FetchResponseMsg::ProcessResponse(_, Ok(FetchMetadata::Filtered { unsafe_, .. })) =
            &all[0]
        else {
            panic!("an answer, and not an error: {all:?}");
        };
        assert!(unsafe_.headers.is_none(), "{unsafe_:?}");
        assert!(unsafe_.content_type.is_none(), "{unsafe_:?}");
        assert!(
            matches!(&all[1], FetchResponseMsg::ProcessResponseEOF(_, Ok(()), _)),
            "{all:?}"
        );
    }
}

/// Check 12, step 5 of ORB: a partial answer that does not begin at byte 0 is blocked. A page may
/// send `Range` with `no-cors` (it is CORS-safelisted): `Range: bytes=33-` of a private text file
/// that holds `GIF89a` at offset 33 would give it the rest of the file, whole, as an image.
#[test]
fn check_12_a_partial_answer_from_the_middle_of_a_file_reaches_the_process_as_a_network_error() {
    let record = holding_one_site();
    let id = net_traits::request::RequestId::default();
    let answer = |range: &str, body: &'static [u8]| {
        let (message, received) =
            watched_fetch("https://shop.other.example/notes.txt", RequestMode::NoCors);
        let network = network_side(resource::rule(&record, message).expect("passed on"));
        let mut metadata = Metadata::default(url("https://shop.other.example/notes.txt"));
        let mut headers = http::HeaderMap::new();
        headers.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("text/plain"),
        );
        headers.insert(
            http::header::CONTENT_RANGE,
            http::HeaderValue::from_str(range).expect("a header value"),
        );
        metadata.headers = Some(Serde(headers));
        metadata.status = net_traits::http_status::HttpStatus::new_raw(206, Vec::new());
        network
            .send(FetchResponseMsg::ProcessResponse(
                id,
                Ok(FetchMetadata::Filtered {
                    filtered: FilteredMetadata::Opaque,
                    unsafe_: metadata,
                }),
            ))
            .expect("the answer");
        network
            .send(FetchResponseMsg::ProcessResponseChunk(id, body.into()))
            .expect("the body");
        network
            .send(FetchResponseMsg::ProcessResponseEOF(
                id,
                Ok(()),
                net_traits::ResourceFetchTiming::new(net_traits::ResourceTimingType::Resource),
            ))
            .expect("the end");
        received.try_iter().collect::<Vec<FetchResponseMsg>>()
    };

    // The rest of the file from offset 33, which begins with `GIF89a` (and one with `ID3`).
    for body in [
        &b"GIF89aSECRET-NOTES-4711"[..],
        b"ID3\x03\0\0\0\0\0\0SECRET",
    ] {
        let all = answer("bytes 33-1499/1500", body);
        assert_eq!(all.len(), 2, "{all:?}");
        assert!(
            matches!(&all[0], FetchResponseMsg::ProcessResponse(_, Err(_))),
            "{all:?}"
        );
        assert!(
            !all.iter()
                .any(|message| matches!(message, FetchResponseMsg::ProcessResponseChunk(..))),
            "no body"
        );
        // The same bytes from the start of the file are what a page may have: the answer reaches
        // the process as an answer, and not as an error.
        let all = answer("bytes 0-1499/1500", body);
        assert!(
            matches!(&all[0], FetchResponseMsg::ProcessResponse(_, Ok(_))),
            "{all:?}"
        );
    }
}

/// Check 12, the other mode that the network answers whole: a request in mode `WebSocket` that is
/// not a WebSocket's (it has no WebSocket channel) is refused and answered with an error, with and
/// without `ForceCache`, which returns what the shared HTTP cache holds without asking the other
/// site.
#[test]
fn check_12_a_websocket_mode_request_that_is_not_a_websockets_is_refused() {
    let record = holding_one_site();
    for cache_mode in [
        net_traits::request::CacheMode::Default,
        net_traits::request::CacheMode::ForceCache,
    ] {
        let (sender, received) = mpsc::channel();
        let callback = GenericCallback::new(move |message| {
            if let Ok(message) = message {
                let _ = sender.send(message);
            }
        })
        .expect("a callback");
        let message = CoreResourceMsg::Fetch(
            RequestBuilder::new(
                Some(TEST_WEBVIEW_ID),
                UrlWithBlobClaim::for_url(url("https://shop.other.example/account.json"))
                    .expect("not a blob address"),
                Referrer::NoReferrer,
            )
            .origin(origin(&own()))
            .mode(RequestMode::WebSocket {
                protocols: Vec::new(),
                original_url: url("wss://shop.other.example/account.json"),
            })
            .cache_mode(cache_mode)
            .pipeline_id(Some(PAGE)),
            FetchChannels::ResponseMsg(callback),
        );
        let refused = resource::check(&record, &message).expect_err("not a WebSocket's request");
        assert!(refused.reason.contains("WebSocket"), "{}", refused.reason);
        assert!(resource::rule(&record, message).is_none());
        assert!(
            answered_with_an_error(&received),
            "{cache_mode:?}: it is answered with an error"
        );
    }
    // An address of a site that the process does not hold, on the prefetch channel too.
    let message = CoreResourceMsg::Fetch(
        RequestBuilder::new(
            Some(TEST_WEBVIEW_ID),
            UrlWithBlobClaim::for_url(url("https://shop.other.example/account.json"))
                .expect("not a blob address"),
            Referrer::NoReferrer,
        )
        .origin(origin(&own()))
        .mode(RequestMode::WebSocket {
            protocols: Vec::new(),
            original_url: url("wss://shop.other.example/account.json"),
        }),
        FetchChannels::Prefetch,
    );
    assert!(resource::check(&record, &message).is_err());
}

/// Check 6, what is not a content process's to send: `first_process_only` in `src/resource.rs`
/// and `src/storage.rs`.
#[test]
fn check_6_what_only_the_first_process_sends_is_refused_from_a_content_process() {
    let record = holding_one_site();
    let (list, _a) = channel().expect("a channel");
    let (session, _b) = channel().expect("a channel");
    let (entries, _c) = channel().expect("a channel");
    let (disk, _d) = channel().expect("a channel");
    let (sites, _e) = channel().expect("a channel");
    let (web_list, _f) = channel().expect("a channel");
    let (web_clear, _g) = channel().expect("a channel");
    let (web_exit, _h) = channel().expect("a channel");
    let (client_exit, _i) = channel().expect("a channel");
    for (name, message) in [
        ("ListCookies", CoreResourceMsg::ListCookies(list)),
        (
            "DeleteSessionCookies",
            CoreResourceMsg::DeleteSessionCookies(session),
        ),
        ("GetCacheEntries", CoreResourceMsg::GetCacheEntries(entries)),
        ("StoreCacheToDisk", CoreResourceMsg::StoreCacheToDisk(disk)),
        (
            "DeleteCookiesForSites",
            CoreResourceMsg::DeleteCookiesForSites(vec!["x".to_owned()], sites),
        ),
        (
            "DeleteCookie",
            CoreResourceMsg::DeleteCookie(own(), "a".to_owned()),
        ),
        ("DeleteCookies", CoreResourceMsg::DeleteCookies(None, None)),
        ("ClearCache", CoreResourceMsg::ClearCache(None)),
    ] {
        let refused = resource::check(&record, &message).expect_err(name);
        assert_eq!(refused.message, name);
        assert!(
            refused.reason.contains("only the first process"),
            "{}",
            refused.reason
        );
    }
    for (name, message) in [
        (
            "ListOrigins",
            WebStorageThreadMsg::ListOrigins(web_list, WebStorageType::Local),
        ),
        (
            "ClearDataForSites",
            WebStorageThreadMsg::ClearDataForSites(web_clear, WebStorageType::Local, Vec::new()),
        ),
        ("Exit", WebStorageThreadMsg::Exit(web_exit)),
    ] {
        let refused = storage::check_web_storage(&record, &message).expect_err(name);
        assert_eq!(refused.message, name);
    }
    assert!(
        storage::check_client_storage(&record, &ClientStorageThreadMessage::Exit(client_exit))
            .is_err()
    );
}

/// Check 6, `DeleteCookie`: `first_process_only` in `src/resource.rs`. The network deletes the
/// cookie of that name from the jar whatever it is, an `HttpOnly` one too, and the message has no
/// source to refuse it by. A content process that could send it for a site that it holds could
/// delete the site's `HttpOnly` session cookie and then set one of its own of the same name as a
/// script (`NonHTTP`), which is allowed. So the delete is refused, for its own site as for
/// another's, and through the channel it never reaches the network, while the set that a script
/// is entitled to does.
#[test]
fn check_6_a_content_process_cannot_delete_a_cookie_even_of_a_site_it_holds() {
    let record = holding_one_site();
    for of in [own(), other(), url("data:text/plain,hi")] {
        let refused = resource::check(
            &record,
            &CoreResourceMsg::DeleteCookie(of.clone(), "session".to_owned()),
        )
        .expect_err(&format!("DeleteCookie for {of}"));
        assert_eq!(refused.message, "DeleteCookie");
        assert!(
            refused.reason.contains("only the first process"),
            "{}",
            refused.reason
        );
    }

    let (core, core_port) = channel::<CoreResourceMsg>().expect("a channel");
    let worker = admit_worker(
        "test delete cookie".to_owned(),
        &origin(&own()),
        &ResourceThreads::new(core),
        false,
    );
    // As a shared worker's manager: it holds the page that connected (#2390).
    worker.record.hold_pipeline(PAGE, TEST_WEBVIEW_ID, &own());
    let patience = Duration::from_secs(60);
    worker
        .resource_threads
        .core_thread
        .send(CoreResourceMsg::DeleteCookie(own(), "session".to_owned()))
        .expect("the gate takes the message");
    // The same process's set of a cookie of that name, as a script does it, is passed on; the
    // delete before it was not, or it would have been received first.
    let (confirm, _confirmed) = channel().expect("a channel");
    worker
        .resource_threads
        .core_thread
        .send(CoreResourceMsg::SetCookieForUrl(
            own(),
            Serde(Cookie::new("session", "mine")),
            CookieSource::NonHTTP,
            Some(confirm),
        ))
        .expect("the gate takes the message");
    match core_port.try_recv_timeout(patience) {
        Ok(CoreResourceMsg::SetCookieForUrl(asked, cookie, source, _)) => {
            assert_eq!(asked, own());
            assert_eq!(cookie.0.name(), "session");
            assert_eq!(source, CookieSource::NonHTTP);
        },
        Ok(CoreResourceMsg::DeleteCookie(..)) => {
            panic!("a content process's delete of a cookie reached the network")
        },
        _ => panic!("the network was not asked to set the process's own cookie"),
    }
    assert_eq!(worker.record.refused(), 1);
}

/// Check 9, the mediator of a service worker's manager: `mediator_for_a_held_origin` in
/// `src/resource.rs`.
#[test]
fn check_9_a_mediator_for_an_origin_that_the_process_does_not_hold_is_refused() {
    let record = holding_one_site();
    let mediator = |of: &ServoUrl| {
        let (sender, _port) = channel().expect("a channel");
        CoreResourceMsg::NetworkMediator(sender, origin(of))
    };
    assert!(resource::check(&record, &mediator(&own())).is_ok());
    let refused = resource::check(&record, &mediator(&other()))
        .expect_err("a mediator for another site's origin");
    assert_eq!(refused.message, "NetworkMediator");
    assert!(
        refused.reason.contains("https://shop.other.example"),
        "{}",
        refused.reason
    );
}

/// The manager of a worker (a service worker's or a shared worker's) is a process of its own. It
/// is given channels of its own and a record that holds the site of its origin and no other
/// (`admit_worker`): the gate refuses it the cookies of another site, and passes on its own.
#[test]
fn a_worker_process_is_refused_the_cookies_and_storage_of_another_site() {
    let (core, core_port) = channel::<CoreResourceMsg>().expect("a channel");
    let worker = admit_worker(
        "test worker manager".to_owned(),
        &origin(&url("http://sw.own.example/")),
        &ResourceThreads::new(core),
        false,
    );
    // As a shared worker's manager: it holds the page that connected (#2390).
    worker
        .record
        .hold_pipeline(PAGE, TEST_WEBVIEW_ID, &url("http://sw.own.example/"));
    assert_eq!(worker.record.sites(), vec!["own.example".to_owned()]);

    // Another site's cookies, through the channel that the worker was given: refused and answered.
    let patience = Duration::from_secs(60);
    let (reply, answer) = channel().expect("a channel");
    worker
        .resource_threads
        .core_thread
        .send(CoreResourceMsg::GetCookieStringForUrl(
            other(),
            reply,
            CookieSource::NonHTTP,
        ))
        .expect("the gate takes the message");
    match answer.try_recv_timeout(patience) {
        Ok(answered) => assert_eq!(answered, None),
        Err(_) => panic!("the gate did not answer the refused request"),
    }
    assert_eq!(worker.record.refused(), 1);
    let refusals = worker.record.refusals();
    assert_eq!(refusals[0].message, "GetCookieStringForUrl");
    assert!(refusals[0].process.contains("test worker manager"));

    // The cookies of its own site go on to the network.
    let (reply, _answer) = channel().expect("a channel");
    worker
        .resource_threads
        .core_thread
        .send(CoreResourceMsg::GetCookieStringForUrl(
            own(),
            reply,
            CookieSource::NonHTTP,
        ))
        .expect("the gate takes the message");
    match core_port.try_recv_timeout(patience) {
        Ok(CoreResourceMsg::GetCookieStringForUrl(asked, ..)) => assert_eq!(asked, own()),
        _ => panic!("the network was not asked for the worker's own cookies"),
    }
    assert_eq!(worker.record.refused(), 1);

    // The same record refuses the storage of another origin.
    let (length, _port) = channel().expect("a channel");
    let storage_of = |of: &ServoUrl| {
        WebStorageThreadMsg::Length(
            length.clone(),
            WebStorageType::Local,
            TEST_WEBVIEW_ID,
            origin(of),
        )
    };
    assert!(storage::check_web_storage(&worker.record, &storage_of(&own())).is_ok());
    assert!(storage::check_web_storage(&worker.record, &storage_of(&other())).is_err());
}

/// Check 10, the origin of a shared worker: `worker_origin` in `src/admit.rs`. The constellation
/// asks it before it makes the channels and the record of a manager (`shared_worker_threads`), so a
/// request that is refused here admits nothing.
#[test]
fn check_10_a_shared_worker_of_an_origin_that_the_requester_does_not_hold_is_not_started() {
    let record = holding_one_site();
    assert!(!may_start_worker(&record, &origin(&other())));
    assert_eq!(record.refused(), 1);
    let refusals = record.refusals();
    assert_eq!(refusals[0].channel, "constellation");
    assert_eq!(refusals[0].message, "ConnectSharedWorker");
    assert!(
        refusals[0].reason.contains("https://shop.other.example"),
        "{}",
        refusals[0].reason
    );
    assert!(worker_origin(&record, &origin(&other())).is_err());

    // Its own site, on any host and port of it, goes on, and nothing is counted.
    assert!(may_start_worker(&record, &origin(&own())));
    assert!(may_start_worker(
        &record,
        &origin(&url("https://login.own.example:8443/"))
    ));
    assert_eq!(record.refused(), 1);

    // A page that was redirected to another site holds it, and may ask for its workers.
    record.hold_url(&url("https://shop.other.example/"));
    assert!(may_start_worker(&record, &origin(&other())));
}

/// Check 11, the document that asks: `document_that_asks` in `src/embedder.rs`, for a read of the
/// clipboard that names a page and for a request for a permission.
#[test]
fn check_11_a_document_of_another_site_cannot_ask_for_the_clipboard_or_a_permission() {
    let record = holding_one_site();
    // The page that the constellation put into the process, in the window that the messages
    // speak for: its documents are the ones that ask.
    let page = PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: servo_base::id::Index::new(1).expect("an index"),
    };
    record.hold_pipeline(page, TEST_WEBVIEW_ID, &own());
    // The user did something to the page (a click, and a paste), so that check 5 is not what
    // refuses. A read of the clipboard uses an act up, so it is given again before each read that
    // is let by.
    let act = || {
        record.note_input(
            page,
            UserInput {
                activation: true,
                paste: true,
                command: false,
                picture: false,
            },
        )
    };
    act();
    let source = |origin: &str| PermissionSource {
        origin: origin.to_owned(),
        is_frame: false,
        pipeline_id: page,
    };
    let read = |reader: ClipboardReader| {
        let (callback, receiver) = GenericCallback::new_blocking().expect("a callback");
        (
            EmbedderMsg::GetClipboardText(TEST_WEBVIEW_ID, reader, callback),
            receiver,
        )
    };
    let ask = |origin: &str| {
        let (callback, receiver) = GenericCallback::new_blocking().expect("a callback");
        (
            EmbedderMsg::RequestPermission(
                TEST_WEBVIEW_ID,
                PermissionFeature::Notifications,
                source(origin),
                callback,
            ),
            receiver,
        )
    };

    // The page's own site, as the web writes its origin, and a frame of it on another host and
    // port: allowed. An opaque origin names no site: allowed.
    for origin in [
        "http://www.own.example",
        "https://shop.own.example:8443",
        "null",
    ] {
        act();
        let (message, _r) = read(ClipboardReader::Page(source(origin)));
        assert!(embedder::check(&record, &message).is_ok(), "{origin}");
        let (message, _r) = ask(origin);
        assert!(embedder::check(&record, &message).is_ok(), "{origin}");
    }
    // The person reads, as a paste says (check 5): a process that has been given a paste may.
    act();
    let (message, _r) = read(ClipboardReader::Person);
    assert!(embedder::check(&record, &message).is_ok());

    // Another site's origin, and text that is not an origin as the web writes it: refused, with
    // the site that was named and the site that the process holds in the reason.
    for origin in [
        "https://shop.other.example",
        "https://other.example",
        "http://www.own.example@other.example",
        "http://www.own.example/path",
        "HTTP://WWW.OWN.EXAMPLE",
        "own.example",
        "",
        "file:///etc",
    ] {
        let (message, _r) = read(ClipboardReader::Page(source(origin)));
        let refused = embedder::check(&record, &message).expect_err(origin);
        assert_eq!(refused.message, "GetClipboardText", "{origin}");
        assert!(
            refused.reason.contains("own.example") && refused.reason.contains(origin),
            "{}",
            refused.reason
        );
        let (message, _r) = ask(origin);
        let refused = embedder::check(&record, &message).expect_err(origin);
        assert_eq!(refused.message, "RequestPermission", "{origin}");
    }

    // A refusal is logged and answered: the read gets an error that says the broker refused it,
    // and the request gets `NotNow`, so that the document remembers nothing.
    let (message, receiver) = read(ClipboardReader::Page(source("https://other.example")));
    assert!(embedder::rule(&record, message).is_none());
    let answer = receiver
        .try_recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("no answer"));
    assert!(answer.expect_err("an error").contains("broker"));
    let (message, receiver) = ask("https://other.example");
    assert!(embedder::rule(&record, message).is_none());
    assert_eq!(
        receiver
            .try_recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("no answer")),
        PermissionAnswer::NotNow
    );
    let refusals = record.refusals();
    assert_eq!(refusals.len(), 2);
    assert_eq!(refusals[0].channel, "embedder");
    assert_eq!(refusals[1].message, "RequestPermission");

    // With no user action, a page of the process's own site is still refused the clipboard
    // (check 5), and may still ask for a permission, which has no window of time.
    let idle = holding_one_site();
    idle.hold_pipeline(page, TEST_WEBVIEW_ID, &own());
    let (message, _r) = read(ClipboardReader::Page(source("http://www.own.example")));
    assert!(embedder::check(&idle, &message).is_err());
    let (message, _r) = ask("http://www.own.example");
    assert!(embedder::check(&idle, &message).is_ok());
}

/// What is not checked is passed on: the table lists it, and a test that it is not refused by
/// mistake keeps the checks from growing past what the table says. (The identifiers and the file
/// manager were here until #397: `tests/identifiers.rs` has them now, and the embedder's messages
/// since #398: `tests/embedder.rs`.) A message for a window that the process holds goes on.
#[test]
fn what_the_table_says_is_not_checked_is_passed_on() {
    let record = holding_one_site();
    record.hold_pipeline(
        PipelineId {
            namespace_id: PipelineNamespaceId(1),
            index: servo_base::id::Index::new(1).expect("an index"),
        },
        TEST_WEBVIEW_ID,
        &own(),
    );
    assert!(embedder::check(&record, &EmbedderMsg::Status(TEST_WEBVIEW_ID, None)).is_ok());
}
