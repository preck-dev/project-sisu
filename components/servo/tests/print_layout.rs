// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The layout for paper (`docs/design/printing.md`, section 3): the page is laid out with its print
//! styles at the width of the paper, and notices nothing of it (issue #2726).

use std::net::TcpListener;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, PaperSize, Preferences, WebView, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// Everything in the print styles differs from the screen, and the page writes down whatever it
/// can hear or measure. `NEVER` stands for the address of a picture that never comes.
const PAGE: &str = r#"<!DOCTYPE html>
<style>
  html { font-size: 20px; }
  body { margin: 0; height: 3000px; }
  #box { width: 200px; height: 100px; transition: all 100s; font-size: 2rem; }
  #spin { width: 10px; height: 10px; animation: grow 100s -50s paused linear; }
  @keyframes grow { from { width: 10px; } to { width: 110px; } }
  #scroller { width: 100px; height: 100px; overflow: auto; }
  #scroller div { height: 1000px; }
  #host { display: block; }
  @media print {
    html { font-size: 40px; }
    /* Stronger than what the test's own wait for the first frame writes on the body. */
    body { height: 100px; background: url(print.png) !important; }
    #box { width: 50px; background: blue; }
    #spin { animation: none; width: 5px; }
    #scroller { display: none; }
    #added { animation: grow 100s; }
    #added::before { content: "print"; }
  }
  @media print and (max-width: 720px) and (min-width: 715px) {
    #box { background-image: url(paper.png); }
  }
  @media print { #added { background: url(NEVER); } }
</style>
<div id="box">Text</div>
<div id="spin"></div>
<div id="scroller"><div></div></div>
<div id="added">added</div>
<div id="host"></div>
<script>
  const root = host.attachShadow({mode: "open"});
  root.innerHTML = "<style>p { width: 100px; margin: 0 } " +
      "@media print { p { width: 7px; background: url(shadow.png) } }</style><p>shadow</p>";
  window.events = [];
  const note = (what) => events.push(what);
  for (const type of ["resize", "scroll", "transitionrun", "transitionstart", "transitioncancel",
                      "transitionend", "animationstart", "animationiteration", "animationcancel",
                      "animationend", "beforeprint", "afterprint"]) {
    addEventListener(type, (event) => note(type + " " + (event.target.id || "")), true);
  }
  for (const query of ["print", "screen", "(max-width: 750px)", "(max-height: 1100px)"]) {
    matchMedia(query).addEventListener("change", () => note("media " + query));
  }
  const sizes = new ResizeObserver((entries) => {
    for (const entry of entries) {
      note("size " + entry.target.id + " " + entry.contentRect.width);
    }
  });
  const seen = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      note("seen " + entry.target.id + " " + entry.isIntersecting);
    }
  });
  for (const element of [box, spin, scroller, added, host]) {
    sizes.observe(element);
    seen.observe(element);
  }
  new MutationObserver(() => note("mutation")).observe(document, {subtree: true, childList: true,
      attributes: true, characterData: true});
  scrollTo(0, 500);
  scroller.scrollTop = 200;
  window.state = () => JSON.stringify([
    events, innerWidth, innerHeight, scrollX, scrollY, scroller.scrollTop,
    document.documentElement.scrollHeight,
    [box, spin, scroller, added, host, root.querySelector("p")].map((element) => {
      const rect = element.getBoundingClientRect();
      const style = getComputedStyle(element);
      return [rect.x, rect.y, rect.width, rect.height, style.width, style.fontSize,
              style.backgroundImage, style.display];
    }),
  ]);
</script>"#;

/// Which pictures the page asked the server for.
type Asked = Arc<Mutex<Vec<String>>>;

/// A turn of the page's rendering and a little more, so that what observers have to say is said.
fn settle(servo_test: &ServoTest, webview: &WebView) {
    evaluate_javascript(
        servo_test,
        webview.clone(),
        "window.settled = false; requestAnimationFrame(() => requestAnimationFrame(() => \
         setTimeout(() => window.settled = true, 200)))",
    )
    .expect("the script runs");
    servo_test.spin_for(
        || "two frames of the page".to_owned(),
        || {
            evaluate_javascript(servo_test, webview.clone(), "window.settled") !=
                Ok(JSValue::Boolean(true))
        },
    );
}

