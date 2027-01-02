// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A process that shows a site only in frames of another site gets none of its cookies (issue
//! #2390), whatever it says: `cookies_of` and `say_what_the_first_process_knows` in
//! `src/resource.rs`. A binary of its own: it says that every page is noted, for the whole
//! program.

use std::time::Duration;

use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::filemanager_thread::FileManagerThreadMsg;
use net_traits::pub_domains::Site;
use net_traits::request::{CredentialsMode, Referrer, RequestBuilder, RequestMode};
use net_traits::third_party::{self, Above};
use net_traits::{CookieSource, CoreResourceMsg, FetchChannels, FetchResponseMsg, ResourceThreads};
use preck_broker::{MOST_REFUSALS_IN_WINDOW, ProcessRecord, resource, storage};
use servo_base::generic_channel::{self, GenericCallback};
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
use servo_config::prefs;
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use storage_traits::client_storage::StorageKey;
use storage_traits::indexeddb::{IndexedDBThreadMsg, SyncOperation};
use storage_traits::webstorage_thread::{WebStorageThreadMsg, WebStorageType};
use webrender_api::IdNamespace;

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

fn page(index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: Index::new(index).expect("an index"),
    }
}

fn may_read(record: &ProcessRecord, of: &ServoUrl) -> bool {
    let (reply, _answer) = generic_channel::channel().expect("a channel");
    let message = CoreResourceMsg::GetCookieStringForUrl(of.clone(), reply, CookieSource::NonHTTP);
    resource::check(record, &message).is_ok()
}

/// The credentials mode that a request without a page is passed on with.
fn passed_without_a_page(
    record: &std::sync::Arc<ProcessRecord>,
    tab: WebViewId,
    of: &ServoUrl,
) -> CredentialsMode {
    let builder = RequestBuilder::new(
        Some(tab),
        UrlWithBlobClaim::for_url(of.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(of.origin())
    .mode(RequestMode::NoCors)
    .credentials_mode(CredentialsMode::Include);
    let callback = GenericCallback::<FetchResponseMsg>::new(|_| {}).expect("a callback");
    match resource::rule(
        record,
        CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)),
    ) {
        Some(CoreResourceMsg::Fetch(builder, _)) => builder.credentials_mode,
        _ => panic!("the request is not passed on"),
    }
}

#[test]
fn check_2390_cookies_only_for_a_process_with_a_page_that_is_not_embedded() {
    third_party::every_page_is_noted();
    PipelineNamespace::install(PipelineNamespaceId(9));
    let tab = WebViewId::new(PainterId::from(IdNamespace(3)));
    let own = url("http://www.own.example/page.html");
    let top = Above::Nothing.with(&url("http://top.example/").origin());

    let record = ProcessRecord::quiet("test");
    record.hold_url(&own);
    record.hold_pipeline(page(1), tab, &own);
    third_party::note_page(page(1), top, false);
    assert!(!may_read(&record, &own));
    assert_eq!(
        passed_without_a_page(&record, tab, &own),
        CredentialsMode::Omit
    );

    // A page of the site in a tab of its own.
    record.hold_pipeline(page(2), tab, &own);
    third_party::note_page(page(2), Above::Nothing, false);
    assert!(may_read(&record, &own));
    assert_eq!(
        passed_without_a_page(&record, tab, &own),
        CredentialsMode::Include
    );
}

#[test]
fn check_2390_a_page_is_judged_by_its_own_site() {
    third_party::every_page_is_noted();
    PipelineNamespace::install(PipelineNamespaceId(8));
    let tab = WebViewId::new(PainterId::from(IdNamespace(3)));
    let top = url("http://top.example/");
    let own = url("http://www.own.example/page.html");

    let record = ProcessRecord::quiet("test");
    record.hold_url(&top);
    record.hold_url(&own);
    record.hold_pipeline(page(11), tab, &top);
    third_party::note_page(page(11), Above::Nothing, false);
    record.hold_pipeline(page(12), tab, &own);
    third_party::note_page(page(12), Above::Nothing.with(&top.origin()), false);

    assert!(may_read(&record, &top));
    assert!(!may_read(&record, &own));
    assert_eq!(
        passed_without_a_page(&record, tab, &own),
        CredentialsMode::Omit
    );
}

#[test]
fn check_2390_a_private_process_is_refused_where_an_exception_holds() {
    third_party::every_page_is_noted();
    PipelineNamespace::install(PipelineNamespaceId(6));
    let tab = WebViewId::new(PainterId::from(IdNamespace(3)));
    let own = url("http://www.own.example/page.html");
    // A site of this test alone: the others of this program expect no exception.
    let top = Above::Nothing.with(&url("http://excepted.example/").origin());
    let mut preferences = prefs::get().clone();
    preferences.network_cookies_third_party_allowed_sites = vec!["excepted.example".into()];
    prefs::set(preferences);
    third_party::note_page(page(41), top, false);

    let ordinary = ProcessRecord::quiet("test");
    let private = ProcessRecord::quiet("test");
    private.set_private_session();
    for record in [&ordinary, &private] {
        record.hold_url(&own);
        record.hold_pipeline(page(41), tab, &own);
    }
    assert!(may_read(&ordinary, &own));
    assert!(!may_read(&private, &own));

    // As a worker manager's process is admitted, for either session.
    for is_private in [false, true] {
        let (network, _requests) = generic_channel::channel().expect("a channel");
        let admitted = preck_broker::admit_worker(
            "test".to_owned(),
            &own.origin(),
            &ResourceThreads::new(network),
            is_private,
        );
        admitted.record.hold_pipeline(page(41), tab, &own);
        assert_eq!(may_read(&admitted.record, &own), !is_private);
    }
}

