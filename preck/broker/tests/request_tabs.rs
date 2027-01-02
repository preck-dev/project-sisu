// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tab that a request is for (issue #717, check 42, F47 of
//! `docs/design/process-broker.md`): `tab_of_the_process` and `for_a_tab_of_the_process` in
//! `src/resource.rs`, and `ProcessRecord::webview_for_a_request`.
//!
//! The network tells the window of a request for the tab that the request names, and asks that tab
//! for a password. The process writes the name. The tests say which tab a process may name, for
//! every way to send a request, and that what an honest page, frame or worker sends goes on.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    InsecureRequestsPolicy, Origin, RedirectMode, Referrer, RequestBuilder, RequestClient,
    RequestMode,
};
use net_traits::response::ResponseInit;
use net_traits::{CoreResourceMsg, FetchChannels, FetchResponseMsg};
use preck_broker::{ProcessRecord, RELEASED_GRACE, resource};
use servo_base::Epoch;
use servo_base::generic_channel::{GenericCallback, lazy_callback};
use servo_base::id::{
    Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId, WebViewId,
};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::IdNamespace;

const OWN: &str = "http://www.own.example/page.html";
const NEXT: &str = "http://www.own.example/next.html";

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

fn page(index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(1),
        index: Index::new(index).expect("an index"),
    }
}

/// `N` tabs of one window. (The namespace of ids is one for each thread, and each test runs on a
/// thread of its own, so a test calls this once.)
fn tabs<const N: usize>() -> [WebViewId; N] {
    PipelineNamespace::install(PipelineNamespaceId(9));
    std::array::from_fn(|_| WebViewId::new(PainterId::from(IdNamespace(3))))
}

/// The process of one page of `OWN`, `page(1)`, in `tab`.
fn process_with_a_page_in(tab: WebViewId) -> Arc<ProcessRecord> {
    let record = ProcessRecord::quiet("test");
    record.hold_url(&url(OWN));
    record.hold_pipeline(page(1), tab, &url(OWN));
    record
}

/// The page left the process longer ago than the process may go on naming it.
fn leave(record: &ProcessRecord, page: PipelineId) {
    record.release_pipeline_at(
        page,
        Instant::now() - RELEASED_GRACE - Duration::from_secs(1),
    );
}

fn request(tab: Option<WebViewId>, page: Option<PipelineId>, mode: RequestMode) -> RequestBuilder {
    let is_navigation = mode == RequestMode::Navigate;
    let builder = RequestBuilder::new(
        tab,
        UrlWithBlobClaim::for_url(url(OWN)).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(url(OWN).origin())
    .mode(mode)
    .pipeline_id(page)
    .redirect_mode(RedirectMode::Manual);
    if is_navigation {
        // What a navigation's client says of its page, each test of it sets itself.
        return builder;
    }
    // A page's other requests have a client, and one with none goes on for no tab (check 45).
    builder.client(RequestClient {
        preloaded_resources: Default::default(),
        policy_container: Default::default(),
        origin: Origin::Origin(url(OWN).origin()),
        is_nested_browsing_context: false,
        insecure_requests_policy: InsecureRequestsPolicy::DoNotUpgrade,
        upgrade_insecure_navigations_set: Default::default(),
        has_trustworthy_ancestor_origin: false,
        network_partition_key: None,
        top_level_url: None,
    })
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

fn fetch(builder: RequestBuilder) -> CoreResourceMsg {
    CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback().0))
}

fn websocket(tab: Option<WebViewId>) -> CoreResourceMsg {
    let mode = RequestMode::WebSocket {
        protocols: Vec::new(),
        original_url: url("ws://www.own.example/socket"),
    };
    let (_actions, action_receiver) = lazy_callback();
    CoreResourceMsg::Fetch(
        request(tab, Some(page(1)), mode),
        FetchChannels::WebSocket {
            event_sender: profile_traits::generic_callback::GenericCallback::new(|_| {})
                .expect("a callback"),
            action_receiver,
        },
    )
}

