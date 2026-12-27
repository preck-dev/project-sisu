// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which referrer a content process may give (issue #1601, check 67 of
//! `docs/design/process-broker.md`). The network sends it to the server and the content blocker
//! takes it for the page that asks. One that the page may not give is written over, and the
//! message goes on.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use embedder_traits::{EmbedderMsg, LinkLoad};
use http::header::LOCATION;
use http::{HeaderMap, HeaderValue, Method};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    Destination, RedirectMode, Referrer, RequestBuilder, RequestId, RequestMode,
};
use net_traits::response::ResponseInit;
use net_traits::{CoreResourceMsg, FetchChannels, FetchMetadata, FetchResponseMsg, Metadata};
use preck_broker::{ProcessRecord, UserInput, constellation, embedder, resource};
use servo_base::generic_channel::GenericCallback;
use servo_base::id::{TEST_BROWSING_CONTEXT_ID, TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_constellation_traits::{LoadData, ScriptToConstellationMessage as M};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;

const OWN: &str = "http://www.own.example/page.html";
/// A page of another site, which may run in another process.
const OTHER: &str = "http://www.other.example/page.html";

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

/// A process with one page, at `OWN`.
fn process() -> Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    record.hold_url(&url(OWN));
    record.hold_pipeline(TEST_PIPELINE_ID, TEST_WEBVIEW_ID, &url(OWN));
    record
}

fn load_with(referrer: &str) -> LoadData {
    let mut load = LoadData::new_for_no_page(url(OWN));
    load.referrer = Referrer::ReferrerUrl(url(referrer));
    load
}

fn request(mode: RequestMode, destination: Destination, referrer: &str) -> RequestBuilder {
    RequestBuilder::new(
        Some(TEST_WEBVIEW_ID),
        UrlWithBlobClaim::for_url(url(OWN)).expect("not a blob address"),
        Referrer::ReferrerUrl(url(referrer)),
    )
    .origin(url(OWN).origin())
    .mode(mode)
    .destination(destination)
    // A navigation's redirects are the first process's to follow.
    .redirect_mode(RedirectMode::Manual)
    .pipeline_id(Some(TEST_PIPELINE_ID))
}

fn callback() -> (
    GenericCallback<FetchResponseMsg>,
    mpsc::Receiver<FetchResponseMsg>,
) {
    let (sender, received) = mpsc::channel();
    let callback = GenericCallback::new(move |message| {
        if let Ok(message) = message {
            let _ = sender.send(message);
        }
    })
    .expect("a callback");
    (callback, received)
}

/// The referrer that the network is given with `builder`: `None` for "no referrer".
fn goes_with(record: &Arc<ProcessRecord>, mut builder: RequestBuilder) -> Option<String> {
    builder.id = RequestId::default();
    // A navigation is for an address that the constellation named.
    if builder.mode == RequestMode::Navigate {
        record.name_page(TEST_PIPELINE_ID, &url(OWN));
    }
    passed_on_with(
        record,
        CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback().0)),
    )
}

/// The referrer that the network is given with `message`: `None` for "no referrer".
fn passed_on_with(record: &Arc<ProcessRecord>, message: CoreResourceMsg) -> Option<String> {
    let Some(passed) = resource::rule(record, message) else {
        let reasons: Vec<_> = record
            .refusals()
            .into_iter()
            .map(|one| one.reason)
            .collect();
        panic!("refused: {reasons:?}");
    };
    match passed {
        CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..) => {
            builder.referrer.to_url().map(ServoUrl::to_string)
        },
        _ => panic!("a Fetch or a FetchRedirect"),
    }
}

/// The process follows the redirect from `from` to `OWN` that a navigation was answered with,
/// and names `referrer`.
fn redirect(from: &str, referrer: &str) -> CoreResourceMsg {
    let mut builder = request(RequestMode::Navigate, Destination::Document, referrer);
    builder.url = UrlWithBlobClaim::for_url(url(from)).expect("not a blob address");
    let answer = ResponseInit {
        url: url(from),
        headers: HeaderMap::from_iter([(LOCATION, HeaderValue::from_static(OWN))]),
        status_code: 302,
        referrer: None,
        location_url: Some(Ok(url(OWN))),
    };
    CoreResourceMsg::FetchRedirect(builder, answer, callback().0)
}

