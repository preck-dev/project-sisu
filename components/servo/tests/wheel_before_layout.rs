// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A step of a wheel that finds nothing to scroll while a picture that is content is still on its
//! way waits a moment for the layout (issue #2627).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use servo::{
    InputEvent, JSValue, Preferences, WebView, WebViewBuilder, WheelDelta, WheelEvent, WheelMode,
};
use servo_base::threadpool::ThreadPool;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// A limit that no test reaches: what moves here does not move because it waited too long.
const NEVER: i64 = 600_000;

/// A box over a page of 3000 pixels, with nothing in it but what `content` gives it.
fn boxed(content: &str) -> String {
    format!(
        "<style>
          body {{ margin: 0; height: 3000px; }}
          #box {{ position: absolute; top: 0; left: 0; width: 500px; height: 300px;
                 overflow: scroll; }}
          #box p {{ margin: 0; }}
          {content}
        </style>
        <div id=\"box\"><p></p></div><div id=\"other\">other</div>"
    )
}

/// The picture as content of the box: it is what there is to scroll.
const CONTENT: &str = "body.full #box p::before { display: block; content: url(PICTURE); }";

/// A server with one picture of 100 by 900, which it keeps back until it is told.
struct Pictures {
    url: String,
    asked: Receiver<()>,
    answer: Arc<Mutex<Vec<Sender<()>>>>,
}

impl Pictures {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let url = format!("http://{}/picture.svg", listener.local_addr().unwrap());
        let (ask, asked) = channel();
        let answer: Arc<Mutex<Vec<Sender<()>>>> = Default::default();
        let waiting = answer.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let (go, gone) = channel();
                waiting.lock().unwrap().push(go);
                let ask = ask.clone();
                thread::spawn(move || {
                    let mut request = [0; 4096];
                    let _ = stream.read(&mut request);
                    let _ = ask.send(());
                    // The end of the test drops the sender: then there is no picture.
                    if gone.recv().is_err() {
                        return;
                    }
                    let picture = "<svg xmlns='http://www.w3.org/2000/svg' width='100' \
                                   height='900'><rect width='100' height='900' fill='green'/></svg>";
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: image/svg+xml\r\nContent-Length: {}\r\n\
                         Connection: close\r\n\r\n{picture}",
                        picture.len()
                    );
                });
            }
        });
        Self { url, asked, answer }
    }

    fn send(&self) {
        for go in self.answer.lock().unwrap().iter() {
            let _ = go.send(());
        }
    }
}

struct Page {
    servo_test: ServoTest,
    webview: WebView,
    pictures: Pictures,
}

impl Page {
    /// Load the page and ask for its picture.
    fn open(page: &str, limit: i64) -> Self {
        let page = Self::load(page, limit);
        // Only now is the picture asked for: one that is asked for before the load holds the
        // load back for as long as it is kept.
        page.run("document.body.className = 'full'; 0");
        page.servo_test
            .spin(|| page.pictures.asked.try_recv().is_err());
        page.settle();
        page
    }

    fn load(page: &str, limit: i64) -> Self {
        let pictures = Pictures::new();
        let servo_test = ServoTest::new_with_builder(move |builder| {
            let mut preferences = Preferences::default();
            preferences.network_proxy_mode = "none".into();
            preferences.layout_scroll_glide_enabled = true;
            preferences.input_wheel_layout_wait_ms = limit;
            // So that one job can hold every picture back that is decoded in the pool.
            preferences.thread_pool_workers_max = 1;
            builder.preferences(preferences)
        });
        servo_test.set_deadline(Duration::from_secs(15));
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let url = format!(
            "data:text/html,{}",
            page.replace("PICTURE", &pictures.url).replace('#', "%23")
        );
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(&url).unwrap())
            .build();
        webview.show();
        webview.resize(PhysicalSize::new(500, 500));
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        Self {
            servo_test,
            webview,
            pictures,
        }
    }

    fn run(&self, script: &str) -> JSValue {
        evaluate_javascript(&self.servo_test, self.webview.clone(), script).expect(script)
    }

    fn number(&self, script: &str) -> f64 {
        match self.run(script) {
            JSValue::Number(number) => number,
            value => panic!("{script}: {value:?}"),
        }
    }

    fn wait(&self, time: Duration) {
        let until = Instant::now() + time;
        self.servo_test.spin(|| Instant::now() < until);
    }

    /// Wait until the page has drawn what it is now. Not by a screenshot, which would wait for
    /// the picture that is kept back.
    fn settle(&self) {
        self.run(
            "document.title = ''; requestAnimationFrame(() => requestAnimationFrame(() => \
             document.title = 'drawn')); 0",
        );
        self.servo_test
            .spin(|| self.webview.page_title().as_deref() != Some("drawn"));
        self.wait(Duration::from_millis(200));
    }

    /// Turn the wheel so that what is under the pointer goes 200 pixels down.
    fn send_wheel(&self, glide: bool) {
        let delta = WheelDelta {
            x: 0.,
            y: -200.,
            z: 0.,
            mode: WheelMode::DeltaPixel,
        };
        let mut event = WheelEvent::new(
            delta,
            DevicePoint::new(50., 100.).into(),
            Default::default(),
        );
        event.glide = glide;
        self.webview.notify_input_event(InputEvent::Wheel(event));
    }

    fn wait_until_moved(&self, offset: &str) {
        self.servo_test.spin(|| self.number(offset) == 0.);
    }
}

