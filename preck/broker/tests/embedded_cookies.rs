// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A process that shows a site only in frames of another site gets none of its cookies (issue
//! #2390), whatever it says: `cookies_of` and `say_what_the_first_process_knows` in
//! `src/resource.rs`. A binary of its own: it says that every page is noted, for the whole
//! program.

use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{CredentialsMode, Referrer, RequestBuilder, RequestMode};
use net_traits::third_party::{self, Above};
use net_traits::{CookieSource, CoreResourceMsg, FetchChannels, FetchResponseMsg};
use preck_broker::{ProcessRecord, resource};
use servo_base::generic_channel::{self, GenericCallback};
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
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
    third_party::note_page(page(1), top);
    assert!(!may_read(&record, &own));
    assert_eq!(
        passed_without_a_page(&record, tab, &own),
        CredentialsMode::Omit
    );

    // A page of the site in a tab of its own.
    record.hold_pipeline(page(2), tab, &own);
    third_party::note_page(page(2), Above::Nothing);
    assert!(may_read(&record, &own));
    assert_eq!(
        passed_without_a_page(&record, tab, &own),
        CredentialsMode::Include
    );
}