/// The credentials mode that a request for `of` that names `named` is passed on with.
fn passed_for_a_page(
    record: &std::sync::Arc<ProcessRecord>,
    named: PipelineId,
    of: &ServoUrl,
) -> CredentialsMode {
    // No tab: the manager is given no page, so a request of it that named one is refused.
    let mut builder = RequestBuilder::new(
        None,
        UrlWithBlobClaim::for_url(of.clone()).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(of.origin())
    .mode(RequestMode::NoCors)
    .credentials_mode(CredentialsMode::Include);
    builder.pipeline_id = Some(named);
    let callback = GenericCallback::<FetchResponseMsg>::new(|_| {}).expect("a callback");
    match resource::rule(
        record,
        CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)),
    ) {
        Some(CoreResourceMsg::Fetch(builder, _)) => builder.credentials_mode,
        _ => panic!("the request is not passed on"),
    }
}

#[test]
fn check_2390_a_workers_manager_has_the_cookies_of_the_registering_page_only() {
    third_party::every_page_is_noted();
    PipelineNamespace::install(PipelineNamespaceId(7));
    let own = url("http://www.sw.example/worker.js");
    third_party::note_page(page(21), Above::Nothing, false);

    // A record without numbers of its own, as a service worker's manager has.
    let record = ProcessRecord::quiet("test");
    record.hold_url(&own);
    record.serves_service_workers_of(&own.origin());
    assert_eq!(
        passed_for_a_page(&record, page(21), &own),
        CredentialsMode::Omit
    );
    third_party::note_worker_registration(&own.origin(), false, &own, &own, page(21));
    assert_eq!(
        passed_for_a_page(&record, page(21), &own),
        CredentialsMode::Include
    );
}

fn may_read_storage(record: &ProcessRecord, tab: WebViewId, of: &ServoUrl) -> bool {
    let (reply, _answer) = generic_channel::channel().expect("a channel");
    let message = WebStorageThreadMsg::Length(reply, WebStorageType::Local, tab, of.origin());
    storage::check_web_storage(record, &message).is_ok()
}

#[test]
fn check_2390_no_storage_for_a_process_that_shows_a_site_only_embedded() {
    third_party::every_page_is_noted();
    PipelineNamespace::install(PipelineNamespaceId(6));
    let tab = WebViewId::new(PainterId::from(IdNamespace(3)));
    let own = url("http://www.store.example/page.html");
    let top = Above::Nothing.with(&url("http://top.example/").origin());

    // A worker's process that shows no page of the site is not refused.
    let record = ProcessRecord::quiet("test");
    record.hold_url(&own);
    assert!(may_read_storage(&record, tab, &own));

    record.hold_pipeline(page(31), tab, &own);
    third_party::note_page(page(31), top, false);
    assert!(!may_read_storage(&record, tab, &own));

    record.hold_pipeline(page(32), tab, &own);
    third_party::note_page(page(32), Above::Nothing, false);
    assert!(may_read_storage(&record, tab, &own));
}

fn may_read_blob(record: &ProcessRecord, named: Option<PipelineId>, of: &ServoUrl) -> bool {
    let address = url(&format!(
        "blob:{}{}",
        of.origin().ascii_serialization() + "/",
        uuid()
    ));
    let mut builder = RequestBuilder::new(
        None,
        UrlWithBlobClaim::from_url_without_having_claimed_blob(address),
        Referrer::NoReferrer,
    )
    .origin(of.origin())
    .mode(RequestMode::SameOrigin);
    builder.pipeline_id = named;
    let callback = GenericCallback::<FetchResponseMsg>::new(|_| {}).expect("a callback");
    resource::check(
        record,
        &CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback)),
    )
    .is_ok()
}

fn uuid() -> &'static str {
    "c6a53dbb-3f3e-4a5e-9d55-1f3f6d3b2d7a"
}

fn may_make_blob_url(record: &ProcessRecord, of: &ServoUrl, below: Option<&ServoUrl>) -> bool {
    let (reply, _answer) = generic_channel::channel().expect("a channel");
    let partition = below.map(|top| Site::from_origin(&top.origin()));
    let message = CoreResourceMsg::ToFileManager(FileManagerThreadMsg::ActivateBlobURL(
        uuid().parse().expect("a number"),
        reply,
        of.origin(),
        partition,
    ));
    resource::check(record, &message).is_ok()
}