/// The redirect from `OWN` to `NEXT`, followed for `page` in `tab`.
fn redirect(tab: Option<WebViewId>, page: PipelineId) -> CoreResourceMsg {
    CoreResourceMsg::FetchRedirect(
        request(tab, Some(page), RequestMode::Navigate),
        ResponseInit {
            url: url(OWN),
            headers: http::HeaderMap::from_iter([(
                http::header::LOCATION,
                http::HeaderValue::from_str(url(NEXT).as_str()).expect("a header"),
            )]),
            status_code: 302,
            referrer: None,
            location_url: Some(Ok(url(NEXT))),
        },
        callback().0,
    )
}

/// The tab that a request is passed on for, or why it is refused.
fn passed_for(
    record: &Arc<ProcessRecord>,
    message: CoreResourceMsg,
) -> Result<Option<WebViewId>, String> {
    match resource::rule(record, message) {
        Some(CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..)) => {
            Ok(builder.target_webview_id)
        },
        Some(other) => panic!("not a request: {other:?}"),
        None => Err(record.refusals().last().expect("a refusal").reason.clone()),
    }
}

/// Every way to send a request that is no navigation, for `tab`.
fn requests_for(tab: Option<WebViewId>) -> Vec<(&'static str, CoreResourceMsg)> {
    let of = |mode| request(tab, Some(page(1)), mode);
    vec![
        ("no-cors", fetch(of(RequestMode::NoCors))),
        ("cors", fetch(of(RequestMode::CorsMode))),
        ("same-origin", fetch(of(RequestMode::SameOrigin))),
        (
            "a request that names no page",
            fetch(request(tab, None, RequestMode::NoCors)),
        ),
        (
            "a prefetch",
            CoreResourceMsg::Fetch(of(RequestMode::NoCors), FetchChannels::Prefetch),
        ),
        ("a WebSocket", websocket(tab)),
    ]
}

/// A page and its dedicated workers name the tab that the page is in: a dedicated worker is a
/// thread of the page's process and names the page's tab and number.
#[test]
fn check_42_a_request_for_a_tab_that_the_process_never_held_is_refused() {
    let [own, foreign] = tabs();
    let record = process_with_a_page_in(own);
    for (name, message) in requests_for(Some(own)) {
        assert_eq!(passed_for(&record, message), Ok(Some(own)), "{name}");
    }
    assert_eq!(record.refused(), 0);
    let mut refused = 0;
    for (name, message) in requests_for(Some(foreign)) {
        let reason = passed_for(&record, message).expect_err(name);
        assert!(reason.contains("of which it never held a page"), "{reason}");
        refused += 1;
        assert_eq!(record.refused(), refused, "{name}");
    }

    // The page that asked is told.
    let (callback, received) = callback();
    let message = CoreResourceMsg::Fetch(
        request(Some(foreign), Some(page(1)), RequestMode::NoCors),
        FetchChannels::ResponseMsg(callback),
    );
    assert!(resource::rule(&record, message).is_none());
    let answer = received.recv_timeout(Duration::from_secs(10));
    assert!(
        matches!(answer, Ok(FetchResponseMsg::ProcessResponse(_, Err(_)))),
        "{answer:?}"
    );
}

/// The page that a request is passed on with, or `None` if it is refused.
fn passed_page(
    record: &Arc<ProcessRecord>,
    message: CoreResourceMsg,
) -> Option<Option<PipelineId>> {
    resource::rule(record, message).map(|message| match message {
        CoreResourceMsg::Fetch(builder, _) => builder.pipeline_id,
        other => panic!("not a fetch: {other:?}"),
    })
}

/// The window counts what it stops for the page that a request names (#1306), also a page that it
/// has not been told of yet: a process names no other process's.
#[test]
fn a_request_that_is_no_navigation_names_no_page_of_another_process() {
    let [tab] = tabs();
    let record = process_with_a_page_in(tab);
    record.set_own_namespace(PipelineNamespaceId(5));
    // The next page of the tab, in another process.
    let other = ProcessRecord::quiet("other");
    other.hold_url(&url(OWN));
    other.hold_pipeline(page(2), tab, &url(OWN));
    let made = PipelineId {
        namespace_id: PipelineNamespaceId(5),
        ..page(1)
    };
    let no_cors = |named| request(Some(tab), Some(named), RequestMode::NoCors);

    assert_eq!(
        passed_page(&record, fetch(no_cors(page(1)))),
        Some(Some(page(1)))
    );
    assert_eq!(passed_page(&record, fetch(no_cors(made))), Some(Some(made)));
    assert_eq!(record.refused(), 0);
    assert_eq!(passed_page(&record, fetch(no_cors(page(2)))), None);
    let mut keep_alive = no_cors(page(2));
    keep_alive.keep_alive = true;
    assert_eq!(passed_page(&record, fetch(keep_alive)), None);
    assert_eq!(record.refused(), 2);
}

