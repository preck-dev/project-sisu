// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a request is judged by is the first process's to say (issue #1035, checks 45, 46 and 52 of
//! `docs/design/process-broker.md`): the headers and the crash report of a load, the address of
//! the tab's page, and whether the person's act led to a navigation.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use embedder_traits::ViewportDetails;
use http::{HeaderMap, HeaderName, HeaderValue};
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{
    InsecureRequestsPolicy, Origin, RedirectMode, Referrer, RequestBuilder, RequestClient,
    RequestId, RequestMode,
};
use net_traits::response::ResponseInit;
use net_traits::{CoreResourceMsg, FetchChannels, FetchMetadata, FetchResponseMsg, Metadata};
use preck_blocker::request::{UNKNOWN_PAGE, page_for, tab_page_for};
use preck_broker::{
    PageAddress, ProcessRecord, RELEASED_GRACE, UserInput, WRITE_WINDOW, constellation, resource,
};
use servo_base::generic_channel::{GenericCallback, channel};
use servo_base::id::{
    BrowsingContextId, Index, PainterId, PipelineId, PipelineNamespace, PipelineNamespaceId,
    WebViewId,
};
use servo_constellation_traits::{
    AuxiliaryWebViewCreationRequest, IFrameLoadInfo, IFrameLoadInfoWithData, LoadData,
    NavigationHistoryBehavior, ScriptToConstellationMessage as M,
};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::ServoUrl;
use webrender_api::IdNamespace;

const OWN: &str = "http://www.own.example/page.html";
const NEXT: &str = "http://www.own.example/next.html";
const TAB: &str = "https://news.tab.example/story";
const LIE: &str = "https://switched-off.example/";
/// The namespace of the numbers that the content process makes for itself.
const OWN_NAMESPACE: u32 = 9;

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

fn pipeline(namespace: u32, index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(namespace),
        index: Index::new(index).expect("an index"),
    }
}

fn webview(painter: u32) -> WebViewId {
    // The namespace of ids is one for each thread, and may be installed once.
    thread_local!(static INSTALLED: std::cell::OnceCell<()> = const { std::cell::OnceCell::new() });
    INSTALLED.with(|installed| {
        installed.get_or_init(|| {
            PipelineNamespace::install(PipelineNamespaceId(OWN_NAMESPACE));
        });
    });
    WebViewId::new(PainterId::from(IdNamespace(painter)))
}

/// A process with one page at the top of a tab, which it may navigate to `OWN` once.
struct World {
    record: Arc<ProcessRecord>,
    webview: WebViewId,
    page: PipelineId,
}

fn world() -> World {
    let webview = webview(3);
    let record = ProcessRecord::quiet("test");
    record.set_own_namespace(PipelineNamespaceId(OWN_NAMESPACE));
    let page = pipeline(1, 1);
    record.hold_url(&url(OWN));
    record.hold_pipeline(page, webview, &url(OWN));
    record.name_page(page, &url(OWN));
    World {
        record,
        webview,
        page,
    }
}

fn headers(of: &[(&str, &str)]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in of {
        headers.append(
            HeaderName::from_bytes(name.as_bytes()).expect("a name"),
            HeaderValue::from_str(value).expect("a value"),
        );
    }
    headers
}

fn load(with: &[(&str, &str)]) -> LoadData {
    let mut load = LoadData::new_for_no_page(url(NEXT));
    load.headers = headers(with);
    load
}

fn load_url(world: &World, load: LoadData) -> constellation::Message {
    (
        world.webview,
        world.page,
        M::LoadUrl(load, NavigationHistoryBehavior::Push, Default::default()),
    )
}

fn iframe(world: &World, load: LoadData, new: bool) -> constellation::Message {
    let mut load_data = load;
    if new {
        // A new iframe is an `about:blank` one, or refused for that alone.
        load_data.url = url("about:blank");
    }
    let info = IFrameLoadInfoWithData {
        info: IFrameLoadInfo {
            parent_pipeline_id: world.page,
            browsing_context_id: BrowsingContextId::new(),
            webview_id: world.webview,
            new_pipeline_id: PipelineId::new(),
            inherited_secure_context: None,
            history_handling: NavigationHistoryBehavior::Push,
            target_snapshot_params: Default::default(),
            name: None,
            frame_request: None,
        },
        load_data,
        viewport_details: ViewportDetails::default(),
    };
    let message = if new {
        M::ScriptNewIFrame(info)
    } else {
        M::ScriptLoadedURLInIFrame(info)
    };
    (world.webview, world.page, message)
}

