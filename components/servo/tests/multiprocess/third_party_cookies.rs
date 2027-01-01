// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A site that is embedded in another one gets and sets no cookies (issue #2390). Three sites:
//! `a.localhost` is in the address field and embeds `b.localhost`, which embeds `a.localhost` again, and
//! `c.localhost` redirects to `b.localhost`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http::header::{self, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse, StatusCode};
use net::test_util::{Server, make_body, make_server, replace_host_table};
use servo::{
    CreateNewWebViewRequest, LoadStatus, RenderingContext, WebView, WebViewBuilder, WebViewDelegate,
};
use servo_config::opts;
use url::Url;

use crate::common::ServoTest;
use crate::{page_limit, spin_for_at_most};

tests![
    test_an_embedded_site_has_no_cookies_in_one_process,
    test_an_embedded_site_has_no_cookies_in_several_processes,
    test_a_private_page_always_refuses_in_one_process,
    test_a_private_page_always_refuses_in_several_processes,
    test_an_excepted_site_lets_what_it_embeds_have_cookies_in_one_process,
    test_an_excepted_site_lets_what_it_embeds_have_cookies_in_several_processes,
    test_the_ways_a_page_comes_into_being_in_one_process,
    test_the_ways_a_page_comes_into_being_in_several_processes,
];

/// The page of a tab that makes pages without loading them and frames its own site sandboxed.
const WAYS: &str = "<!DOCTYPE html><body><script>
const port = location.port;
const site = `http://a.localhost:${port}`;
window.open().fetch(`${site}/popup-fetch`);
for (let i = 0; i < 20; i++) {
  const blank = document.createElement('iframe');
  document.body.append(blank);
  blank.contentWindow.fetch(`${site}/blank-${i}`);
}
const sandboxed = document.createElement('iframe');
sandboxed.sandbox = 'allow-scripts';
sandboxed.src = '/sandboxed';
document.body.append(sandboxed);
</script>";

/// The page of the tab. It embeds `b.localhost`, shows a picture of it and frames its own site.
const TOP: &str = "<!DOCTYPE html><body><script>
const port = location.port;
document.cookie = 'top=1';
const frame = (src) => {
  const iframe = document.createElement('iframe');
  iframe.src = src;
  document.body.append(iframe);
};
frame(`http://b.localhost:${port}/embedded`);
frame('/same');
new Image().src = `http://b.localhost:${port}/picture`;
</script>";

/// The frame of `b.localhost`: every way to ask for a cookie. It sends what it saw to `/seen`.
const EMBEDDED: &str = "<!DOCTYPE html><body><script>
const port = location.port;
const say = (what) => fetch(`http://a.localhost:${port}/seen?${what}`, {mode: 'no-cors'});
document.cookie = 'script=1';
(async () => {
  say(`document-[${document.cookie}]`);
  await cookieStore.set('store', '1');
  say(`store-${(await cookieStore.getAll()).length}-${await cookieStore.get('b')}`);
  await (await fetch('/fetched')).text();
  await (await fetch('/redirect')).text();
  // With several processes an opaque answer of the type HTML is refused (ORB), and the fetch
  // fails. The requests are what the test reads.
  await fetch(`http://c.localhost:${port}/away`, {mode: 'no-cors', credentials: 'include'})
    .catch(() => {});
  try { new WebSocket(`ws://b.localhost:${port}/socket`); } catch (error) {}
  new Worker('/worker.js').onmessage = () => say('done-worker');
  const iframe = document.createElement('iframe');
  iframe.src = `http://a.localhost:${port}/deep`;
  document.body.append(iframe);
})();
</script>";

/// Waits for the load of `tab` to end. A request that has reached the server says nothing of its
/// answer yet: the next load would cancel it, and the cookie that it sets would be lost.
fn wait_for_the_load(servo_test: &ServoTest, tab: &WebView) {
    let limit = page_limit(Duration::from_secs(10));
    let timed_out = spin_for_at_most(servo_test, limit, || {
        tab.load_status() != LoadStatus::Complete
    });
    assert!(!timed_out, "the page did not load");
}

/// The requests that the three sites got: the host, the path and the cookies.
struct Sites {
    _server: Server,
    url: Url,
    asked: Arc<Mutex<Vec<(String, String, String)>>>,
}

impl Sites {
    fn at(&self, host: &str, path: &str) -> Url {
        let mut address = self.url.clone();
        address.set_host(Some(host)).unwrap();
        address.join(path).unwrap()
    }

    /// Waits for a request for `path` and gives its cookies. Forgets the request.
    fn cookies_of(&self, servo_test: &ServoTest, host: &str, path: &str) -> String {
        let found = || {
            self.asked
                .lock()
                .unwrap()
                .iter()
                .position(|(asked_host, asked, _)| asked_host == host && asked == path)
        };
        let limit = page_limit(Duration::from_secs(10));
        spin_for_at_most(servo_test, limit, || found().is_none());
        let place = found().unwrap_or_else(|| {
            panic!(
                "no request for {host}{path}: {:?}",
                self.asked.lock().unwrap()
            )
        });
        self.asked.lock().unwrap().remove(place).2
    }

