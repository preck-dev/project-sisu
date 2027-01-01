// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A `blob:` URL that a frame of `b.localhost` makes is its site's below the same site in the
//! address field only (issue #2390). `a.localhost` and `c.localhost` embed `b.localhost`.
//! A new tab that such a frame opens at the URL shows it, as a page that is still below that site.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server, replace_host_table};
use servo::{
    CreateNewWebViewRequest, LoadStatus, MouseButton, WebView, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{ServoTest, click_at_point};
use crate::{page_limit, spin_for_at_most};

tests![
    test_blob_urls_are_apart_by_the_site_in_the_address_field_in_one_process,
    test_blob_urls_are_apart_by_the_site_in_the_address_field_in_several_processes,
    test_blob_urls_of_excepted_sites_are_their_sites_own_in_one_process,
    test_blob_urls_of_excepted_sites_are_their_sites_own_in_several_processes,
    test_private_blob_urls_are_apart_despite_exceptions_in_several_processes,
    test_a_tab_opened_at_a_frames_blob_url_shows_it_in_one_process,
    test_a_tab_opened_at_a_frames_blob_url_shows_it_in_several_processes,
    test_a_private_tab_opened_at_a_frames_blob_url_shows_it_in_several_processes,
    test_a_middle_click_on_a_frames_blob_link_shows_it_in_one_process,
    test_a_middle_click_on_a_frames_blob_link_shows_it_in_several_processes,
    test_a_tab_at_a_frames_blob_url_waits_for_it_in_several_processes,
];

/// The page of a tab: a frame of `b.localhost` at the path that the query says.
const TOP: &str = "<!DOCTYPE html><body><script>
const iframe = document.createElement('iframe');
iframe.src = new URL(decodeURIComponent(location.search.slice(1)), `http://b.localhost:${location.port}`);
document.body.append(iframe);
</script>";

/// Makes URLs in every way, reads each itself, and says the address of two of them.
const MAKE: &str = "<!DOCTYPE html><body><script>
const say = (what) => fetch(`/seen?${what}`);
const read = async (url, window = self) => {
  try { return await (await window.fetch(url)).text(); } catch (error) { return 'refused'; }
};
(async () => {
  const blob = new Blob(['made']);
  const url = URL.createObjectURL(blob);
  const slice = URL.createObjectURL(blob.slice(1));
  say(`own-${await read(url)}-${await read(slice)}`);
  const code = `fetch('${url}').then((r) => r.text()).then(postMessage, () => postMessage('refused'))`;
  const worker = new Worker(URL.createObjectURL(new Blob([code], {type: 'text/javascript'})));
  worker.onmessage = (event) => say(`worker-${event.data}`);
  const blank = document.createElement('iframe');
  document.body.append(blank);
  const inner = blank.contentWindow;
  say(`blank-${await read(inner.URL.createObjectURL(new inner.Blob(['blank'])), inner)}`);
  onmessage = (event) => say(`navigated-${event.data}`);
  const page = document.createElement('iframe');
  page.src = URL.createObjectURL(new Blob(
    [`<script>parent.postMessage('page', '*')</scr` + `ipt>`], {type: 'text/html'}));
  document.body.append(page);
  say(`url-${encodeURIComponent(url)}`);
  say(`slice-${encodeURIComponent(slice)}`);
})().catch((error) => say(`failed-${error.name}`));
</script>";

/// Reads the URL that the query names, and says under the query's name what came.
const READ: &str = "<!DOCTYPE html><body><script>
const query = new URLSearchParams(location.search);
fetch(query.get('url'))
  .then((response) => response.text(), () => 'refused')
  .then((text) => fetch(`/seen?${query.get('name')}-${text}`));
</script>";

/// Revokes the URL that the query names, and says so under the query's name.
const REVOKE: &str = "<!DOCTYPE html><body><script>
const query = new URLSearchParams(location.search);
URL.revokeObjectURL(query.get('url'));
fetch(`/seen?${query.get('name')}-done`);
</script>";

/// What the site has in a tab of its own.
const KEEP: &str = "<!DOCTYPE html><body><script>
localStorage.setItem('mine', 'kept');
document.cookie = 'mine=kept; path=/';
fetch(`/seen?keep-${localStorage.getItem('mine')}-${document.cookie}`);
</script>";

/// Makes a page as a `blob:` and opens it in a new tab, as the query says: `how` it is opened.
/// The page says what it has, and loads itself once more.
const OPEN: &str = "<!DOCTYPE html><body><script>
const query = new URLSearchParams(location.search);
const how = query.get('how');
// So much is still on its way to the file manager when the URL below is made.
const before = Number(query.get('mb'));
if (before) URL.createObjectURL(new Blob([new Uint8Array(before << 20)]));
const say = (what) => fetch(`/seen?${what}`);
const html = `<title>shown</title><script>
(async () => {
  const again = window.name === 'again';
  window.name = 'again';
  const read = await fetch(location.href).then((r) => r.text()).then(() => 'read', () => 'refused');
  let shared = 'starts';
  try { new SharedWorker('${location.origin}/shared.js'); } catch (error) { shared = error.name; }
  await fetch('${location.origin}/seen?${how}_' + (again ? 'again' : 'first') + '-' + [
    window.opener === null, read, localStorage.getItem('mine'), document.cookie || 'none', shared,
  ].join('-'));
  if (!again) location.reload();
})();
</scr` + `ipt>`;
const url = URL.createObjectURL(new Blob([html], {type: 'text/html'}));
say(`${how}_url-${encodeURIComponent(url)}`);
if (how === 'window') {
  say(`${how}_handle-${window.open(url) === null}`);
} else {
  const link = document.createElement('a');
  Object.assign(link, {href: url, target: '_blank', rel: 'opener'});
  document.body.append(link);
  if (how === 'middle') {
    // All of the frame, for the test to press on.
    link.style = 'position: fixed; inset: 0';
    link.textContent = 'here';
    requestAnimationFrame(() => requestAnimationFrame(() => say('middle_ready')));
  } else {
    link.click();
  }
}
</script>";

/// Makes a page as a `blob:` in a tab of its own.
const OWN: &str = "<!DOCTYPE html><body><script>
const html = '<title>shown</title>';
const url = URL.createObjectURL(new Blob([html], {type: 'text/html'}));
fetch(`/seen?tabs_url-${encodeURIComponent(url)}`);
</script>";

/// Opens the URL that the query names in a new tab.
const OPEN_URL: &str = "<!DOCTYPE html><body><script>
window.open(new URLSearchParams(location.search).get('url'));
</script>";

/// What the page at a frame's `blob:` URL says in a new tab: no tie to the opener, the URL
/// readable by the page itself, and nothing that the site has in a tab of its own.
const ALONE: &str = "true-read--none-SecurityError";

/// The tabs that pages open.
struct Opens {
    rendering_context: Rc<dyn servo::RenderingContext>,
    opened: RefCell<Vec<WebView>>,
}

impl WebViewDelegate for Opens {
    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        let tab = request
            .builder(self.rendering_context.clone())
            .delegate(parent.delegate())
            .build();
        self.opened.borrow_mut().push(tab);
    }
}