/// What a request without a tab may do: it goes on as it is, for no tab. The engine asks for the
/// script of a service worker so.
#[test]
fn check_42_a_request_without_a_tab_goes_on_without_one() {
    let [own] = tabs();
    let record = process_with_a_page_in(own);
    for (name, message) in requests_for(None) {
        assert_eq!(passed_for(&record, message), Ok(None), "{name}");
    }
    assert_eq!(record.refused(), 0);
}

/// A navigation is the request that a password is asked for, so it is for the tab of its own page:
/// not for no tab, not for another process's tab, and not for another tab of the same process.
#[test]
fn check_42_a_navigation_is_for_the_tab_of_its_page() {
    let [own, second, foreign] = tabs();
    let navigation = |tab| fetch(request(tab, Some(page(1)), RequestMode::Navigate));
    let followed = |tab| redirect(tab, page(1));
    type Navigation<'a> = &'a dyn Fn(Option<WebViewId>) -> CoreResourceMsg;
    let ways: [(&str, Navigation); 2] = [("Fetch", &navigation), ("FetchRedirect", &followed)];
    for (name, message) in ways {
        let record = process_with_a_page_in(own);
        record.hold_pipeline(page(2), second, &url(OWN));
        record.name_page(page(1), &url(OWN));
        record.hold_answer(page(1), &url(OWN), Some(&url(NEXT)));
        for tab in [None, Some(second), Some(foreign)] {
            let reason = passed_for(&record, message(tab)).expect_err(name);
            assert!(
                reason.contains("not a page of its own in that tab"),
                "{name}: {reason}"
            );
        }
        // The refusals used nothing up: the page's own navigation goes on.
        assert_eq!(
            passed_for(&record, message(Some(own))),
            Ok(Some(own)),
            "{name}"
        );
    }
}

/// A frame of another site is a page of its own process, in the tab of the page that framed it.
#[test]
fn check_42_a_frame_of_another_site_asks_for_the_tab_that_it_is_in() {
    let [framed_in, elsewhere] = tabs();
    let record = ProcessRecord::quiet("frame");
    record.hold_url(&url(OWN));
    record.hold_pipeline_as(page(1), framed_in, &url(OWN), true, true);
    record.name_page(page(1), &url(OWN));
    let navigation = |tab| fetch(request(Some(tab), Some(page(1)), RequestMode::Navigate));
    assert!(passed_for(&record, navigation(elsewhere)).is_err());
    assert_eq!(
        passed_for(&record, navigation(framed_in)),
        Ok(Some(framed_in))
    );
    for (name, message) in requests_for(Some(framed_in)) {
        assert_eq!(passed_for(&record, message), Ok(Some(framed_in)), "{name}");
    }
    for (name, message) in requests_for(Some(elsewhere)) {
        assert!(passed_for(&record, message).is_err(), "{name}");
    }
}

/// The process hears a little later that a page was closed, and names its tab until then. (Its
/// navigations are another matter: `..._of_a_page_that_was_just_closed_goes_on_for_no_tab`.)
#[test]
fn check_42_a_tab_that_was_just_closed_is_still_named() {
    let [closed, open] = tabs();
    let record = process_with_a_page_in(closed);
    record.hold_pipeline(page(2), open, &url(OWN));
    record.release_pipeline(page(1));
    for (name, message) in requests_for(Some(closed)) {
        assert_eq!(passed_for(&record, message), Ok(Some(closed)), "{name}");
    }
}