fn may_revoke_blob_url(record: &ProcessRecord, of: &ServoUrl, below: Option<&ServoUrl>) -> bool {
    let (reply, _answer) = generic_channel::channel().expect("a channel");
    let partition = below.map(|top| Site::from_origin(&top.origin()));
    let message = CoreResourceMsg::ToFileManager(FileManagerThreadMsg::RevokeBlobURL(
        uuid().parse().expect("a number"),
        of.origin(),
        reply,
        partition,
    ));
    resource::check(record, &message).is_ok()
}

#[test]
fn check_2390_a_blob_url_is_of_the_site_that_a_page_of_the_process_is_below() {
    third_party::every_page_is_noted();
    PipelineNamespace::install(PipelineNamespaceId(5));
    let tab = WebViewId::new(PainterId::from(IdNamespace(3)));
    let own = url("http://www.blob.example/page.html");
    let top = url("http://top.example/");
    let other = url("http://other.example/");

    let record = ProcessRecord::quiet("test");
    record.hold_url(&own);
    record.hold_pipeline(page(51), tab, &own);
    third_party::note_page(page(51), Above::Nothing.with(&top.origin()), false);

    // Which sites have pages that made or hold a URL is the first process's own question.
    let (reply, _answer) = generic_channel::channel().expect("a channel");
    let asks = CoreResourceMsg::ToFileManager(FileManagerThreadMsg::PartitionsOfBlob(
        uuid().parse().expect("a number"),
        own.origin(),
        reply,
    ));
    assert!(resource::check(&record, &asks).is_err());

    assert!(may_make_blob_url(&record, &own, Some(&top)));
    assert!(!may_make_blob_url(&record, &own, Some(&other)));
    assert!(!may_make_blob_url(&record, &own, None));
    assert!(may_revoke_blob_url(&record, &own, Some(&top)));
    assert!(!may_revoke_blob_url(&record, &own, Some(&other)));
    assert!(!may_revoke_blob_url(&record, &own, None));
    assert!(may_read_blob(&record, Some(page(51)), &own));
    assert!(!may_read_blob(&record, None, &own));
    // A tab's page of another process, and an embedded one.
    third_party::note_page(page(52), Above::Nothing, false);
    third_party::note_page(page(53), Above::Nothing.with(&other.origin()), false);
    assert!(!may_read_blob(&record, Some(page(52)), &own));
    assert!(!may_read_blob(&record, Some(page(53)), &own));

    // With a page of the site in a tab, its own URLs are the process's too.
    record.hold_pipeline(page(54), tab, &own);
    third_party::note_page(page(54), Above::Nothing, false);
    assert!(may_make_blob_url(&record, &own, None));
    assert!(may_revoke_blob_url(&record, &own, None));
    assert!(may_read_blob(&record, None, &own));
}

fn get_item(of: &ServoUrl, tab: WebViewId) -> WebStorageThreadMsg {
    let (reply, _answer) = generic_channel::channel().expect("a channel");
    WebStorageThreadMsg::GetItem(reply, WebStorageType::Local, tab, of.origin(), "key".into())
}

fn databases(of: &ServoUrl) -> IndexedDBThreadMsg {
    let callback =
        profile_traits::generic_callback::GenericCallback::new(|_| {}).expect("a callback");
    let storage_key = StorageKey::new(of.origin()).expect("a storage key");
    IndexedDBThreadMsg::Sync(SyncOperation::GetDatabases(callback, storage_key))
}

#[test]
fn check_2390_refused_storage_of_an_embedded_site_does_not_end_the_process() {
    third_party::every_page_is_noted();
    PipelineNamespace::install(PipelineNamespaceId(8));
    let tab = WebViewId::new(PainterId::from(IdNamespace(3)));
    let own = url("http://www.kept.example/page.html");
    let not_held = url("http://www.not-held.example/page.html");
    let top = Above::Nothing.with(&url("http://top.example/").origin());
    third_party::note_page(page(51), top, false);
    let process = || {
        let record = ProcessRecord::quiet("test");
        record.hold_url(&own);
        record.hold_pipeline(page(51), tab, &own);
        record
    };
    let ended = |record: &ProcessRecord| record.why_to_end(Duration::from_secs(60)).is_some();

    // An honest page asks until its next load, after an exception was removed.
    let record = process();
    for _ in 0..=MOST_REFUSALS_IN_WINDOW {
        assert!(storage::web_storage_rule(&record, get_item(&own, tab)).is_none());
        assert!(storage::indexed_db_rule(&record, databases(&own)).is_none());
    }
    assert_eq!(record.refused(), 2 * (MOST_REFUSALS_IN_WINDOW + 1));
    assert!(!ended(&record));

    // No page asks for a site that its process does not hold.
    let record = process();
    for _ in 0..MOST_REFUSALS_IN_WINDOW {
        assert!(storage::web_storage_rule(&record, get_item(&not_held, tab)).is_none());
    }
    assert!(ended(&record));
    let record = process();
    for _ in 0..MOST_REFUSALS_IN_WINDOW {
        assert!(storage::indexed_db_rule(&record, databases(&not_held)).is_none());
    }
    assert!(ended(&record));
}