struct Sites {
    opens: Rc<Opens>,
    servo_test: ServoTest,
    _server: Server,
    url: Url,
    said: Arc<Mutex<Vec<String>>>,
    private: bool,
    tabs: Vec<WebView>,
}

impl Sites {
    fn start(multiprocess: bool, allowed_sites: &str, private: bool) -> Sites {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = multiprocess;
            let mut preferences = servo::Preferences::default();
            preferences.network_proxy_mode = "none".into();
            preferences.dom_sharedworker_enabled = true;
            preferences.network_cookies_third_party_allowed_sites = allowed_sites
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            builder.opts(opts).preferences(preferences)
        });
        replace_host_table(HashMap::from(
            ["a.localhost", "b.localhost", "c.localhost"]
                .map(|host| (host.to_owned(), "127.0.0.1".parse().unwrap())),
        ));

        let said = Arc::new(Mutex::new(Vec::new()));
        let received = said.clone();
        let (server, url) = make_server(
            move |request: HyperRequest<Incoming>,
                  response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
                if request.uri().path() == "/seen" {
                    let what = request.uri().query().unwrap_or_default().to_owned();
                    received.lock().unwrap().push(what);
                }
                let body = match request.uri().path() {
                    "/top" => TOP,
                    "/make" => MAKE,
                    "/read" => READ,
                    "/revoke" => REVOKE,
                    "/keep" => KEEP,
                    "/open" => OPEN,
                    "/openurl" => OPEN_URL,
                    "/own" => OWN,
                    _ => "",
                };
                response
                    .headers_mut()
                    .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html"));
                *response.body_mut() = make_body(body.as_bytes().to_vec());
            },
        );
        let opens = Rc::new(Opens {
            rendering_context: servo_test.rendering_context.clone(),
            opened: RefCell::default(),
        });
        Sites {
            opens,
            servo_test,
            _server: server,
            url: url.url().into_url(),
            said,
            private,
            tabs: Vec::new(),
        }
    }

    fn open(&mut self, host: &str, path: &str, query: Option<&str>) {
        let mut address = self.url.clone();
        address.set_host(Some(host)).unwrap();
        address.set_path(path);
        address.set_query(query);
        let tab = WebViewBuilder::new(
            self.servo_test.servo(),
            self.servo_test.rendering_context.clone(),
        )
        .url(address)
        .private(self.private)
        .delegate(self.opens.clone())
        .build();
        self.tabs.push(tab);
    }

    /// A tab of `host`: with `b.localhost` framed, unless it is `b.localhost` itself.
    fn visit(&mut self, host: &str, path: &str) {
        if host == "b.localhost" {
            let (path, query) = path.split_once('?').unwrap_or((path, ""));
            self.open(host, path, Some(query));
        } else {
            let framed: String = url::form_urlencoded::byte_serialize(path.as_bytes()).collect();
            self.open(host, "/top", Some(&framed));
        }
    }

    /// Presses the middle button on the last tab's frame until a new tab is asked for: there is
    /// no telling when the frame is there to be pressed on.
    fn middle_click_until_a_tab_opens(&self) {
        let before = self.opens.opened.borrow().len();
        let tab = self.tabs.last().expect("a tab to press on");
        let pressed = Cell::new(Instant::now());
        spin_for_at_most(&self.servo_test, Duration::from_secs(5), || {
            let waiting = self.opens.opened.borrow().len() == before;
            if waiting && pressed.get().elapsed() >= Duration::from_millis(100) {
                click_at_point(tab, DevicePoint::new(50., 50.), MouseButton::Auxiliary);
                pressed.set(Instant::now());
            }
            waiting
        });
    }

    fn forget_what_was_said(&self) {
        self.said.lock().unwrap().clear();
    }

    /// Waits for what a page says that begins with `what`, and returns the rest.
    fn said(&self, what: &str) -> String {
        let found = || {
            let said = self.said.lock().unwrap();
            said.iter()
                .find_map(|said| said.strip_prefix(what).map(str::to_owned))
        };
        let limit = page_limit(Duration::from_secs(20));
        spin_for_at_most(&self.servo_test, limit, || found().is_none());
        found().unwrap_or_else(|| panic!("nothing said of {what}: {:?}", self.said.lock().unwrap()))
    }

    /// What a tab of `host` reads at `url`, which is still written for a query.
    fn read(&mut self, host: &str, name: &str, url: &str) -> String {
        self.visit(host, &format!("/read?name={name}&url={url}"));
        self.said(&format!("{name}-"))
    }

    /// Whether the tab that is opened at a `blob:` URL next, by what `open` does, shows it.
    fn shows(&mut self, open: impl FnOnce(&mut Self)) -> bool {
        let before = self.opens.opened.borrow().len();
        open(self);
        let loaded = || {
            self.opens.opened.borrow().get(before).is_some_and(|tab| {
                tab.url().is_some_and(|url| url.scheme() == "blob") &&
                    tab.load_status() == LoadStatus::Complete
            })
        };
        let limit = page_limit(Duration::from_secs(20));
        spin_for_at_most(&self.servo_test, limit, || !loaded());
        assert!(loaded(), "no new tab has loaded");
        let title = self.opens.opened.borrow()[before].page_title();
        title.as_deref() == Some("shown")
    }

    /// A tab of `host` revokes `url`, and is done with it when this returns.
    fn revoke(&mut self, host: &str, name: &str, url: &str) {
        self.visit(host, &format!("/revoke?name={name}&url={url}"));
        assert_eq!(self.said(&format!("{name}-")), "done");
    }
}