/// The network answers the request of the process for a script at `address`.
fn answer_a_script(record: &Arc<ProcessRecord>, mode: RequestMode, address: &str) {
    let builder = request(mode, Destination::Script, OWN);
    let id = builder.id;
    let (to_process, received) = callback();
    let message = CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(to_process));
    let Some(CoreResourceMsg::Fetch(_, FetchChannels::ResponseMsg(network))) =
        resource::rule(record, message)
    else {
        panic!("passed on");
    };
    network
        .send(FetchResponseMsg::ProcessResponse(
            id,
            Ok(FetchMetadata::Unfiltered(Metadata::default(url(address)))),
        ))
        .expect("sent");
    loop {
        let got = received
            .recv_timeout(Duration::from_secs(30))
            .expect("the answer");
        if matches!(got, FetchResponseMsg::ProcessResponse(..)) {
            return;
        }
    }
}

#[test]
fn check_67_a_request_keeps_a_referrer_of_its_own_and_no_other() {
    let record = process();
    for (mode, destination) in [
        (RequestMode::NoCors, Destination::Image),
        (RequestMode::CorsMode, Destination::None),
        (RequestMode::CorsMode, Destination::Script),
        (RequestMode::Navigate, Destination::Document),
    ] {
        let goes =
            |referrer: &str| goes_with(&record, request(mode.clone(), destination, referrer));
        for own in [
            OWN,
            "http://static.own.example/style.css",
            "about:blank",
            "data:,x",
        ] {
            assert_eq!(goes(own).as_deref(), Some(own), "{mode:?} {destination:?}");
        }
        for other in [
            OTHER,
            "file:///tmp/page.html",
            "blob:http://www.other.example/1",
        ] {
            assert_eq!(goes(other), None, "{other} {mode:?} {destination:?}");
        }
    }
    // Nothing is refused: an honest page with a `<base>` of another site is not one that broke
    // a rule.
    assert_eq!(record.refused(), 0);
}

#[test]
fn check_67_a_file_page_names_a_file() {
    let record = process();
    let file = "file:///tmp/page.html";
    let image = || request(RequestMode::NoCors, Destination::Image, file);
    assert_eq!(goes_with(&record, image()), None);
    record.hold_url(&url(file));
    assert_eq!(goes_with(&record, image()).as_deref(), Some(file));
}

#[test]
fn check_67_a_navigation_keeps_the_referrer_that_the_constellation_sent() {
    // The page that made the load runs in another process: the load brought its address.
    for sent_for_an_iframe in [false, true] {
        let record = process();
        let load = load_with(OTHER);
        if sent_for_an_iframe {
            assert!(record.carry_body(TEST_PIPELINE_ID, TEST_BROWSING_CONTEXT_ID, &load));
        } else {
            record.name_navigation(TEST_PIPELINE_ID, &load);
        }
        let navigation = request(RequestMode::Navigate, Destination::Document, OTHER);
        assert_eq!(goes_with(&record, navigation).as_deref(), Some(OTHER));
        // For the load, and not for what the new page asks for.
        for (mode, destination) in [
            (RequestMode::NoCors, Destination::Image),
            (RequestMode::CorsMode, Destination::Script),
        ] {
            assert_eq!(goes_with(&record, request(mode, destination, OTHER)), None);
        }
    }
}

