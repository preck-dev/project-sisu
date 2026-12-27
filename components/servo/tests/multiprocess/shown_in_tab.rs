// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the constellation tells the records that each tab shows (issue #802).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use preck_broker::Shown;
use preck_broker::trail::{self, Step, Told};
use servo::{JSValue, LoadStatus, WebViewBuilder};
use servo_base::id::PipelineId;
use servo_config::opts;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, FIRST_PAGE_LIMIT, content_processes, first_page_seen, kill,
    page_limit, spin_for_at_most,
};

tests![test_records_are_told_what_a_tab_shows];

/// The steps of the constellation that a test has seen so far (`preck_broker::trail`).
#[derive(Default)]
struct Trail(RefCell<Vec<Told>>);

impl Trail {
    /// Take in the steps since the last call.
    fn read(&self) {
        self.0.borrow_mut().extend(trail::take());
    }

    /// Forget the steps so far: what comes next is about another navigation.
    fn begin(&self) {
        self.read();
        self.0.borrow_mut().clear();
    }

    /// Where `step` of `page` is, the first time.
    fn place(&self, page: PipelineId, step: Step) -> Option<usize> {
        self.0
            .borrow()
            .iter()
            .position(|told| told.pipeline == page && told.step == step)
    }

    /// That `page` had both steps, and the first one first.
    fn assert_order(&self, first: (PipelineId, Step), then: (PipelineId, Step)) {
        let places = (self.place(first.0, first.1), self.place(then.0, then.1));
        assert!(
            matches!(places, (Some(first), Some(then)) if first < then),
            "{first:?} should come before {then:?}: {:#?}",
            self.0.borrow()
        );
    }

    /// Every page that was woken could show itself in its tab at that moment, and one at the top
    /// could set the tab's title.
    fn assert_pages_wake_in_their_tab(&self) {
        for told in self.0.borrow().iter() {
            if told.step != Step::Woken {
                continue;
            }
            assert_eq!(told.shown, Shown::Now, "{told:?}");
            assert!(
                told.speaks_for_the_top || told.is_frame != Some(false),
                "{told:?}"
            );
        }
    }

    /// The pages for which `is_asked` holds of some step, in the order of those steps.
    fn pages(&self, is_asked: impl Fn(&Told) -> bool) -> Vec<PipelineId> {
        let mut pages = Vec::new();
        for told in self.0.borrow().iter().filter(|told| is_asked(told)) {
            if !pages.contains(&told.pipeline) {
                pages.push(told.pipeline);
            }
        }
        pages
    }
}