/// The tabs that pages opened hold the delegate that holds them: Servo would never be shut down.
impl Drop for Sites {
    fn drop(&mut self) {
        self.opens.opened.borrow_mut().clear();
    }
}

fn make_in(sites: &mut Sites, host: &str) -> (String, String) {
    sites.visit(host, "/make");
    assert_eq!(sites.said("own-"), "made-ade");
    assert_eq!(sites.said("worker-"), "made");
    assert_eq!(sites.said("blank-"), "blank");
    assert_eq!(sites.said("navigated-"), "page");
    (sites.said("url-"), sites.said("slice-"))
}

fn test_blob_urls_are_apart_by_the_site_in_the_address_field(multiprocess: bool) {
    let mut sites = Sites::start(multiprocess, "", false);
    let (url, slice) = make_in(&mut sites, "a.localhost");
    // Another tab with the same site in the address field.
    assert_eq!(sites.read("a.localhost", "same", &url), "made");
    assert_eq!(sites.read("c.localhost", "other", &url), "refused");
    assert_eq!(sites.read("c.localhost", "otherslice", &slice), "refused");
    // The site in a tab of its own.
    assert_eq!(sites.read("b.localhost", "own_tab", &url), "refused");
    // Who cannot read a URL cannot revoke it.
    sites.revoke("c.localhost", "revoke_other", &url);
    sites.revoke("b.localhost", "revoke_own_tab", &url);
    assert_eq!(sites.read("a.localhost", "kept", &url), "made");
    sites.revoke("a.localhost", "revoke_same", &url);
    assert_eq!(sites.read("a.localhost", "gone", &url), "refused");
}