    /// Waits for what a page sends to `/seen` and begins with `what`.
    fn said(&self, servo_test: &ServoTest, what: &str) -> String {
        let found = || {
            self.asked.lock().unwrap().iter().find_map(|(_, path, _)| {
                let said = path.strip_prefix("/seen?")?;
                said.starts_with(what).then(|| said.to_owned())
            })
        };
        let limit = page_limit(Duration::from_secs(10));
        spin_for_at_most(servo_test, limit, || found().is_none());
        found()
            .unwrap_or_else(|| panic!("nothing said of {what}: {:?}", self.asked.lock().unwrap()))
    }
}

fn start(multiprocess: bool, allowed_sites: &str, blocked: bool) -> (ServoTest, Sites) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.network_cookies_third_party_allowed_sites = allowed_sites
            .split_terminator(',')
            .map(str::to_owned)
            .collect();
        preferences.network_cookies_third_party_blocked = blocked;
        builder.opts(opts).preferences(preferences)
    });
    replace_host_table(HashMap::from(
        ["a.localhost", "b.localhost", "c.localhost"]
            .map(|host| (host.to_owned(), "127.0.0.1".parse().unwrap())),
    ));

    let asked = Arc::new(Mutex::new(Vec::new()));
    let received = asked.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let header = |name| {
                request
                    .headers()
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or_default()
                    .to_owned()
            };
            let address = header(header::HOST);
            let (host, port) = address.rsplit_once(':').unwrap_or_default();
            let path = request.uri().path();
            received.lock().unwrap().push((
                host.to_owned(),
                request
                    .uri()
                    .path_and_query()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                header(header::COOKIE),
            ));

            let mut content_type = "text/html";
            let body = match path {
                "/top" => TOP,
                "/embedded" => EMBEDDED,
                "/ways" => WAYS,
                "/sandboxed" => "<!DOCTYPE html><iframe src=\"/inner\"></iframe>",
                // The frame around `/header` does not sandbox it: its own header does, below.
                "/framed" => "<!DOCTYPE html><iframe src=\"/header\"></iframe>",
                "/header" => "<!DOCTYPE html><iframe src=\"/below-a-frame\"></iframe>",
                "/header-tab" => "<!DOCTYPE html><iframe src=\"/below-the-tab\"></iframe>",
                "/worker.js" => {
                    content_type = "text/javascript";
                    "fetch('/from-worker').then(() => postMessage(0));"
                },
                _ => "",
            };
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            if path.starts_with("/header") {
                headers.insert(
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static("sandbox allow-scripts"),
                );
            }
            let set = match path {
                "/first" => Some("b=1; Path=/"),
                "/set" => Some("top=1; Path=/"),
                "/embedded" => Some("answer=1; Path=/"),
                "/fetched" => Some("fetched=1; Path=/"),
                "/redirect" => Some("redirect=1; Path=/"),
                _ => None,
            };
            if let Some(set) = set {
                headers.insert(header::SET_COOKIE, HeaderValue::from_static(set));
            }
            let location = match path {
                "/redirect" => Some("/redirected".to_owned()),
                "/away" => Some(format!("http://b.localhost:{port}/back")),
                _ => None,
            };
            if let Some(location) = location {
                headers.insert(header::LOCATION, location.parse().unwrap());
                *response.status_mut() = StatusCode::FOUND;
            }
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );
    let sites = Sites {
        _server: server,
        url: url.url().into_url(),
        asked,
    };
    (servo_test, sites)
}

/// A private tab is refused whatever the person chose: it is run with the setting that allows,
/// and with the site in the address field excepted.
fn test_an_embedded_site_has_no_cookies(multiprocess: bool, private: bool) {
    let (servo_test, sites) = if private {
        start(multiprocess, "a.localhost", false)
    } else {
        start(multiprocess, "", true)
    };
    // `b.localhost` as a site of its own sets a cookie.
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(sites.at("b.localhost", "first"))
        .private(private)
        .build();
    sites.cookies_of(&servo_test, "b.localhost", "/first");
    wait_for_the_load(&servo_test, &tab);

    tab.load(sites.at("a.localhost", "top"));
    for path in [
        "/embedded",
        "/picture",
        "/fetched",
        "/redirect",
        "/redirected",
        "/back",
        "/socket",
        "/worker.js",
        "/from-worker",
    ] {
        assert_eq!(
            sites.cookies_of(&servo_test, "b.localhost", path),
            "",
            "{path}"
        );
    }
    assert_eq!(sites.said(&servo_test, "document-"), "document-[]");
    assert_eq!(sites.said(&servo_test, "store-"), "store-0-null");
    // The top page's own site, below another one.
    assert_eq!(sites.cookies_of(&servo_test, "a.localhost", "/deep"), "");
    // The top page's own frame has its cookies.
    assert_eq!(
        sites.cookies_of(&servo_test, "a.localhost", "/same"),
        "top=1"
    );

    // Nothing that the frame set was stored.
    sites.said(&servo_test, "done-");
    tab.load(sites.at("b.localhost", "after"));
    assert_eq!(
        sites.cookies_of(&servo_test, "b.localhost", "/after"),
        "b=1"
    );
}