#[test]
fn check_67_a_redirect_keeps_the_referrer_that_the_constellation_sent_and_no_other() {
    // A redirect to another site: the constellation puts the page into this process with its
    // load, to follow it.
    let record = process();
    let from = "http://www.third.example/redirect.html";
    record.name_redirect(TEST_PIPELINE_ID, &load_with(OTHER), &url(from), &url(OWN));
    assert_eq!(
        passed_on_with(&record, redirect(from, OTHER)).as_deref(),
        Some(OTHER)
    );
    assert_eq!(record.refused(), 0);

    // A redirect within the site, which the process follows with a referrer of a third one.
    let record = process();
    let from = "http://www.own.example/redirect.html";
    record.hold_answer(TEST_PIPELINE_ID, &url(from), Some(&url(OWN)));
    let third = "http://www.third.example/page.html";
    assert_eq!(passed_on_with(&record, redirect(from, third)), None);
    assert_eq!(record.refused(), 0);
}

#[test]
fn check_67_a_module_that_a_script_of_another_site_imports_keeps_it_as_referrer() {
    let script = "http://cdn.other.example/module.js";
    // A module script, and a classic one, whose `import()` also names it.
    for mode in [RequestMode::CorsMode, RequestMode::NoCors] {
        let record = process();
        let import = |mode: RequestMode, destination| request(mode, destination, script);
        let cors = RequestMode::CorsMode;
        assert_eq!(
            goes_with(&record, import(cors.clone(), Destination::Script)),
            None
        );
        answer_a_script(&record, mode, script);
        for destination in [
            Destination::Script,
            Destination::Worker,
            Destination::Json,
            Destination::Style,
            Destination::Text,
        ] {
            assert_eq!(
                goes_with(&record, import(cors.clone(), destination)).as_deref(),
                Some(script),
                "{destination:?}"
            );
        }
        // Nothing but the import of a module.
        let post = import(cors.clone(), Destination::Script).method(Method::POST);
        for other in [
            post,
            import(cors.clone(), Destination::None),
            import(cors.clone(), Destination::Image),
            import(RequestMode::NoCors, Destination::Script),
            import(RequestMode::Navigate, Destination::Document),
        ] {
            assert_eq!(goes_with(&record, other), None);
        }
    }
}

#[test]
fn check_67_a_load_takes_its_referrer_along_only_if_the_sender_may_give_it() {
    let record = process();
    let sent_on = |referrer: &str| {
        let message = M::LoadUrl(load_with(referrer), Default::default(), Default::default());
        let said = (TEST_WEBVIEW_ID, TEST_PIPELINE_ID, message);
        match constellation::rule(&record, said).expect("passed on").2 {
            M::LoadUrl(load, ..) => load.referrer.to_url().map(ServoUrl::to_string),
            _ => panic!("a LoadUrl"),
        }
    };
    assert_eq!(sent_on(OWN).as_deref(), Some(OWN));
    assert_eq!(sent_on(OTHER), None);
    // A load that the constellation sent for an iframe comes back as it went.
    assert!(record.carry_body(
        TEST_PIPELINE_ID,
        TEST_BROWSING_CONTEXT_ID,
        &load_with(OTHER)
    ));
    assert_eq!(sent_on(OTHER).as_deref(), Some(OTHER));
    assert_eq!(record.refused(), 0);
}

#[test]
fn check_67_a_link_for_a_new_tab_takes_its_referrer_along_only_if_the_sender_may_give_it() {
    let record = process();
    let sent_on = |referrer: &str| {
        record.note_input(
            TEST_PIPELINE_ID,
            UserInput {
                activation: true,
                ..Default::default()
            },
        );
        let link = EmbedderMsg::MiddleClickedLink(
            TEST_WEBVIEW_ID,
            TEST_PIPELINE_ID,
            url(OWN).into_url(),
            url(OWN).into_url(),
            LinkLoad {
                referrer: Some(url(referrer)),
                ..Default::default()
            },
        );
        match embedder::rule(&record, link).expect("passed on") {
            EmbedderMsg::MiddleClickedLink(.., load) => load.referrer.map(|url| url.to_string()),
            _ => panic!("a MiddleClickedLink"),
        }
    };
    assert_eq!(sent_on(OWN).as_deref(), Some(OWN));
    assert_eq!(sent_on(OTHER), None);
}