/// A tab that the process left long ago may show another site by now. A request that names it goes
/// on, for a tab that the process holds or for none; a navigation of the page that left does not.
#[test]
fn check_42_a_request_for_a_tab_that_the_process_left_goes_on_for_one_that_it_holds() {
    let [left, open, newest] = tabs();
    let record = process_with_a_page_in(left);
    record.hold_pipeline(page(3), newest, &url(OWN));
    record.hold_pipeline(page(2), open, &url(OWN));
    record.name_page(page(1), &url(OWN));
    leave(&record, page(1));
    for (name, message) in requests_for(Some(left)) {
        assert_eq!(passed_for(&record, message), Ok(Some(open)), "{name}");
    }
    let navigation = fetch(request(Some(left), Some(page(1)), RequestMode::Navigate));
    assert!(passed_for(&record, navigation).is_err());

    leave(&record, page(2));
    leave(&record, page(3));
    for (name, message) in requests_for(Some(left)) {
        assert_eq!(passed_for(&record, message), Ok(None), "{name}");
    }
}

/// A shared worker names the tab of the page that made it for as long as it runs. Its manager's
/// record holds each page that connected (`Constellation::shared_worker_script_sender`).
#[test]
fn check_42_a_shared_worker_outlives_the_tab_that_made_it() {
    let [maker, second, stranger] = tabs();
    let record = ProcessRecord::for_origin("SharedWorkerManager(test)", &url(OWN).origin());
    record.hold_pipeline(page(1), maker, &url(OWN));
    let of_the_worker = |tab| fetch(request(Some(tab), Some(page(1)), RequestMode::CorsMode));
    assert_eq!(
        passed_for(&record, of_the_worker(maker)),
        Ok(Some(maker)),
        "the worker's page is there"
    );
    // A page in a second tab connects, and the first is closed.
    record.hold_pipeline(page(2), second, &url(OWN));
    leave(&record, page(1));
    assert_eq!(
        passed_for(&record, of_the_worker(maker)),
        Ok(Some(second)),
        "the second page keeps the worker"
    );
    // The last page is closed: the worker may run on for a moment.
    leave(&record, page(2));
    assert_eq!(passed_for(&record, of_the_worker(maker)), Ok(None));
    assert_eq!(record.refused(), 0);
    // No page of this tab ever connected.
    assert!(passed_for(&record, of_the_worker(stranger)).is_err());
}

/// A page that another page took the place of stays in the process, in the session history, while
/// its tab may show another site. It does not keep the tab: its requests go on for it for as long
/// as those of a closed page (what it asks for while it is unloaded comes after the change), and
/// then for none. Going back gives the tab back.
#[test]
fn check_42_a_page_in_the_session_history_does_not_keep_its_tab() {
    let [tab, other] = tabs();
    let record = process_with_a_page_in(tab);
    let ago = |seconds| Instant::now() - Duration::from_secs(seconds);
    record.activate_top_level(page(1), Epoch(1));
    record.enter_tab(page(1));
    record.leave_top_level(page(1));
    record.leave_tab_at(page(1), ago(9));
    for (name, message) in requests_for(Some(tab)) {
        assert_eq!(passed_for(&record, message), Ok(Some(tab)), "{name}");
    }
    record.enter_tab(page(1));
    record.leave_tab_at(page(1), ago(11));
    // The constellation says it again at each change of the tab: that is no new grace.
    record.leave_tab(page(1));
    for (name, message) in requests_for(Some(tab)) {
        assert_eq!(passed_for(&record, message), Ok(None), "{name}");
    }

    // Another tab that the process left is not replaced by this one, and this one is replaced by
    // a tab whose page is the process's.
    record.hold_pipeline(page(2), other, &url(OWN));
    for (name, message) in requests_for(Some(tab)) {
        assert_eq!(passed_for(&record, message), Ok(Some(other)), "{name}");
    }
    leave(&record, page(2));
    for (name, message) in requests_for(Some(other)) {
        assert_eq!(passed_for(&record, message), Ok(None), "{name}");
    }

    // Going back.
    record.enter_tab(page(1));
    for named in [tab, other] {
        for (name, message) in requests_for(Some(named)) {
            assert_eq!(passed_for(&record, message), Ok(Some(tab)), "{name}");
        }
    }

    // A page that is closed after it was left has no new grace either.
    record.leave_tab_at(page(1), ago(11));
    record.release_pipeline(page(1));
    for (name, message) in requests_for(Some(tab)) {
        assert_eq!(passed_for(&record, message), Ok(None), "{name}");
    }
    assert_eq!(record.refused(), 0);
}

