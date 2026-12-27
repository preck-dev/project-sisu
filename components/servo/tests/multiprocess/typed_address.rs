// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Issue #871: an address of another site that comes from the window's own controls
//! (`WebView::load`) cuts every tie between the tab and the tabs that opened it or that it opened.
//! A link or a form in the page, and an address of the same site, keep them.
//!
//! The two sites are one server under its two names, `localhost` and `127.0.0.1`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{
    CreateNewWebViewRequest, InputEvent, JSValue, Key, KeyState, KeyboardEvent, NamedKey,
    Preferences, RenderingContext, WebView, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;

use crate::common::{ServoTest, evaluate_javascript};
use crate::{CONTENT_PROCESS_LIST_VARIABLE, content_processes, first_page_seen, page_limit};

tests![
    test_typed_address_cuts_ties_in_one_process,
    test_typed_address_cuts_ties_in_several_processes,
    test_typed_address_of_openers_in_one_process,
    test_typed_address_of_openers_in_several_processes,
    test_typed_address_late_ties_in_one_process,
    test_typed_address_late_ties_in_several_processes,
    test_typed_address_left_page_in_one_process,
    test_typed_address_left_page_in_several_processes,
    test_typed_address_left_frame_in_one_process,
    test_typed_address_left_frame_in_several_processes,
    test_typed_address_saved_openers_in_one_process,
    test_typed_address_saved_openers_in_several_processes,
    test_typed_address_frames_across_sites_in_one_process,
    test_typed_address_frames_across_sites_in_several_processes,
    test_typed_address_discarded_pages_in_one_process,
    test_typed_address_discarded_pages_in_several_processes,
    test_typed_address_discarded_notice_in_one_process,
    test_typed_address_discarded_notice_in_several_processes,
    test_typed_address_history_states_in_one_process,
    test_typed_address_history_states_in_several_processes,
];

fn test_typed_address_cuts_ties_in_one_process() {
    in_one_process(Part::KeepsAndCuts);
}

fn test_typed_address_cuts_ties_in_several_processes() {
    in_several_processes(Part::KeepsAndCuts);
}

fn test_typed_address_of_openers_in_one_process() {
    in_one_process(Part::OpenersAndEmptyPages);
}

fn test_typed_address_of_openers_in_several_processes() {
    in_several_processes(Part::OpenersAndEmptyPages);
}

fn test_typed_address_late_ties_in_one_process() {
    in_one_process(Part::LateTies);
}

fn test_typed_address_late_ties_in_several_processes() {
    in_several_processes(Part::LateTies);
}

fn test_typed_address_left_page_in_one_process() {
    in_one_process(Part::LeftPage);
}

fn test_typed_address_left_page_in_several_processes() {
    in_several_processes(Part::LeftPage);
}

fn test_typed_address_left_frame_in_one_process() {
    in_one_process(Part::LeftFrame);
}

fn test_typed_address_left_frame_in_several_processes() {
    in_several_processes(Part::LeftFrame);
}

fn test_typed_address_saved_openers_in_one_process() {
    in_one_process(Part::SavedOpenersAndHistory);
}

fn test_typed_address_saved_openers_in_several_processes() {
    in_several_processes(Part::SavedOpenersAndHistory);
}

fn test_typed_address_frames_across_sites_in_one_process() {
    in_one_process(Part::FramesAcrossSites);
}

fn test_typed_address_frames_across_sites_in_several_processes() {
    in_several_processes(Part::FramesAcrossSites);
}

fn test_typed_address_discarded_pages_in_one_process() {
    in_one_process(Part::DiscardedBeforeTheCut);
}

fn test_typed_address_discarded_pages_in_several_processes() {
    in_several_processes(Part::DiscardedBeforeTheCut);
}

fn test_typed_address_discarded_notice_in_one_process() {
    in_one_process(Part::NoticeBeforeTheCut);
}

fn test_typed_address_discarded_notice_in_several_processes() {
    in_several_processes(Part::NoticeBeforeTheCut);
}

fn test_typed_address_history_states_in_one_process() {
    in_one_process(Part::HistoryStates);
}

fn test_typed_address_history_states_in_several_processes() {
    in_several_processes(Part::HistoryStates);
}

fn in_one_process(part: Part) {
    test(part, false, || 0);
}

fn in_several_processes(part: Part) {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );
    test(part, true, || content_processes(&list).len());
}