/// Issue #802: the constellation tells the records of the content processes what each tab shows
/// before a page can act on it: for a navigation to another site, a frame that is made in a page
/// while it is left, Back, a frame that is removed and a process that is lost.
///
/// The checks 26, 42 and 44 of `docs/design/process-broker.md` go by what the records were told.
fn test_records_are_told_what_a_tab_shows() {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.hard_fail = false;
        builder.opts(opts)
    });
    let (_server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let port = request
                .headers()
                .get("host")
                .and_then(|host| host.to_str().ok())
                .and_then(|host| host.rsplit(':').next())
                .unwrap_or_default()
                .to_owned();
            let body = match request.uri().path() {
                "/first" => format!(
                    "<!DOCTYPE html><title>first</title>\
                     <iframe id=frame src='http://127.0.0.1:{port}/frame'></iframe>\
                     <script>addEventListener('pagehide', () => {{\
                       document.body.append(document.createElement('iframe'));\
                       const late = document.createElement('iframe');\
                       late.src = 'http://127.0.0.1:{port}/late';\
                       document.body.append(late);\
                     }});</script>"
                ),
                "/second" => "<!DOCTYPE html><title>second</title>second".to_owned(),
                "/lost" => "<!DOCTYPE html><title>lost</title>lost".to_owned(),
                _ => "<!DOCTYPE html><p>a frame</p>".to_owned(),
            };
            response.headers_mut().insert(
                CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            );
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    // Three sites, so three content processes for one tab.
    let on = |host: &str, path: &str| {
        let mut url = url.url().into_url();
        url.set_host(Some(host)).expect("a host");
        url.set_path(path);
        url
    };
    // The test runner ends a test after 20 seconds (on Windows 60) and shows only what it wrote
    // until then. So the waits end before that, and each step is written down.
    let limit = Duration::from_secs(12);
    servo_test.set_deadline(FIRST_PAGE_LIMIT + Duration::from_secs(4));
    let begun = Instant::now();
    let step = |what: &str| eprintln!("after {:?}: {what}", begun.elapsed());
    let trail = Trail::default();
    trail::keep();

    // The first page, with a frame of another site.
    step("the first page");
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(on("localhost", "/first"))
        .delegate(delegate.clone())
        .build();
    let shows = |title: &str| {
        !spin_for_at_most(&servo_test, page_limit(limit), || {
            tab.page_title().as_deref() != Some(title) || tab.load_status() != LoadStatus::Complete
        })
    };
    assert!(shows("first"), "the first page did not load");
    first_page_seen();
    trail.read();
    let [first] = trail.pages(|told| told.step == Step::MadeActive)[..] else {
        panic!("one page should have become the tab's: {:#?}", trail.0);
    };
    let process_of = |page: PipelineId| {
        let steps = trail.0.borrow();
        let held = steps.iter().find(|told| told.pipeline == page);
        held.expect("a step of the page").process.clone()
    };
    let first_process = process_of(first);
    let [frame] = trail.pages(|told| {
        told.step == Step::SentToProcess &&
            told.is_frame == Some(true) &&
            told.process != first_process
    })[..] else {
        panic!("one frame of another site should be there: {:#?}", trail.0);
    };
    for told in trail.0.borrow().iter() {
        if told.step == Step::SentToProcess {
            assert_eq!(told.shown, Shown::Now, "{told:?}");
        }
    }
    trail.assert_pages_wake_in_their_tab();

    // A navigation to a page of another site. The first page makes a frame while it is left.
    step("the second page");
    trail.begin();
    tab.load(on("127.0.0.2", "/second"));
    assert!(shows("second"), "the second page did not load");
    let late_frames = || {
        trail.read();
        trail.pages(|told| told.step == Step::SentToProcess && told.shown == Shown::MadeOutOfTab)
    };
    step("the frames that are made late");
    spin_for_at_most(&servo_test, limit, || late_frames().is_empty());
    let [late] = late_frames()[..] else {
        panic!("the frame that was made late: {:#?}", trail.0);
    };
    let [second] = trail.pages(|told| told.step == Step::MadeActive)[..] else {
        panic!("one page should have become the tab's: {:#?}", trail.0);
    };
    assert_ne!(process_of(second), first_process);
    for left in [first, frame] {
        trail.assert_order((left, Step::LeftTab), (second, Step::Woken));
        trail.assert_order((left, Step::LeftTab), (second, Step::MadeActive));
    }
    trail.assert_pages_wake_in_their_tab();
    for told in trail.0.borrow().iter() {
        if told.pipeline == first && told.step == Step::LeftTab {
            assert_eq!(told.shown, Shown::Lately);
            assert!(!told.speaks_for_the_top);
        }
    }

    // The page also made a frame without an address, before the late one (which began as such a
    // frame too). Its document was there at once, and has to hear that it is not in the tab: only
    // then does it draw itself anew when it is woken.
    let empty_frames = trail.pages(|told| {
        told.step == Step::Held &&
            told.shown == Shown::MadeOutOfTab &&
            told.process == first_process
    });
    let [empty, _] = empty_frames[..] else {
        panic!("the two frames in the first process: {:#?}", trail.0);
    };
    trail.assert_order((empty, Step::Held), (empty, Step::ToldNotActive));
    assert!(trail.place(empty, Step::Woken).is_none());

    // Back: the first page and its frames are alive, and are shown before they are woken. The page
    // says its title as it wakes, and the tab has it.
    step("back");
    trail.begin();
    tab.go_back(1);
    assert!(
        !spin_for_at_most(&servo_test, limit, || {
            trail.read();
            tab.page_title().as_deref() != Some("first") ||
                trail.place(first, Step::MadeActive).is_none()
        }),
        "the tab should have the title of the page that it went back to: {:#?}",
        trail.0
    );
    trail.assert_order((second, Step::LeftTab), (first, Step::Woken));
    trail.assert_order((second, Step::LeftTab), (first, Step::MadeActive));
    for shown in [first, frame, empty] {
        trail.assert_order((shown, Step::EnteredTab), (shown, Step::Woken));
    }
    assert!(trail.place(late, Step::EnteredTab).is_some());
    trail.assert_pages_wake_in_their_tab();

    // The page removes the frame: it leaves the tab without waiting for its process.
    step("the frame is removed");
    trail.begin();
    let result = evaluate_javascript(
        &servo_test,
        tab.clone(),
        "document.getElementById('frame').remove(); 1",
    );
    assert_eq!(result, Ok(JSValue::Number(1.0)));
    spin_for_at_most(&servo_test, limit, || {
        trail.read();
        trail.place(frame, Step::Released).is_none()
    });
    trail.assert_order((frame, Step::LeftTab), (frame, Step::Released));
    assert!(trail.place(first, Step::LeftTab).is_none());

    // A process that is lost: its page leaves the tab, and then the page in its place comes.
    step("a page whose process will be lost");
    trail.begin();
    let before = content_processes(&list);
    let delegate_of_lost = Rc::new(WebViewDelegateImpl::default());
    let lost_tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(on("localhost", "/lost"))
        .delegate(delegate_of_lost.clone())
        .build();
    spin_for_at_most(&servo_test, limit, || {
        lost_tab.page_title().as_deref() != Some("lost") ||
            lost_tab.load_status() != LoadStatus::Complete
    });
    trail.read();
    let [lost] = trail.pages(|told| told.step == Step::MadeActive)[..] else {
        panic!("one page should have become the tab's: {:#?}", trail.0);
    };
    let after = content_processes(&list);
    let new: Vec<&u32> = after.iter().filter(|pid| !before.contains(pid)).collect();
    let [process] = new[..] else {
        panic!("the page should have a process of its own: {before:?} then {after:?}");
    };
    // Nothing that these pages did was refused, also while they were left.
    assert_eq!(trail::refusals(), Vec::<String>::new());
    let lost_process = process_of(lost);
    trail.begin();
    step("its process is lost");
    kill(*process);
    let next = || {
        trail.read();
        trail.pages(|told| told.step == Step::MadeActive)
    };
    spin_for_at_most(&servo_test, limit, || {
        delegate_of_lost.crashes.get() == 0 || next().is_empty()
    });
    let [in_its_place] = next()[..] else {
        panic!(
            "a page should have taken the place of the lost one: {:#?}",
            trail.0
        );
    };
    trail.assert_order((lost, Step::LeftTab), (in_its_place, Step::Woken));
    trail.assert_order((lost, Step::LeftTab), (in_its_place, Step::MadeActive));
    trail.assert_pages_wake_in_their_tab();

    // Nothing was refused since then either. A process that is killed while it sends something
    // leaves a message that cannot be read, which the log has as a refusal: that is not meant.
    let of_the_lost_process = format!("content process {lost_process}: ");
    let mut refusals = trail::refusals();
    refusals.retain(|line| !line.contains(&of_the_lost_process));
    assert_eq!(refusals, Vec::<String>::new());
    assert_eq!(delegate.crashes.get(), 0);
    step("all is as it should be, and the engine shuts down");
}