fn state(servo_test: &ServoTest, webview: &WebView) -> String {
    match evaluate_javascript(servo_test, webview.clone(), "state()") {
        Ok(JSValue::String(state)) => state,
        other => panic!("no state: {other:?}"),
    }
}

fn save(servo_test: &ServoTest, webview: &WebView) {
    let answered = Rc::new(std::cell::Cell::new(false));
    let told = answered.clone();
    webview.save_as_pdf(PaperSize::A4, move |result| {
        result.expect("a PDF");
        told.set(true);
    });
    servo_test.spin_for(|| "the PDF".to_owned(), || !answered.get());
}

/// Loads the page and saves it, which is to give a PDF.
fn gives_a_pdf(page: &str) {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(&format!("data:text/html,{page}")).expect("a URL"))
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    save(&servo_test, &webview);
}

#[test]
fn test_a_page_with_an_inline_svg_is_saved() {
    gives_a_pdf(
        "<!DOCTYPE html><p>Text</p><svg width='40' height='40' viewBox='0 0 4 4'>\
         <rect width='4' height='4' fill='red'/></svg>",
    );
}

#[test]
fn test_a_page_with_an_inline_svg_only_in_print_is_saved() {
    gives_a_pdf(
        "<!DOCTYPE html><style>svg { display: none } @media print { svg { display: block } }\
         </style><p>Text</p><svg width='40' height='40' viewBox='0 0 4 4'>\
         <rect width='4' height='4' fill='red'/></svg>",
    );
}

/// The paper asks for the vector picture at a size that the screen did not.
#[test]
fn test_a_page_with_an_svg_picture_of_another_size_on_paper_is_saved() {
    gives_a_pdf(
        "<!DOCTYPE html><style>img { width: 50%25 }</style><p>Text</p>\
         <img src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' \
         viewBox='0 0 4 4'><rect width='4' height='4'/></svg>\">",
    );
}

#[test]
fn test_a_page_reads_the_same_after_it_was_laid_out_for_paper() {
    // Takes connections and never answers them.
    let silent = TcpListener::bind("127.0.0.1:0").expect("a port");
    let never = format!("http://{}/never.png", silent.local_addr().expect("a port"));

    // Before the server: both start the network's runtime, and only the server looks first.
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_intersection_observer_enabled = true;
        builder.preferences(preferences)
    });

    let asked = Asked::default();
    let kept = asked.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let path = request.uri().path();
            if path == "/" {
                response
                    .headers_mut()
                    .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
                *response.body_mut() = make_body(PAGE.replace("NEVER", &never).into_bytes());
            } else if path.ends_with(".png") {
                // Not the icon, which every page is asked for.
                kept.lock().expect("the list").push(path.to_owned());
            }
        },
    );
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.as_url().clone())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    settle(&servo_test, &webview);

    let before = state(&servo_test, &webview);
    assert!(asked.lock().expect("the list").is_empty(), "{asked:?}");

    // The second time nothing is left to load, but for the picture that never comes.
    for _ in 0..2 {
        let started = Instant::now();
        save(&servo_test, &webview);
        // That one is waited for, but not for ever.
        assert!(started.elapsed() >= Duration::from_secs(5));
        settle(&servo_test, &webview);
        assert_eq!(state(&servo_test, &webview), before);
    }

    // The screen's animations are as they were: one that only the print styles begin is not
    // among them, which the page would hear after its next layout. The rule is for another element,
    // which has nothing to do with it.
    evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.styleSheets[0].insertRule('#host { color: red }', \
         document.styleSheets[0].cssRules.length)",
    )
    .expect("the script runs");
    settle(&servo_test, &webview);
    assert_eq!(state(&servo_test, &webview), before);

    // The print styles were used, at the width of the paper, in the shadow tree too.
    let mut asked = asked.lock().expect("the list").clone();
    asked.sort();
    assert_eq!(asked, ["/paper.png", "/print.png", "/shadow.png"]);

    // The page still lays out, and starts its transitions, as before.
    evaluate_javascript(&servo_test, webview.clone(), "box.style.width = '300px'")
        .expect("the script runs");
    settle(&servo_test, &webview);
    assert!(state(&servo_test, &webview).contains("transitionrun box"));
    // The shadow tree has the rules for the screen again.
    let width = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "const p = host.shadowRoot.querySelector('p'); p.style.color = 'red'; \
         getComputedStyle(p).width",
    );
    assert_eq!(width, Ok(JSValue::String("100px".into())));

    drop(server);
    drop(silent);
}