/// A frame that answers its parent about the frames next to it, or focuses the parent.
const ASKS: &[u8] = b"<!DOCTYPE html><body><script>
onmessage = e => {
    if (e.data === 'ask') {
        parent.postMessage(String([parent.length, parent[1] === window]), '*');
    } else {
        parent.focus();
    }
};
</script></body>";

/// A frame that opens a tab when it is sent an `open` event.
const OPENS: &[u8] = b"<!DOCTYPE html><script>
addEventListener('open', e => open('', e.detail));
</script><body>page</body>";

/// Keeps the tabs that pages open, which may open tabs of their own.
struct Tabs {
    opened: Rc<RefCell<Vec<WebView>>>,
    rendering_context: Rc<dyn RenderingContext>,
}

impl WebViewDelegate for Tabs {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }

    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        let webview = request
            .builder(self.rendering_context.clone())
            .delegate(Rc::new(Tabs {
                opened: self.opened.clone(),
                rendering_context: self.rendering_context.clone(),
            }))
            .build();
        self.opened.borrow_mut().push(webview);
    }
}

struct Browser {
    servo_test: ServoTest,
    opened: Rc<RefCell<Vec<WebView>>>,
    /// The method and path of every request.
    requests: Arc<Mutex<Vec<String>>>,
    _server: Server,
    /// The server under each of its two names.
    one: Url,
    other: Url,
}

impl Drop for Browser {
    fn drop(&mut self) {
        // The delegate of each tab here holds this list, and so keeps the tabs, and Servo with
        // them, for ever. Servo must shut down before the program ends: in one process, ending
        // with its script threads at work crashes.
        let opened = std::mem::take(&mut *self.opened.borrow_mut());
        drop(opened);
    }
}