fn test_blob_urls_of_excepted_sites_are_their_sites_own(multiprocess: bool) {
    let mut sites = Sites::start(multiprocess, "a.localhost c.localhost", false);
    let (url, slice) = make_in(&mut sites, "a.localhost");
    assert_eq!(sites.read("c.localhost", "other", &url), "made");
    assert_eq!(sites.read("c.localhost", "otherslice", &slice), "ade");
    assert_eq!(sites.read("b.localhost", "own_tab", &url), "made");
}

fn test_private_blob_urls_are_apart_despite_exceptions_in_several_processes() {
    let mut sites = Sites::start(true, "a.localhost c.localhost", true);
    let (url, _) = make_in(&mut sites, "a.localhost");
    assert_eq!(sites.read("a.localhost", "same", &url), "made");
    assert_eq!(sites.read("c.localhost", "other", &url), "refused");
    assert_eq!(sites.read("b.localhost", "own_tab", &url), "refused");
}

fn test_a_tab_opened_at_a_frames_blob_url_shows_it(multiprocess: bool, private: bool) {
    let mut sites = Sites::start(multiprocess, "", private);
    sites.visit("b.localhost", "/keep");
    assert_eq!(sites.said("keep-"), "kept-mine=kept");

    // No tie, and nothing of the site's, also after a reload.
    for how in ["window", "link"] {
        assert!(sites.shows(|sites| sites.visit("a.localhost", &format!("/open?how={how}"))));
        assert_eq!(sites.said(&format!("{how}_first-")), ALONE);
        assert_eq!(sites.said(&format!("{how}_again-")), ALONE);
    }
    assert_eq!(sites.said("window_handle-"), "true");

    let url = sites.said("window_url-");
    let open = format!("/openurl?url={url}");
    let (path, query) = open.split_once('?').unwrap();
    // The page of the tab may open what its frame made: the page that it gets is alone all the
    // same.
    sites.forget_what_was_said();
    assert!(sites.shows(|sites| sites.open("a.localhost", path, Some(query))));
    assert_eq!(sites.said("window_first-"), ALONE);
    // The site in a tab of its own is not below the site where its frame made it.
    assert!(!sites.shows(|sites| sites.open("b.localhost", path, Some(query))));
    // A frame of another site, also of the one in the address field.
    let port = sites.url.port().unwrap();
    for other in ["a.localhost", "c.localhost"] {
        let address = format!("http://{other}:{port}{open}");
        assert!(
            !sites.shows(|sites| sites.visit("a.localhost", &address)),
            "{other}"
        );
    }
    // The site's frame below another tab, and a tab of another site.
    assert!(!sites.shows(|sites| sites.visit("c.localhost", &open)));
    assert!(!sites.shows(|sites| sites.open("c.localhost", path, Some(query))));
    // What a page made in a tab of its own opens as ever, also from a frame of another site.
    sites.open("a.localhost", "/own", None);
    let url = sites.said("tabs_url-");
    let open = format!("http://b.localhost:{port}/openurl?url={url}");
    assert!(sites.shows(|sites| sites.visit("a.localhost", &open)));
}