/// A frame gives its process the tab while the page that it is in is shown, whatever else of the
/// process is in the session history of the tab, and not longer.
#[test]
fn check_42_a_frame_keeps_the_tab_only_while_its_page_is_shown() {
    let [tab, other] = tabs();
    let record = process_with_a_page_in(tab);
    let long_ago = Instant::now() - RELEASED_GRACE - Duration::from_secs(1);
    // The tab went on to a page of another site, which has a frame of this one.
    record.leave_tab_at(page(1), long_ago);
    record.hold_pipeline_as(page(2), tab, &url(OWN), true, true);
    for (name, message) in requests_for(Some(tab)) {
        assert_eq!(passed_for(&record, message), Ok(Some(tab)), "{name}");
    }
    // That tab's page did not ask, so a request for a tab that was left is not moved to it.
    record.hold_pipeline(page(3), other, &url(OWN));
    leave(&record, page(3));
    for (name, message) in requests_for(Some(other)) {
        assert_eq!(passed_for(&record, message), Ok(None), "{name}");
    }

    record.leave_tab_at(page(2), long_ago);
    // A page that was left makes a frame: it does not get the tab back so, nor by closing it.
    record.hold_pipeline_as(page(4), tab, &url(OWN), true, false);
    record.leave_tab(page(4));
    for (name, message) in requests_for(Some(tab)) {
        assert_eq!(passed_for(&record, message), Ok(None), "{name}");
    }
    record.release_pipeline(page(4));
    for (name, message) in requests_for(Some(tab)) {
        assert_eq!(passed_for(&record, message), Ok(None), "{name}");
    }
    assert_eq!(record.refused(), 0);
}

/// The tab that a navigation of `of` naming `tab` goes on for: the first request of the page, and
/// a redirect that its process follows. Both must go on, and for the same tab.
fn navigation_goes_on_for(
    record: &Arc<ProcessRecord>,
    of: PipelineId,
    tab: WebViewId,
) -> Option<WebViewId> {
    // Each uses up what the constellation or the network named for it.
    record.name_page(of, &url(OWN));
    let first = fetch(request(Some(tab), Some(of), RequestMode::Navigate));
    let first = passed_for(record, first).expect("Fetch");
    record.hold_answer(of, &url(OWN), Some(&url(NEXT)));
    let followed = passed_for(record, redirect(Some(tab), of)).expect("FetchRedirect");
    assert_eq!(first, followed, "Fetch and FetchRedirect");
    first
}

/// The question for a password is asked in the tab of a navigation. A process may hold a redirect
/// back until the tab shows another site, so a navigation is for the tab only while its own page
/// belongs there: from the moment it leaves for none, and never for another tab of the process.
#[test]
fn check_42_a_navigation_of_a_page_that_was_left_goes_on_for_no_tab() {
    let [tab, other] = tabs();
    let long_ago = Instant::now() - RELEASED_GRACE - Duration::from_secs(1);
    let subresource = || fetch(request(Some(tab), Some(page(1)), RequestMode::NoCors));
    let record = process_with_a_page_in(tab);
    assert_eq!(navigation_goes_on_for(&record, page(1), tab), Some(tab));

    // There are no 10 seconds for a navigation. What the page asks for otherwise while it is
    // unloaded (a `keepalive` request) has them.
    record.leave_tab(page(1));
    assert_eq!(navigation_goes_on_for(&record, page(1), tab), None);
    assert_eq!(passed_for(&record, subresource()), Ok(Some(tab)));
    record.enter_tab(page(1));
    record.leave_tab_at(page(1), long_ago);
    assert_eq!(navigation_goes_on_for(&record, page(1), tab), None);
    // The process has a page in another tab. Another request would go on for that one.
    record.hold_pipeline(page(2), other, &url(OWN));
    assert_eq!(navigation_goes_on_for(&record, page(1), tab), None);
    assert_eq!(passed_for(&record, subresource()), Ok(Some(other)));
    // The tab shows a frame of the process, in a page of another site. That is not this page.
    record.hold_pipeline_as(page(3), tab, &url(OWN), true, true);
    assert_eq!(navigation_goes_on_for(&record, page(1), tab), None);
    assert_eq!(navigation_goes_on_for(&record, page(3), tab), Some(tab));

    // Going back.
    record.enter_tab(page(1));
    assert_eq!(navigation_goes_on_for(&record, page(1), tab), Some(tab));

    // It was left long ago and is closed now.
    record.leave_tab_at(page(1), long_ago);
    record.release_pipeline(page(1));
    assert_eq!(navigation_goes_on_for(&record, page(1), tab), None);
    assert_eq!(record.refused(), 0);
}