impl Browser {
    /// `history` is how many pages a tab keeps alive for going back.
    fn new(multiprocess: bool, history: Option<i64>) -> Self {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = multiprocess;
            let mut preferences = Preferences::default();
            if let Some(history) = history {
                preferences.session_history_max_length = history;
            }
            builder.opts(opts).preferences(preferences)
        });
        servo_test.set_deadline(Duration::from_secs(150));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        let (server, url) = make_server(
            move |request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                let path = request.uri().path().to_owned();
                seen.lock()
                    .unwrap()
                    .push(format!("{} {path}", request.method()));
                if path == "/slow" {
                    std::thread::sleep(Duration::from_secs(3));
                }
                let body: &[u8] = if path == "/asks" {
                    ASKS
                } else if path == "/opens" {
                    OPENS
                } else {
                    b"<!DOCTYPE html><body>page</body>"
                };
                *response.body_mut() = make_body(body.to_vec());
            },
        );
        let one = url.url().into_url();
        let mut other = one.clone();
        other.set_host(Some("127.0.0.1")).unwrap();
        Browser {
            servo_test,
            opened: Default::default(),
            requests,
            _server: server,
            one,
            other,
        }
    }

    fn one(&self, path: &str) -> Url {
        self.one.join(path).unwrap()
    }

    fn other(&self, path: &str) -> Url {
        self.other.join(path).unwrap()
    }

    /// A tab that the person opened.
    fn tab(&self, url: Url) -> WebView {
        let webview = WebViewBuilder::new(
            self.servo_test.servo(),
            self.servo_test.rendering_context.clone(),
        )
        .url(url.clone())
        .delegate(Rc::new(Tabs {
            opened: self.opened.clone(),
            rendering_context: self.servo_test.rendering_context.clone(),
        }))
        .build();
        self.shows(&webview, &url);
        webview
    }

    /// Run `script` in the page of `webview`, which must give a string or nothing.
    fn run(&self, webview: &WebView, script: &str) -> String {
        match evaluate_javascript(
            &self.servo_test,
            webview.clone(),
            format!("{script}; String(window.result)"),
        ) {
            Ok(JSValue::String(result)) => result,
            other => panic!("{script}: {other:?}"),
        }
    }

    /// The value of `expression` in the page of `webview`, as a string.
    fn ask(&self, webview: &WebView, expression: &str) -> String {
        self.run(webview, &format!("window.result = String({expression})"))
    }

    fn wait(&self, how_long: Duration) {
        let start = Instant::now();
        self.servo_test.spin(|| start.elapsed() < how_long);
    }

    /// Wait until `expression` is `wanted` in the page of `webview`.
    fn until(&self, webview: &WebView, expression: &str, wanted: &str) {
        let limit = page_limit(Duration::from_secs(20));
        let start = Instant::now();
        loop {
            let answer = evaluate_javascript(
                &self.servo_test,
                webview.clone(),
                format!("String({expression})"),
            );
            if answer == Ok(JSValue::String(wanted.into())) {
                first_page_seen();
                return;
            }
            assert!(
                start.elapsed() < limit,
                "{expression}: {answer:?}, not {wanted}"
            );
            self.wait(Duration::from_millis(50));
        }
    }

    /// Wait until the tab shows the page of `url`, loaded.
    fn shows(&self, webview: &WebView, url: &Url) {
        self.until(
            webview,
            "location.href + ' ' + document.readyState",
            &format!("{url} complete"),
        );
    }

    /// The tab that the script, run in `opener`, opens.
    fn opens(&self, opener: &WebView, script: &str) -> WebView {
        let before = self.opened.borrow().len();
        self.run(opener, script);
        self.servo_test.spin_for(
            || format!("a tab from {script}"),
            || self.opened.borrow().len() == before,
        );
        self.opened.borrow()[before].clone()
    }

    /// A pop-up of `opener` with `url` in it, named `name`, held as `window[name]`.
    fn popup(&self, opener: &WebView, url: &Url, name: &str) -> WebView {
        let popup = self.opens(opener, &format!("window.{name} = open('{url}', '{name}')"));
        self.shows(&popup, url);
        popup
    }

    /// A tab that `opener` opens and sends a form to, and the address of the answer it shows.
    fn sends_a_form(&self, opener: &WebView) -> (WebView, Url) {
        let form = self.opens(opener, "window.form = open('', 'form')");
        let answer = self.one("/answer");
        self.run(
            opener,
            &format!(
                "const f = document.createElement('form'); f.action = '{answer}'; \
                 f.method = 'post'; f.target = 'form'; document.body.append(f); f.submit()"
            ),
        );
        self.shows(&form, &answer);
        (form, answer)
    }

    /// Wait until the tab shows the notice that stands where the answer to a form was.
    fn shows_notice(&self, webview: &WebView, url: &Url) {
        self.shows(webview, url);
        self.until(webview, "document.title", "Send the form again?");
    }

    /// The person asks for `url` in the tab.
    fn types(&self, webview: &WebView, url: &Url) {
        webview.load(url.clone());
        self.shows(webview, url);
    }

    /// The page in `popup` has no hold on the page that opened it, and no name.
    fn has_no_opener(&self, popup: &WebView) {
        assert_eq!(
            self.ask(popup, "[window.opener === null, window.name]"),
            "true,"
        );
    }

    /// What `opener` holds as `window[name]` is of no use: it says `closed`, a message through it
    /// does not arrive, and it cannot send the tab anywhere.
    fn handle_is_of_no_use(&self, opener: &WebView, name: &str, popup: &WebView) {
        assert_eq!(self.ask(opener, &format!("{name}.closed")), "true");
        // Nor does it see into the page that is there now.
        self.run(
            popup,
            "document.body.append(document.createElement('iframe'))",
        );
        assert_eq!(self.ask(opener, &format!("{name}.length")), "0");
        let shown = self.ask(popup, "location.href");
        self.run(popup, "window.heard = ''; onmessage = e => heard += e.data");
        let led_away = self.one("/led-away");
        self.run(
            opener,
            &format!(
                "{name}.postMessage('hello', '*'); try {{ {name}.location = '{led_away}' }} \
                 catch (e) {{}}"
            ),
        );
        self.wait(Duration::from_secs(1));
        assert_eq!(
            self.ask(popup, "[location.href, heard]"),
            format!("{shown},")
        );
    }

    /// What `opener` holds as `window[name]` works as before.
    fn handle_works(&self, opener: &WebView, name: &str, popup: &WebView) {
        assert_eq!(self.ask(popup, "window.opener !== null"), "true");
        assert_eq!(self.ask(opener, &format!("{name}.closed")), "false");
        self.run(popup, "window.heard = ''; onmessage = e => heard += e.data");
        self.run(opener, &format!("{name}.postMessage('hello', '*')"));
        self.until(popup, "heard", "hello");
    }

    fn requests(&self, request: &str) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|seen| *seen == request)
            .count()
    }
}