fn test_an_excepted_site_lets_what_it_embeds_have_cookies(multiprocess: bool) {
    let (servo_test, sites) = start(multiprocess, "a.localhost", true);
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(sites.at("b.localhost", "first"))
        .build();
    sites.cookies_of(&servo_test, "b.localhost", "/first");
    wait_for_the_load(&servo_test, &tab);

    tab.load(sites.at("a.localhost", "top"));
    assert_eq!(
        sites.cookies_of(&servo_test, "b.localhost", "/embedded"),
        "b=1"
    );
    // The frame's answer has set a second cookie by now.
    let picture = sites.cookies_of(&servo_test, "b.localhost", "/picture");
    assert!(picture.starts_with("b=1"), "{picture}");
    let fetched = sites.cookies_of(&servo_test, "b.localhost", "/fetched");
    assert!(fetched.contains("script=1"), "{fetched}");
    assert!(sites.said(&servo_test, "document-").contains("script=1"));
}

/// The window of a test: it opens what a page asks it to open.
struct Opens {
    rendering_context: Rc<dyn RenderingContext>,
    opened: RefCell<Vec<WebView>>,
}

impl WebViewDelegate for Opens {
    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        let popup = request
            .builder(self.rendering_context.clone())
            .delegate(parent.delegate())
            .build();
        self.opened.borrow_mut().push(popup);
    }
}

fn test_the_ways_a_page_comes_into_being(multiprocess: bool) {
    let (servo_test, sites) = start(multiprocess, "", true);
    let opens = Rc::new(Opens {
        rendering_context: servo_test.rendering_context.clone(),
        opened: RefCell::default(),
    });
    let tab = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(opens.clone())
        .url(sites.at("a.localhost", "set"))
        .build();
    sites.cookies_of(&servo_test, "a.localhost", "/set");
    wait_for_the_load(&servo_test, &tab);

    tab.load(sites.at("a.localhost", "ways"));
    // A window that the page opens is the page of a tab.
    assert_eq!(
        sites.cookies_of(&servo_test, "a.localhost", "/popup-fetch"),
        "top=1"
    );
    // A blank frame asks at once, perhaps before the constellation has heard of it.
    for i in 0..20 {
        assert_eq!(
            sites.cookies_of(&servo_test, "a.localhost", &format!("/blank-{i}")),
            "top=1",
            "{i}"
        );
    }
    // A sandboxed page above is no site.
    assert_eq!(sites.cookies_of(&servo_test, "a.localhost", "/inner"), "");

    // Nor is one that its own header sandboxes, as a frame or as the page of the tab.
    for (page, below) in [
        ("framed", "/below-a-frame"),
        ("header-tab", "/below-the-tab"),
    ] {
        wait_for_the_load(&servo_test, &tab);
        tab.load(sites.at("a.localhost", page));
        let cookies = sites.cookies_of(&servo_test, "a.localhost", below);
        assert_eq!(cookies, "", "{below}");
    }
    // The window holds the delegate that holds it: Servo would never be shut down.
    opens.opened.borrow_mut().clear();
}

fn test_the_ways_a_page_comes_into_being_in_one_process() {
    test_the_ways_a_page_comes_into_being(false);
}

fn test_the_ways_a_page_comes_into_being_in_several_processes() {
    test_the_ways_a_page_comes_into_being(true);
}

fn test_an_embedded_site_has_no_cookies_in_one_process() {
    test_an_embedded_site_has_no_cookies(false, false);
}

fn test_a_private_page_always_refuses_in_one_process() {
    test_an_embedded_site_has_no_cookies(false, true);
}

fn test_an_embedded_site_has_no_cookies_in_several_processes() {
    test_an_embedded_site_has_no_cookies(true, false);
}

fn test_a_private_page_always_refuses_in_several_processes() {
    test_an_embedded_site_has_no_cookies(true, true);
}

fn test_an_excepted_site_lets_what_it_embeds_have_cookies_in_one_process() {
    test_an_excepted_site_lets_what_it_embeds_have_cookies(false);
}

fn test_an_excepted_site_lets_what_it_embeds_have_cookies_in_several_processes() {
    test_an_excepted_site_lets_what_it_embeds_have_cookies(true);
}