fn the_box_moves_when_its_picture_is_there(glide: bool) {
    let page = Page::open(&boxed(CONTENT), NEVER);
    // A later list, of a layout that did not come by the picture again.
    page.run("other.style.color = 'red'; 0");
    page.settle();
    page.send_wheel(glide);
    page.wait(Duration::from_millis(500));
    assert_eq!(page.number("scrollY"), 0., "the page moved in its place");
    assert_eq!(page.number("box.scrollTop"), 0.);

    page.pictures.send();
    page.wait_until_moved("box.scrollTop");
    assert_eq!(page.number("scrollY"), 0.);
}

#[test]
fn a_box_keeps_a_step_of_the_wheel_until_its_picture_is_there() {
    the_box_moves_when_its_picture_is_there(false);
}

#[test]
fn a_box_keeps_a_gliding_step_until_its_picture_is_there() {
    the_box_moves_when_its_picture_is_there(true);
}

#[test]
fn the_first_list_that_asks_for_the_picture_says_that_it_waits() {
    // The picture is asked for by the only layout before the wheel.
    let page = Page::open(&boxed(CONTENT), NEVER);
    page.send_wheel(false);
    page.wait(Duration::from_millis(500));
    assert_eq!(page.number("scrollY"), 0.);
}

#[test]
fn the_page_behind_moves_when_the_picture_takes_too_long() {
    let page = Page::open(&boxed(CONTENT), 1_000);
    let sent = Instant::now();
    page.send_wheel(false);
    page.wait_until_moved("scrollY");
    assert!(sent.elapsed() >= Duration::from_millis(1_000));
    assert_eq!(page.number("box.scrollTop"), 0.);
}

#[test]
fn a_background_that_is_on_its_way_holds_nothing_back() {
    let page = Page::open(
        &boxed("body.full #box { background-image: url(PICTURE); }"),
        NEVER,
    );
    // A later list, of a layout that found the background already asked for.
    page.run("other.style.color = 'red'; 0");
    page.settle();
    page.send_wheel(false);
    page.wait_until_moved("scrollY");
}

/// A step over a box with nothing to scroll, while the picture of an inline SVG is on its way.
fn a_step_goes_on_at_once_past_an_inline_svg(a_later_list: bool) {
    let page = Page::load(
        &(boxed("") + "<svg width='10' height='10'><rect width='5' height='5'/></svg>"),
        NEVER,
    );
    page.settle();
    // The SVG's picture is decoded in the pool, so it stays on its way while the pool is held.
    // Dropped before the page, which lets the pool end.
    let (_release, held) = channel::<()>();
    ThreadPool::global().spawn(move || {
        let _ = held.recv();
    });
    let (ran, has_run) = channel();
    ThreadPool::global().spawn(move || {
        let _ = ran.send(());
    });

    page.run("document.querySelector('rect').setAttribute('width', '6'); 0");
    page.settle();
    if a_later_list {
        // Of a layout that does not come by the SVG again.
        page.run("other.style.color = 'red'; 0");
        page.settle();
    }
    page.send_wheel(false);
    page.wait_until_moved("scrollY");
    assert!(has_run.try_recv().is_err(), "the pool was not held");
}

#[test]
fn an_inline_svg_that_the_first_list_asks_for_holds_nothing_back() {
    a_step_goes_on_at_once_past_an_inline_svg(false);
}

#[test]
fn an_inline_svg_that_is_on_its_way_holds_nothing_back() {
    a_step_goes_on_at_once_past_an_inline_svg(true);
}

#[test]
fn a_page_with_nothing_to_scroll_yet_moves_when_its_picture_is_there() {
    let page = Page::open(
        "<style>body { margin: 0; } div { height: 200px; } body.full p::before { \
         display: block; content: url(PICTURE); }</style><div></div><p></p>",
        NEVER,
    );
    page.send_wheel(false);
    page.wait(Duration::from_millis(500));
    page.pictures.send();
    page.wait_until_moved("scrollY");
}

#[test]
fn a_box_at_the_end_of_what_it_has_keeps_the_step_for_what_comes() {
    // Nothing behind the box can move, and the box has room but is at its end.
    let page = Page::open(
        &boxed(
            "body { height: auto !important; } #box p { height: 400px; } \
             body.full #box p::after { display: block; content: url(PICTURE); \
             position: absolute; top: 400px; }",
        ),
        NEVER,
    );
    page.run("box.scrollTop = 100; 0");
    page.settle();
    page.send_wheel(false);
    page.wait(Duration::from_millis(500));
    assert_eq!(page.number("box.scrollTop"), 100.);
    page.pictures.send();
    page.servo_test
        .spin(|| page.number("box.scrollTop") == 100.);
}