/// The parts of the test. Each is a test of its own, because together they take longer than one
/// test may.
#[derive(Clone, Copy)]
enum Part {
    /// Which navigations keep the ties, and what a cut leaves of them.
    KeepsAndCuts,
    /// The opener sent away, empty pop-ups and the process of the new page.
    OpenersAndEmptyPages,
    /// Ties that come while the new page is on its way.
    LateTies,
    /// A page that has been left opens no tab.
    LeftPage,
    /// A frame of a page that has been left opens no tab.
    LeftFrame,
    /// Saved openers, and the pages kept for going back.
    SavedOpenersAndHistory,
    /// What a page sees of the frames of a page in another event loop.
    FramesAcrossSites,
    /// Pages that were discarded before the cut.
    DiscardedBeforeTheCut,
    /// The notice about a form, discarded before the cut.
    NoticeBeforeTheCut,
    /// The history states of the pages that the cut ends.
    HistoryStates,
}

/// Run `part`. `content_processes` counts the content processes started so far.
fn test(part: Part, multiprocess: bool, content_processes: impl Fn() -> usize) {
    let history =
        matches!(part, Part::DiscardedBeforeTheCut | Part::NoticeBeforeTheCut).then_some(1);
    let browser = Browser::new(multiprocess, history);
    match part {
        Part::KeepsAndCuts => keeps_and_cuts(&browser),
        Part::OpenersAndEmptyPages => {
            openers_and_empty_pages(&browser, multiprocess, content_processes)
        },
        Part::LateTies => late_ties(&browser, multiprocess, content_processes),
        Part::LeftPage => left_page_opens_no_tab(&browser, "open('', 'afterwards')", false),
        // The frame's own script opens the tab: `frames[0].open()` would open it for the page
        // around the frame, and be refused as the page's own.
        Part::LeftFrame => left_page_opens_no_tab(
            &browser,
            "frames[0].dispatchEvent(new CustomEvent('open', { detail: 'afterwards' }))",
            true,
        ),
        Part::SavedOpenersAndHistory => saved_openers_and_history(&browser),
        Part::FramesAcrossSites => frames_across_sites(&browser),
        Part::DiscardedBeforeTheCut => {
            discarded_before_the_cut(&browser, multiprocess, content_processes)
        },
        Part::NoticeBeforeTheCut => notice_before_the_cut(&browser),
        Part::HistoryStates => history_states_after_the_cut(&browser),
    }
}

/// The page that the cut ends, and that is loaded again on the way back, has its history states.
fn history_states_after_the_cut(browser: &Browser) {
    let opener = browser.tab(browser.one("/opener"));
    let popup = browser.popup(&opener, &browser.one("/popup"), "p");
    browser.run(
        &popup,
        "history.replaceState('first', ''); history.pushState('second', '', '/pushed')",
    );
    browser.types(&popup, &browser.other("/typed"));

    popup.go_back(1);
    browser.shows(&popup, &browser.one("/pushed"));
    // The cut has ended the page: this is a new one, with no opener.
    assert_eq!(browser.ask(&popup, "window.opener === null"), "true");
    assert_eq!(browser.ask(&popup, "history.state"), "second");
    popup.go_back(1);
    browser.shows(&popup, &browser.one("/popup"));
    assert_eq!(browser.ask(&popup, "history.state"), "first");
}

/// The messages about another event loop's frames are judged by the tab of the page that asks.
fn frames_across_sites(browser: &Browser) {
    let page = browser.tab(browser.one("/page"));
    let asks = browser.other("/asks");
    browser.run(
        &page,
        &format!(
            "window.loaded = 0; onmessage = e => window.heard = e.data; \
             for (let i = 0; i < 2; i++) {{ const f = document.createElement('iframe'); \
             f.onload = () => loaded++; f.src = '{asks}'; document.body.append(f) }}"
        ),
    );
    browser.until(&page, "loaded", "2");
    browser.run(&page, "frames[1].postMessage('ask', '*')");
    browser.until(&page, "window.heard", "2,true");
    // Focus moves from the first frame to the page when the second one asks for it.
    browser.run(&page, "document.querySelector('iframe').focus()");
    browser.until(&page, "document.activeElement.localName", "iframe");
    browser.run(&page, "frames[1].postMessage('focus', '*')");
    browser.until(&page, "document.activeElement.localName", "body");

    // A pop-up of another site.
    let popup = browser.popup(&page, &browser.other("/popup"), "popup");
    browser.run(
        &popup,
        "document.body.append(document.createElement('iframe'))",
    );
    browser.until(&page, "popup.length", "1");
}