/// The same for a page that was closed just now while its tab showed it, also when another page
/// of the process is in the tab.
#[test]
fn check_42_a_navigation_of_a_page_that_was_just_closed_goes_on_for_no_tab() {
    let [tab] = tabs();
    let record = process_with_a_page_in(tab);
    record.release_pipeline(page(1));
    assert_eq!(navigation_goes_on_for(&record, page(1), tab), None);
    record.hold_pipeline(page(2), tab, &url(OWN));
    assert_eq!(navigation_goes_on_for(&record, page(1), tab), None);
    assert_eq!(navigation_goes_on_for(&record, page(2), tab), Some(tab));
    assert_eq!(record.refused(), 0);
}

/// A frame that is made in a page that was left has no tab from its first moment, until that page
/// is shown again: the process may ask for something for the frame as soon as it hears of it.
#[test]
fn check_42_a_frame_made_in_a_page_that_was_left_has_no_tab() {
    let [tab] = tabs();
    let record = process_with_a_page_in(tab);
    leave(&record, page(1));
    // The constellation says it when it puts the frame into the process, and nothing afterwards.
    record.hold_pipeline_as(page(2), tab, &url(OWN), true, false);
    assert_eq!(navigation_goes_on_for(&record, page(2), tab), None);
    let subresource = || fetch(request(Some(tab), Some(page(2)), RequestMode::NoCors));
    assert_eq!(passed_for(&record, subresource()), Ok(None));
    // `Pipeline::spawn` holds a page twice. What was said first stays.
    record.hold_pipeline_as(page(2), tab, &url(OWN), true, true);
    assert_eq!(navigation_goes_on_for(&record, page(2), tab), None);
    // Nor does it get 10 seconds when the constellation says that it is not there.
    record.leave_tab(page(2));
    assert_eq!(passed_for(&record, subresource()), Ok(None));

    record.enter_tab(page(2));
    assert_eq!(navigation_goes_on_for(&record, page(2), tab), Some(tab));
    assert_eq!(passed_for(&record, subresource()), Ok(Some(tab)));
    assert_eq!(record.refused(), 0);
}

/// The process makes the number of a frame itself, and may use it before the constellation knows
/// it. It cannot bring back a tab that no longer shows a page of the process so, from the moment
/// that the page leaves or is closed.
#[test]
fn check_42_a_navigation_of_a_number_that_nobody_knows_needs_a_page_in_the_tab() {
    let [tab, other] = tabs();
    let record = process_with_a_page_in(tab);
    record.set_own_namespace(PipelineNamespaceId(7));
    let own_number = PipelineId {
        namespace_id: PipelineNamespaceId(7),
        index: Index::new(1).expect("an index"),
    };
    assert_eq!(navigation_goes_on_for(&record, own_number, tab), Some(tab));
    record.leave_tab(page(1));
    assert_eq!(navigation_goes_on_for(&record, own_number, tab), None);
    // A page in another tab does not count.
    record.hold_pipeline(page(2), other, &url(OWN));
    assert_eq!(navigation_goes_on_for(&record, own_number, tab), None);
    record.enter_tab(page(1));
    assert_eq!(navigation_goes_on_for(&record, own_number, tab), Some(tab));
    record.release_pipeline(page(1));
    assert_eq!(navigation_goes_on_for(&record, own_number, tab), None);
    assert_eq!(record.refused(), 0);
}