fn new_window(world: &World, load_data: LoadData) -> constellation::Message {
    let (response_sender, _) = channel().expect("a channel");
    (
        world.webview,
        world.page,
        M::CreateAuxiliaryWebView(AuxiliaryWebViewCreationRequest {
            load_data,
            opener_webview_id: world.webview,
            opener_pipeline_id: world.page,
            noopener: false,
            name: None,
            response_sender,
        }),
    )
}

/// Every message of a process that holds a load.
fn loads(world: &World, load: &LoadData) -> Vec<(&'static str, constellation::Message)> {
    vec![
        ("a load", load_url(world, load.clone())),
        ("a new iframe", iframe(world, load.clone(), true)),
        ("a load in an iframe", iframe(world, load.clone(), false)),
        ("a new window", new_window(world, load.clone())),
    ]
}

#[test]
fn check_52_a_load_of_a_process_has_only_the_headers_of_a_form() {
    let world = world();
    for honest in [
        &[][..],
        &[("content-type", "application/x-www-form-urlencoded")][..],
        &[("content-type", "text/plain")][..],
        &[("content-type", "multipart/form-data; boundary=----abc")][..],
    ] {
        for (name, message) in loads(&world, &load(honest)) {
            assert_eq!(
                constellation::check(&world.record, &message),
                Ok(()),
                "{name}: {honest:?}"
            );
        }
    }
    for written in [
        &[("origin", "https://other.example")][..],
        &[("x-anything", "1")][..],
        &[("accept", "text/plain")][..],
        &[("content-type", "application/json")][..],
        &[("content-type", "text/plain; charset=utf-8")][..],
        &[("content-type", "multipart/form-data")][..],
        // A header of the engine's beside one that is not, and a second value.
        &[("content-type", "text/plain"), ("x-anything", "1")][..],
        &[
            ("content-type", "text/plain"),
            ("content-type", "application/json"),
        ][..],
    ] {
        for (name, message) in loads(&world, &load(written)) {
            let refused = constellation::check(&world.record, &message).expect_err(name);
            assert!(
                refused
                    .reason
                    .contains("the engine writes only the type of a form"),
                "{name}: {written:?}: {}",
                refused.reason
            );
        }
    }
}

/// `window.open("javascript:'text'")`: the engine loads the text as the page, and says of it that
/// it is HTML.
#[test]
fn check_52_a_load_of_what_a_javascript_address_gave_says_that_it_is_html() {
    let world = world();
    let html = mime::TEXT_HTML_UTF_8.as_ref();
    let mut of_the_address = load(&[("content-type", html)]);
    of_the_address.js_eval_result = Some("<p>text</p>".to_owned());
    for (name, message) in loads(&world, &of_the_address) {
        assert_eq!(
            constellation::check(&world.record, &message),
            Ok(()),
            "{name}"
        );
    }
    // Without the text, the load would be fetched with the header.
    let mut other = of_the_address;
    other.headers = headers(&[("content-type", "application/json")]);
    for written in [load(&[("content-type", html)]), other] {
        for (name, message) in loads(&world, &written) {
            constellation::check(&world.record, &message).expect_err(name);
        }
    }
}

/// The text is the page, at the load's address and in the process of its site.
#[test]
fn check_52_what_a_javascript_address_gave_is_the_page_of_a_held_site_only() {
    let world = world();
    let html = mime::TEXT_HTML_UTF_8.as_ref();
    for with in [&[][..], &[("content-type", html)][..]] {
        let mut of_the_address = load(with);
        of_the_address.js_eval_result = Some("<script></script>".to_owned());
        for held in [NEXT, "about:blank"] {
            of_the_address.url = url(held);
            for (name, message) in loads(&world, &of_the_address) {
                assert_eq!(
                    constellation::check(&world.record, &message),
                    Ok(()),
                    "{name}: {held} {with:?}"
                );
            }
        }
        of_the_address.url = url("https://bank.example/");
        for (name, message) in loads(&world, &of_the_address) {
            // The helper makes a new iframe's address `about:blank`, which is held.
            if name == "a new iframe" {
                continue;
            }
            let refused = constellation::check(&world.record, &message).expect_err(name);
            assert!(
                refused.reason.contains("whose site it does not hold"),
                "{name}: {with:?}: {}",
                refused.reason
            );
        }
    }
}