/// The cut reaches the pages that the tab had discarded before it, too.
fn discarded_before_the_cut(
    browser: &Browser,
    multiprocess: bool,
    content_processes: impl Fn() -> usize,
) {
    let opener = browser.tab(browser.one("/opener"));
    browser.run(&opener, "window.name = 'o'");
    // Go on to two more pages, so that the page before them is discarded.
    let two_more = |webview: &WebView| {
        for path in ["/next", "/last"] {
            let url = browser.one(path);
            browser.run(webview, &format!("location.href = '{url}'"));
            browser.shows(webview, &url);
        }
    };

    // An empty page that the opener asked for would be made in the opener's event loop.
    let popup = browser.popup(&opener, &browser.one("/popup"), "p");
    let blank = Url::parse("about:blank").unwrap();
    browser.run(&opener, "p.location = 'about:blank'");
    browser.shows(&popup, &blank);
    two_more(&popup);
    browser.types(&popup, &browser.other("/typed"));
    let before = content_processes();
    popup.go_back(3);
    browser.shows(&popup, &blank);
    if multiprocess {
        assert_eq!(content_processes(), before + 1);
    }
    // It is of no site any more, so that its process asks for nothing that it does not hold.
    assert_eq!(browser.ask(&popup, "self.origin"), "null");
    // The name finds nothing, so that a new tab is opened.
    browser.opens(&popup, "open('', 'o')");

    // What a form sent is not sent again: the person is told, also after the cut (issue #926).
    let (form, answer) = browser.sends_a_form(&opener);
    two_more(&form);
    browser.types(&form, &browser.other("/typed"));
    form.go_back(3);
    browser.shows_notice(&form, &answer);
    assert_eq!(browser.requests("POST /answer"), 1);
    assert_eq!(browser.requests("GET /answer"), 0);
}

/// The cut leaves a notice about a form what its button needs.
fn notice_before_the_cut(browser: &Browser) {
    let opener = browser.tab(browser.one("/opener"));
    let (form, answer) = browser.sends_a_form(&opener);
    let two_more = || {
        for path in ["/next", "/last"] {
            browser.types(&form, &browser.one(path));
        }
    };

    // The notice is made while the tab has its ties, and then discarded in its turn.
    two_more();
    form.go_back(2);
    browser.shows_notice(&form, &answer);
    two_more();
    browser.types(&form, &browser.other("/typed"));
    form.go_back(3);
    browser.shows_notice(&form, &answer);
    assert_eq!(browser.requests("POST /answer"), 1);

    // A press counts only after the notice has been shown for a second.
    browser.run(&form, "document.querySelector('button').focus()");
    browser.wait(Duration::from_millis(1500));
    for state in [KeyState::Down, KeyState::Up] {
        form.notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
            state,
            Key::Named(NamedKey::Enter),
        )));
    }
    browser.servo_test.spin_for(
        || "the form to be sent again".to_owned(),
        || browser.requests("POST /answer") + browser.requests("GET /answer") < 2,
    );
    browser.wait(Duration::from_secs(1));
    assert_eq!(browser.requests("POST /answer"), 2);
    assert_eq!(browser.requests("GET /answer"), 0);
}