/// A middle click, which the engine makes a tab of its own for.
fn test_a_middle_click_on_a_frames_blob_link_shows_it(multiprocess: bool) {
    let mut sites = Sites::start(multiprocess, "", false);
    assert!(sites.shows(|sites| {
        sites.visit("a.localhost", "/open?how=middle");
        sites.said("middle_ready");
        sites.middle_click_until_a_tab_opens();
    }));
    assert_eq!(sites.said("middle_first-"), ALONE);
}

fn test_a_middle_click_on_a_frames_blob_link_shows_it_in_one_process() {
    test_a_middle_click_on_a_frames_blob_link_shows_it(false);
}

fn test_a_middle_click_on_a_frames_blob_link_shows_it_in_several_processes() {
    test_a_middle_click_on_a_frames_blob_link_shows_it(true);
}

/// A large `blob:` that the frame made just before is still on its way to the file manager.
fn test_a_tab_at_a_frames_blob_url_waits_for_it_in_several_processes() {
    let mut sites = Sites::start(true, "", false);
    assert!(sites.shows(|sites| sites.visit("a.localhost", "/open?how=window&mb=64")));
    assert_eq!(sites.said("window_first-"), ALONE);
}

fn test_a_tab_opened_at_a_frames_blob_url_shows_it_in_one_process() {
    test_a_tab_opened_at_a_frames_blob_url_shows_it(false, false);
}

fn test_a_tab_opened_at_a_frames_blob_url_shows_it_in_several_processes() {
    test_a_tab_opened_at_a_frames_blob_url_shows_it(true, false);
}

fn test_a_private_tab_opened_at_a_frames_blob_url_shows_it_in_several_processes() {
    test_a_tab_opened_at_a_frames_blob_url_shows_it(true, true);
}

fn test_blob_urls_are_apart_by_the_site_in_the_address_field_in_one_process() {
    test_blob_urls_are_apart_by_the_site_in_the_address_field(false);
}

fn test_blob_urls_are_apart_by_the_site_in_the_address_field_in_several_processes() {
    test_blob_urls_are_apart_by_the_site_in_the_address_field(true);
}

fn test_blob_urls_of_excepted_sites_are_their_sites_own_in_one_process() {
    test_blob_urls_of_excepted_sites_are_their_sites_own(false);
}

fn test_blob_urls_of_excepted_sites_are_their_sites_own_in_several_processes() {
    test_blob_urls_of_excepted_sites_are_their_sites_own(true);
}