/// A `file:` address has no site, but the process of the new page holds a `file:` page from then
/// on: the text there is the sender's own only if it holds one already.
#[test]
fn check_52_what_a_javascript_address_gave_is_a_file_page_of_a_process_with_one_only() {
    let world = world();
    let html = mime::TEXT_HTML_UTF_8.as_ref();
    let file = url("file:///home/person/secret.html");
    let mut written = Vec::new();
    for with in [&[][..], &[("content-type", html)][..]] {
        let mut of_the_address = load(with);
        of_the_address.js_eval_result = Some("<script></script>".to_owned());
        of_the_address.url = file.clone();
        written.push(of_the_address);
    }
    for of_the_address in &written {
        for (name, message) in loads(&world, of_the_address) {
            // The helper makes a new iframe's address `about:blank`.
            if name == "a new iframe" {
                continue;
            }
            let refused = constellation::check(&world.record, &message).expect_err(name);
            assert!(
                refused.reason.contains("it holds no file: page"),
                "{name}: {}",
                refused.reason
            );
        }
    }
    world.record.hold_url(&url("file:///home/person/page.html"));
    for of_the_address in &written {
        for (name, message) in loads(&world, of_the_address) {
            assert_eq!(
                constellation::check(&world.record, &message),
                Ok(()),
                "{name}"
            );
        }
    }
}

/// Check 4, for a load (#1356): the first process starts a process with the right to local files
/// for the page of a `file:` address, so only a process that holds a `file:` page may ask for
/// one, by any message that carries a load, and whatever the load says of itself: that it comes
/// from the history or is a reload does not count.
#[test]
fn check_4_a_load_of_a_file_address_is_asked_for_by_a_process_with_a_file_page_only() {
    let world = world();
    let mut plain = load(&[]);
    plain.url = url("file:///home/person/secret.html");
    let mut from_history = plain.clone();
    from_history.history_navigation = true;
    let mut reload = plain.clone();
    reload.reload_navigation = true;
    let written = [plain, from_history, reload];
    for of_a_file in &written {
        for (name, message) in loads(&world, of_a_file) {
            // The helper makes a new iframe's address `about:blank`.
            if name == "a new iframe" {
                continue;
            }
            let refused = constellation::check(&world.record, &message).expect_err(name);
            assert!(
                refused.reason.contains("it holds no file: page"),
                "{name}: {}",
                refused.reason
            );
        }
    }
    // A new iframe at any address but `about:blank` is refused whoever makes it.
    let mut frame = iframe(&world, load(&[]), true);
    if let M::ScriptNewIFrame(new) = &mut frame.2 {
        new.load_data.url = written[0].url.clone();
    }
    constellation::check(&world.record, &frame).expect_err("a new iframe");

    world.record.hold_url(&url("file:///home/person/page.html"));
    for of_a_file in &written {
        for (name, message) in loads(&world, of_a_file) {
            assert_eq!(
                constellation::check(&world.record, &message),
                Ok(()),
                "{name}"
            );
        }
    }
}

#[test]
fn check_52_and_46_only_the_newest_load_of_the_page_itself_counts() {
    let world = world();
    let window = headers(&[("x-window", "1")]);
    world.record.note_load(world.page, &window, true);
    world.record.note_load(world.page, &HeaderMap::new(), false);
    // Another page's load was the person's.
    world
        .record
        .note_load(pipeline(1, 2), &HeaderMap::new(), true);
    assert!(!world.record.is_load_by_the_person(world.page));
    let builder = request(&world, RequestMode::Navigate).headers(window);
    passed(&world, fetch(builder)).expect_err("the older load's header");
}

#[test]
fn check_52_a_load_of_a_process_has_no_crash_report() {
    let world = world();
    let mut crashed = load(&[]);
    crashed.crash = Some("Call 555 to repair your computer".to_owned());
    for (name, message) in loads(&world, &crashed) {
        let refused = constellation::check(&world.record, &message).expect_err(name);
        assert!(
            refused.reason.contains("crash report"),
            "{name}: {}",
            refused.reason
        );
    }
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

/// A request of the page, whose client says that it is on a page of `LIE`.
fn request(world: &World, mode: RequestMode) -> RequestBuilder {
    RequestBuilder::new(
        Some(world.webview),
        UrlWithBlobClaim::for_url(url(OWN)).expect("not a blob address"),
        Referrer::NoReferrer,
    )
    .origin(url(OWN).origin())
    .mode(mode)
    .pipeline_id(Some(world.page))
    .redirect_mode(RedirectMode::Manual)
    .client(RequestClient {
        preloaded_resources: Default::default(),
        policy_container: Default::default(),
        origin: Origin::Origin(url(OWN).origin()),
        is_nested_browsing_context: false,
        insecure_requests_policy: InsecureRequestsPolicy::DoNotUpgrade,
        upgrade_insecure_navigations_set: Default::default(),
        has_trustworthy_ancestor_origin: false,
        network_partition_key: None,
        top_level_url: Some(url(LIE)),
    })
}

fn fetch(builder: RequestBuilder) -> CoreResourceMsg {
    CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(callback().0))
}