fn keeps_and_cuts(browser: &Browser) {
    let opener = browser.tab(browser.one("/opener"));

    // An address of the same site, and a link and a form in the page, keep the ties.
    let kept = browser.popup(&opener, &browser.one("/popup"), "kept");
    browser.types(&kept, &browser.one("/typed-same"));
    assert_eq!(browser.ask(&kept, "window.name"), "kept");
    browser.handle_works(&opener, "kept", &kept);
    let linked = browser.other("/linked");
    browser.run(
        &kept,
        &format!(
            "const a = document.createElement('a'); a.href = '{linked}'; \
             document.body.append(a); a.click()"
        ),
    );
    browser.shows(&kept, &linked);
    assert_eq!(browser.ask(&kept, "window.opener !== null"), "true");
    assert_eq!(browser.ask(&opener, "kept.closed"), "false");
    let posted = browser.one("/form");
    browser.run(
        &kept,
        &format!(
            "const f = document.createElement('form'); f.action = '{posted}'; \
             f.method = 'post'; document.body.append(f); f.submit()"
        ),
    );
    browser.shows(&kept, &posted);
    assert_eq!(browser.ask(&kept, "window.opener !== null"), "true");
    assert_eq!(browser.ask(&opener, "kept.closed"), "false");

    // An address of another site cuts them, in both directions, also for what the tab opened.
    let cut = browser.popup(&opener, &browser.one("/popup"), "cut");
    let child = browser.popup(&cut, &browser.one("/child"), "child");
    browser.types(&cut, &browser.other("/typed"));
    browser.has_no_opener(&cut);
    browser.handle_is_of_no_use(&opener, "cut", &cut);
    assert_eq!(browser.ask(&child, "window.opener === null"), "true");
    // The name finds nothing, so that a new tab is opened.
    browser.opens(
        &opener,
        &format!("open('{}', 'cut')", browser.one("/by-name")),
    );

    // Reload, and going back to the page before, bring no tie back.
    cut.reload();
    browser.wait(Duration::from_secs(1));
    browser.has_no_opener(&cut);
    cut.go_back(1);
    browser.shows(&cut, &browser.one("/popup"));
    browser.has_no_opener(&cut);
    browser.handle_is_of_no_use(&opener, "cut", &cut);
    cut.go_forward(1);
    browser.shows(&cut, &browser.other("/typed"));
    browser.has_no_opener(&cut);
}

fn openers_and_empty_pages(
    browser: &Browser,
    multiprocess: bool,
    content_processes: impl Fn() -> usize,
) {
    let opener = browser.tab(browser.one("/opener"));

    // The person sends the opener away.
    let second = browser.tab(browser.one("/second"));
    let left_behind = browser.popup(&second, &browser.one("/popup"), "left");
    browser.types(&second, &browser.other("/typed"));
    assert_eq!(browser.ask(&left_behind, "window.opener === null"), "true");

    // An empty pop-up is of the site of the page that made it.
    let empty = browser.opens(&opener, "window.empty = open('', 'empty')");
    browser.types(&empty, &browser.one("/from-empty"));
    browser.handle_works(&opener, "empty", &empty);
    let empty = browser.opens(&opener, "window.blank = open('', 'blank')");
    browser.types(&empty, &browser.other("/from-blank"));
    browser.has_no_opener(&empty);
    assert_eq!(browser.ask(&opener, "blank.closed"), "true");

    // The address is of the opener's site, and another one than the pop-up shows. The page is
    // not made in the opener's process.
    let third = browser.tab(browser.other("/third"));
    let away = browser.popup(&third, &browser.one("/popup"), "away");
    let before = content_processes();
    browser.types(&away, &browser.other("/home"));
    if multiprocess {
        assert_eq!(content_processes(), before + 1);
    }
    browser.has_no_opener(&away);
    assert_eq!(browser.ask(&third, "away.closed"), "true");
}

fn late_ties(browser: &Browser, multiprocess: bool, content_processes: impl Fn() -> usize) {
    // A tab that gets a tie only while the new page is on its way.
    let late = browser.tab(browser.one("/late"));
    let slow = browser.other("/slow");
    late.load(slow.clone());
    let count = browser.opened.borrow().len();
    late.evaluate_javascript(
        format!("window.child = open('{}')", browser.one("/child")),
        |_| {},
    );
    browser.servo_test.spin_for(
        || "a tab from a page that is being left".to_owned(),
        || browser.opened.borrow().len() == count,
    );
    let child = browser.opened.borrow()[count].clone();
    browser.shows(&late, &slow);
    browser.shows(&child, &browser.one("/child"));
    assert_eq!(browser.ask(&child, "window.opener === null"), "true");

    // The same, with a page of the new page's own site: it is not made in the new page's event
    // loop, which the cut would then hit.
    let later = browser.tab(browser.one("/later"));
    let before = content_processes();
    later.load(slow.clone());
    let count = browser.opened.borrow().len();
    later.evaluate_javascript(
        format!("window.child = open('{}')", browser.other("/child")),
        |_| {},
    );
    browser.servo_test.spin_for(
        || "a tab from a page that is being left".to_owned(),
        || browser.opened.borrow().len() == count,
    );
    let child = browser.opened.borrow()[count].clone();
    browser.shows(&later, &slow);
    browser.shows(&child, &browser.other("/child"));
    assert_eq!(
        browser.ask(
            &later,
            "[window.closed, window.top === window, window.opener === null]"
        ),
        "false,true,true"
    );
    assert_eq!(browser.ask(&child, "window.opener === null"), "true");
    if multiprocess {
        // One for the new page, and one for the child, which is of the same site.
        assert_eq!(content_processes(), before + 2);
    }
}