/// The network hands the tab a download, and the window lets a request go as the tab's own
/// document, when a navigation says that its page is no frame. So it must be what the
/// constellation made the page, for `Fetch` and for `FetchRedirect`, also when the page was just
/// closed. (That only a navigation counts is tested in `components/net/tests/request_details.rs`.)
#[test]
fn check_42_a_navigation_says_whether_its_page_is_a_frame() {
    let [tab] = tabs();
    let saying = |message, is_nested_browsing_context| {
        let client = RequestClient {
            preloaded_resources: Default::default(),
            policy_container: Default::default(),
            origin: Origin::Origin(url(OWN).origin()),
            is_nested_browsing_context,
            insecure_requests_policy: InsecureRequestsPolicy::DoNotUpgrade,
            upgrade_insecure_navigations_set: Default::default(),
            has_trustworthy_ancestor_origin: false,
            network_partition_key: None,
            top_level_url: None,
        };
        match message {
            CoreResourceMsg::Fetch(builder, channels) => {
                CoreResourceMsg::Fetch(builder.client(client), channels)
            },
            CoreResourceMsg::FetchRedirect(builder, answer, callback) => {
                CoreResourceMsg::FetchRedirect(builder.client(client), answer, callback)
            },
            other => panic!("not a request: {other:?}"),
        }
    };
    let navigation = || fetch(request(Some(tab), Some(page(1)), RequestMode::Navigate));
    let followed = || redirect(Some(tab), page(1));
    let ways: [(&str, &dyn Fn() -> CoreResourceMsg); 2] =
        [("Fetch", &navigation), ("FetchRedirect", &followed)];
    for is_frame in [true, false] {
        for is_closed in [false, true] {
            for (name, message) in ways {
                let said = format!("{name}, a frame: {is_frame}, just closed: {is_closed}");
                let record = ProcessRecord::quiet("test");
                record.hold_url(&url(OWN));
                record.hold_pipeline_as(page(1), tab, &url(OWN), is_frame, true);
                record.name_page(page(1), &url(OWN));
                record.hold_answer(page(1), &url(OWN), Some(&url(NEXT)));
                if is_closed {
                    record.release_pipeline(page(1));
                }
                let reason = passed_for(&record, saying(message(), !is_frame)).expect_err(&said);
                assert!(
                    reason.contains("and the constellation made it"),
                    "{said}: {reason}"
                );
                // A page that was closed has no tab for a navigation, which is not refused.
                assert_eq!(
                    passed_for(&record, saying(message(), is_frame)),
                    Ok((!is_closed).then_some(tab)),
                    "{said}"
                );
            }
        }
    }
    // Any other request may say what it likes: neither is given for it.
    let record = process_with_a_page_in(tab);
    let subresource = fetch(request(Some(tab), Some(page(1)), RequestMode::SameOrigin));
    assert_eq!(
        passed_for(&record, saying(subresource, true)),
        Ok(Some(tab))
    );
}

/// A service worker's manager holds no page. It asks for the worker's script for no tab
/// (`serviceworkerglobalscope.rs`); what the worker itself asks for goes through the gate of the
/// page that registered it, which is the case of a tab that the process left.
#[test]
fn check_42_a_service_workers_manager_asks_for_no_tab() {
    let [any] = tabs();
    let record = ProcessRecord::for_origin("ServiceWorkerManager(test)", &url(OWN).origin());
    let script = |tab| fetch(request(tab, None, RequestMode::SameOrigin));
    assert_eq!(passed_for(&record, script(None)), Ok(None));
    assert!(passed_for(&record, script(Some(any))).is_err());
}

/// The memory of the tabs that were left is bounded, and the one that was left first goes first.
#[test]
fn check_42_the_tab_that_was_left_first_is_forgotten_first() {
    let [first, again, one_more] = tabs();
    let record = process_with_a_page_in(first);
    record.hold_pipeline(page(2), again, &url(OWN));
    leave(&record, page(1));
    leave(&record, page(2));
    let mut others = Vec::new();
    for index in 0..1023 {
        let tab = WebViewId::new(PainterId::from(IdNamespace(3)));
        others.push(tab);
        record.hold_pipeline(page(10 + index), tab, &url(OWN));
        leave(&record, page(10 + index));
        // A page of the same tab again: the tab is remembered once, as the one left last.
        record.hold_pipeline(page(2), again, &url(OWN));
        leave(&record, page(2));
    }
    assert!(!record.has_held_webview(first));
    assert!(record.has_held_webview(others[0]));
    assert!(record.has_held_webview(again));
    record.hold_pipeline(page(5), one_more, &url(OWN));
    leave(&record, page(5));
    assert!(!record.has_held_webview(others[0]));
    assert!(record.has_held_webview(again));
}