fn redirect(builder: RequestBuilder) -> CoreResourceMsg {
    CoreResourceMsg::FetchRedirect(
        builder,
        ResponseInit {
            url: url(OWN),
            headers: HeaderMap::from_iter([(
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

/// The request as it goes on to the network, or why it is refused.
fn passed(world: &World, message: CoreResourceMsg) -> Result<RequestBuilder, String> {
    match resource::rule(&world.record, message) {
        Some(CoreResourceMsg::Fetch(builder, _) | CoreResourceMsg::FetchRedirect(builder, ..)) => {
            Ok(builder)
        },
        Some(other) => panic!("not a request: {other:?}"),
        None => Err(world
            .record
            .refusals()
            .last()
            .expect("a refusal")
            .reason
            .clone()),
    }
}

/// A navigation with `with`, and the same as the redirect that follows it.
fn navigate(with: &[(&str, &str)], load_has: &[(&str, &str)]) -> [Result<(), String>; 2] {
    let ask = |followed: bool| {
        let world = world();
        world
            .record
            .note_load(world.page, &headers(load_has), false);
        world
            .record
            .hold_answer(world.page, &url(OWN), Some(&url(NEXT)));
        let builder = request(&world, RequestMode::Navigate).headers(headers(with));
        let message = if followed {
            redirect(builder)
        } else {
            fetch(builder)
        };
        passed(&world, message).map(|_| ())
    };
    [ask(false), ask(true)]
}

#[test]
fn check_52_a_navigation_has_the_headers_of_its_load() {
    let form = ("content-type", "text/plain");
    let window = ("referer", "https://window.example/");
    for (with, load_has) in [
        (
            &[("accept", "text/html"), ("accept-language", "en")][..],
            &[][..],
        ),
        (&[form][..], &[form][..]),
        (
            &[window, ("x-window", "1")][..],
            &[window, ("x-window", "1")][..],
        ),
        (
            &[("accept", "application/pdf")][..],
            &[("accept", "application/pdf")][..],
        ),
        // A redirect may drop the type with the body.
        (&[][..], &[form][..]),
    ] {
        for result in navigate(with, load_has) {
            assert_eq!(result, Ok(()), "{with:?} of {load_has:?}");
        }
    }
    for (with, load_has) in [
        (&[("x-anything", "1")][..], &[][..]),
        (&[("origin", "https://other.example")][..], &[][..]),
        (&[form][..], &[][..]),
        (&[("content-type", "application/json")][..], &[form][..]),
        (
            &[form, ("content-type", "application/json")][..],
            &[form][..],
        ),
        (&[("referer", "https://other.example/")][..], &[window][..]),
        // The window gave another `Accept` than the one that goes out.
        (
            &[("accept", "text/html")][..],
            &[("accept", "application/pdf")][..],
        ),
    ] {
        for result in navigate(with, load_has) {
            let reason = result.expect_err("refused");
            assert!(
                reason.contains("which the load of its page does not have"),
                "{with:?} of {load_has:?}: {reason}"
            );
        }
    }
}

#[test]
fn check_52_the_headers_of_one_load_are_not_another_pages() {
    let world = world();
    world
        .record
        .note_load(pipeline(1, 2), &headers(&[("x-window", "1")]), true);
    let builder = request(&world, RequestMode::Navigate).headers(headers(&[("x-window", "1")]));
    passed(&world, fetch(builder)).expect_err("another page's");
}

#[test]
fn check_45_the_first_process_writes_the_page_of_a_request() {
    let world = world();
    let page = PageAddress::new(&url(TAB));
    world.record.set_page_of(world.page, page.clone());
    let judged_by = |builder: RequestBuilder| {
        passed(&world, fetch(builder))
            .expect("passes")
            .client
            .expect("a client")
            .top_level_url
    };
    assert_eq!(
        judged_by(request(&world, RequestMode::NoCors)),
        Some(url(TAB))
    );
    // The constellation says that the page is at another address now.
    page.set(&url(NEXT));
    assert_eq!(
        judged_by(request(&world, RequestMode::CorsMode)),
        Some(url(NEXT))
    );
    assert_eq!(world.record.requests_of_no_known_page(), 0);
}

/// A request with no page, and one of a page that the first process does not know yet (a frame
/// that the process has only just made a number for), is judged by itself (#2001): not by the
/// page that the tab shows, whose switch is off here.
#[test]
fn check_45_a_request_of_no_known_page_is_not_given_another_page() {
    let world = world();
    world
        .record
        .set_page_of(world.page, PageAddress::new(&url(TAB)));
    let off = |page: &str| page == TAB;
    for (number, named) in [None, Some(pipeline(OWN_NAMESPACE, 3))]
        .into_iter()
        .enumerate()
    {
        let builder = request(&world, RequestMode::NoCors).pipeline_id(named);
        let page = passed(&world, fetch(builder))
            .expect("passes")
            .client
            .expect("a client")
            .top_level_url
            .expect("a page, so that the window does not go by the tab's address");
        assert_eq!(page.as_str(), UNKNOWN_PAGE, "{named:?}");
        // The window: the switch is on, and the third-party test sees another site.
        assert_eq!(tab_page_for(Some(page.as_str()), Some(TAB)), UNKNOWN_PAGE);
        assert!(!off(tab_page_for(Some(page.as_str()), Some(TAB))));
        assert_eq!(page_for(None, Some(page.as_str()), Some(TAB)), UNKNOWN_PAGE);
        assert_eq!(world.record.requests_of_no_known_page(), number as u64 + 1);
    }
}

/// A request with no client has no place for the page, and the window would go by the address of
/// the tab that it names, which may show another site a moment after the process's page has left
/// it. It goes on for no tab (#2001). A request with a client, which carries its page, keeps it.
#[test]
fn check_45_a_request_with_no_client_is_not_judged_by_the_tabs_page() {
    let world = world();
    world
        .record
        .set_page_of(world.page, PageAddress::new(&url(TAB)));
    world.record.release_pipeline(world.page);
    let with = passed(&world, fetch(request(&world, RequestMode::NoCors))).expect("passes");
    assert_eq!(with.target_webview_id, Some(world.webview));

    let mut builder = request(&world, RequestMode::NoCors);
    builder.client = None;
    let without = passed(&world, fetch(builder)).expect("passes");
    assert_eq!(without.target_webview_id, None);
}

/// A page that the constellation put into the process and said no address for is not known
/// either, even next to one that it did.
#[test]
fn check_45_a_page_without_an_address_does_not_borrow_one() {
    let world = world();
    world
        .record
        .set_page_of(world.page, PageAddress::new(&url(TAB)));
    let other = pipeline(1, 2);
    world.record.hold_pipeline(other, world.webview, &url(OWN));
    assert_eq!(world.record.page_of_request(Some(other)), None);
}

#[test]
fn check_45_a_request_is_judged_by_the_tab_of_its_own_page() {
    let world = world();
    world
        .record
        .set_page_of(world.page, PageAddress::new(&url(TAB)));
    // A second tab of the same process, whose page is a frame of nothing here.
    let second = webview(4);
    let other = pipeline(1, 2);
    world.record.hold_pipeline(other, second, &url(OWN));
    world
        .record
        .set_page_of(other, PageAddress::new(&url(NEXT)));
    assert_eq!(world.record.page_of_request(Some(other)), Some(url(NEXT)));
    assert_eq!(world.record.page_of_request(None), None);
    // A page that was closed a moment ago is still judged by its own tab; later, by none.
    world.record.release_pipeline(other);
    assert_eq!(world.record.page_of_request(Some(other)), Some(url(NEXT)));
    let third = pipeline(1, 3);
    world.record.hold_pipeline(third, second, &url(OWN));
    world.record.set_page_of(third, PageAddress::new(&url(TAB)));
    world.record.release_pipeline_at(
        third,
        Instant::now() - RELEASED_GRACE - Duration::from_secs(1),
    );
    assert_eq!(world.record.page_of_request(Some(third)), None);
}

#[test]
fn check_45_a_page_that_the_first_process_does_not_know_is_not_the_processs_to_say() {
    let world = world();
    let builder = passed(&world, fetch(request(&world, RequestMode::NoCors))).expect("passes");
    assert_eq!(
        builder.client.expect("a client").top_level_url,
        Some(url(UNKNOWN_PAGE))
    );
}

/// The network answers the navigation that `world`'s page sent, with `to` as the address that a
/// redirect leads to; returns when the answer has reached the process.
fn answer(world: &World, is_frame: bool, to: Option<&str>) -> Option<ServoUrl> {
    if is_frame {
        world.record.release_pipeline(world.page);
        world
            .record
            .hold_pipeline_as(world.page, world.webview, &url(OWN), true, true);
    }
    world
        .record
        .set_page_of(world.page, PageAddress::new(&url(TAB)));
    let (process, reached) = callback();
    let mut builder = request(world, RequestMode::Navigate);
    builder
        .client
        .as_mut()
        .expect("a client")
        .is_nested_browsing_context = is_frame;
    let Some(CoreResourceMsg::Fetch(_, FetchChannels::ResponseMsg(network))) = resource::rule(
        &world.record,
        CoreResourceMsg::Fetch(builder, FetchChannels::ResponseMsg(process)),
    ) else {
        panic!("a navigation is passed on: {:?}", world.record.refusals());
    };
    let mut metadata = Metadata::default(url(NEXT));
    metadata.location_url = to.map(|to| Ok(url(to)));
    network
        .send(FetchResponseMsg::ProcessResponse(
            Default::default(),
            Ok(FetchMetadata::Unfiltered(metadata)),
        ))
        .expect("the first process is listening");
    reached
        .recv_timeout(Duration::from_secs(10))
        .expect("the answer goes on");
    world.record.page_of_request(Some(world.page))
}

/// The page's first requests may arrive before the constellation hears where the page is.
#[test]
fn check_45_a_page_is_at_the_address_that_answered_its_navigation() {
    assert_eq!(answer(&world(), false, None), Some(url(NEXT)));
    // A redirect is not where the page is, and a frame's answer is not the tab's.
    assert_eq!(
        answer(&world(), false, Some("http://www.own.example/third.html")),
        Some(url(TAB))
    );
    assert_eq!(answer(&world(), true, None), Some(url(TAB)));
}

#[test]
fn check_46_a_load_has_the_persons_act_only_if_the_first_process_forwarded_it() {
    let world = world();
    let acted = |message: constellation::Message| {
        let (_, _, content) = constellation::rule(&world.record, message).expect("passes");
        match content {
            M::LoadUrl(load, ..) => load.has_transient_activation,
            M::ScriptNewIFrame(iframe) | M::ScriptLoadedURLInIFrame(iframe) => {
                iframe.load_data.has_transient_activation
            },
            M::CreateAuxiliaryWebView(request) => request.load_data.has_transient_activation,
            other => panic!("not a load: {}", constellation::variant_name(&other)),
        }
    };
    let mut says_so = load(&[]);
    says_so.has_transient_activation = true;
    let all = |expected: bool, says: &LoadData| {
        for (name, message) in loads(&world, says) {
            assert_eq!(acted(message), expected, "{name}");
        }
    };
    all(false, &says_so);
    let click = UserInput {
        activation: true,
        ..Default::default()
    };
    // Too long ago.
    world.record.note_input_at(
        world.page,
        click,
        Instant::now() - WRITE_WINDOW - Duration::from_secs(1),
    );
    all(false, &says_so);
    // A command of the window is not an activation.
    world.record.note_input(
        world.page,
        UserInput {
            command: true,
            ..Default::default()
        },
    );
    all(false, &says_so);
    world.record.note_input(world.page, click);
    all(true, &says_so);
    // A load that says that nobody acted is not made the person's.
    all(false, &load(&[]));
}

#[test]
fn check_46_the_first_process_writes_whether_a_navigation_is_the_persons() {
    for by_the_person in [false, true] {
        for says in [false, true] {
            let world = world();
            world
                .record
                .note_load(world.page, &HeaderMap::new(), by_the_person);
            world
                .record
                .hold_answer(world.page, &url(OWN), Some(&url(NEXT)));
            let builder = request(&world, RequestMode::Navigate).user_activation(says);
            let passed_on = passed(&world, fetch(builder.clone())).expect("passes");
            assert_eq!(passed_on.user_activation, by_the_person);
            // A redirect is followed with a number of its own.
            let mut next = builder;
            next.id = RequestId::default();
            let followed = passed(&world, redirect(next)).expect("passes");
            assert_eq!(followed.user_activation, by_the_person);
            // No other request is a navigation of the person's.
            let builder = request(&world, RequestMode::NoCors).user_activation(says);
            let other = passed(&world, fetch(builder)).expect("passes");
            assert!(!other.user_activation);
        }
    }
}