/// A page that has been left opens no tab with `script`. With `frame_opens_one_before`, the
/// frame that the script asks is seen to open a tab while the page is still shown.
fn left_page_opens_no_tab(browser: &Browser, script: &str, frame_opens_one_before: bool) {
    let slow = browser.other("/slow");
    let left = browser.tab(browser.one("/left"));
    // The frame has its own page before the tab leaves: it is then the frame's current page, and
    // only the page around it says that it has been left.
    browser.run(
        &left,
        "const f = document.createElement('iframe'); f.src = '/opens'; document.body.append(f)",
    );
    browser.until(
        &left,
        "frames[0].document && frames[0].document.body && frames[0].document.body.textContent",
        "page",
    );
    if frame_opens_one_before {
        browser.opens(
            &left,
            "frames[0].dispatchEvent(new CustomEvent('open', { detail: 'before' }))",
        );
    }
    let count = browser.opened.borrow().len();
    left.load(slow.clone());
    left.evaluate_javascript(
        format!("const end = Date.now() + 6000; while (Date.now() < end) {{}} {script}"),
        |_| {},
    );
    browser.shows(&left, &slow);
    browser.wait(Duration::from_secs(5));
    assert_eq!(browser.opened.borrow().len(), count, "{script}");
}

fn saved_openers_and_history(browser: &Browser) {
    let opener = browser.tab(browser.one("/opener"));

    // A `window.opener` that a page of another site kept is cut too, also while that page is
    // too busy to have been told.
    let fifth = browser.tab(browser.one("/fifth"));
    let keeper = browser.popup(&fifth, &browser.other("/keeper"), "keeper");
    browser.run(
        &keeper,
        "window.saved = window.opener; setTimeout(() => { \
         const end = Date.now() + 6000; while (Date.now() < end) {} \
         window.seen = saved.length }, 0)",
    );
    browser.wait(Duration::from_millis(500));
    browser.types(&fifth, &browser.other("/typed"));
    browser.run(
        &fifth,
        "document.body.append(document.createElement('iframe'))",
    );
    browser.until(&keeper, "window.seen", "0");
    assert_eq!(
        browser.ask(&keeper, "[saved.closed, saved.length]"),
        "true,0"
    );

    // After a cut the tab has no ties left: the next address of another site keeps its pages.
    let once = browser.popup(&opener, &browser.one("/popup"), "once");
    browser.types(&once, &browser.other("/between"));
    browser.types(&once, &browser.one("/onwards"));
    once.go_back(1);
    browser.shows(&once, &browser.other("/between"));
    assert_eq!(browser.requests("GET /between"), 1);

    // What a form sent is not sent again by going back to its answer.
    let fourth = browser.tab(browser.one("/fourth"));
    let form = browser.opens(&fourth, "window.form = open('', 'form')");
    let answer = browser.one("/answer");
    browser.run(
        &fourth,
        &format!(
            "const f = document.createElement('form'); f.action = '{answer}'; \
             f.method = 'post'; f.target = 'form'; document.body.append(f); f.submit()"
        ),
    );
    browser.shows(&form, &answer);
    browser.types(&form, &browser.other("/typed"));
    form.go_back(1);
    browser.shows_notice(&form, &answer);
    assert_eq!(browser.requests("POST /answer"), 1);
    assert_eq!(browser.requests("GET /answer"), 0);

    // A tab with no ties keeps its pages for going back, as before.
    let alone = browser.tab(browser.one("/alone"));
    browser.types(&alone, &browser.other("/typed"));
    // A frame of the page's own origin is in the page's event loop.
    browser.run(
        &alone,
        "const f = document.createElement('iframe'); f.src = '/frame'; document.body.append(f)",
    );
    browser.until(
        &alone,
        "frames[0].document && frames[0].document.body && frames[0].document.body.textContent",
        "page",
    );
    alone.go_back(1);
    browser.shows(&alone, &browser.one("/alone"));
    assert_eq!(browser.requests("GET /alone"), 1);
}
