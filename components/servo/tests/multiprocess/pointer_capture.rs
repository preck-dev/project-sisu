// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A drag that begins in a sandboxed frame of another site goes on, and ends, in that frame when
//! the pointer leaves the frame and the page: a slider that captures the pointer, and one that
//! does not (issue #2688, found by the page of issue #2680).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{
    InputEvent, JSValue, MouseButton, MouseButtonAction, MouseButtonEvent, MouseMoveEvent, WebView,
    WebViewBuilder,
};
use servo_config::opts;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};
use crate::{page_limit, spin_for_at_most};

tests![
    test_a_drag_stays_with_its_frame_in_one_process,
    test_a_drag_stays_with_its_frame_in_several_processes,
];

/// The page: the frame lies from 100 to 200 down, and everything that the page itself hears of
/// the pointer is in the log.
const PAGE: &str = "<!DOCTYPE html><style>body { margin: 0 } \
iframe { display: block; border: 0; width: 200px; height: 100px; margin-top: 100px }</style>
<script>
var log = [];
var buttons;
addEventListener('mousemove', e => buttons = e.buttons, true);
onmessage = e => log.push(e.data);
for (const type of ['pointerdown', 'pointermove', 'pointerup', 'mousemove', 'mouseup', 'click'])
  addEventListener(type, () => log.push(`page ${type}`), true);
</script>";

/// The frame: a slider, which captures the pointer if the address says so.
const FRAME: &str = "<!DOCTYPE html><body style='margin:0'>
<div id=slider style='width:100px;height:100px'></div>
<button disabled style='position:absolute;left:150px;top:0;width:40px;height:40px'></button>
<script>
const tell = what => parent.postMessage(what, '*');
const name = target => target.id || target.localName;
slider.onpointerdown = e => {
  if (location.search != '?capture') return;
  try { slider.setPointerCapture(987); } catch (error) { tell(error.name); }
  slider.releasePointerCapture(e.pointerId);
  slider.setPointerCapture(e.pointerId);
  tell(`has ${slider.hasPointerCapture(e.pointerId)}`);
};
for (const type of ['mousedown', 'mouseup'])
  addEventListener(type, e => e.button == 1 && tell(`middle ${type} ${e.target.localName == 'div' ? e.target.id : e.target.localName}`));
slider.ongotpointercapture = () => tell('got');
// A press that is taken away: the pointer leaves, and comes back at the next move.
let gone = false;
slider.onpointercancel = e => { gone = true; tell(`pressure ${e.pressure}`); };
slider.addEventListener('pointerout', () => gone && tell('pointerout slider'));
slider.addEventListener('pointerleave', () => gone && tell('pointerleave slider'));
addEventListener('pointerover', e => {
  if (gone) tell(`pointerover ${name(e.target)}`);
  gone = false;
});
slider.onlostpointercapture = () => tell('lost');
for (const type of ['pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'mouseup', 'click'])
  addEventListener(type, e => tell(`${type} ${name(e.target)} ${e.clientX} ${e.clientY}`));
</script>";

fn move_to(webview: &WebView, x: f32, y: f32) {
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(x, y).into(),
    )));
}

fn button(webview: &WebView, action: MouseButtonAction, x: f32, y: f32) {
    webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
        action,
        MouseButton::Primary,
        DevicePoint::new(x, y).into(),
    )));
}

/// Wait for `last` to be the newest line of the log, and empty the log.
fn take_log(servo_test: &ServoTest, webview: &WebView, last: &str) -> Result<String, String> {
    let script =
        format!("log.at(-1) === '{last}' ? log.splice(0).join() : 'waiting: ' + log.join()");
    let log = RefCell::new(String::from("waiting: "));
    let waiting = || {
        match evaluate_javascript(servo_test, webview.clone(), &script) {
            Ok(JSValue::String(value)) => *log.borrow_mut() = value,
            other => *log.borrow_mut() = format!("waiting: {other:?}"),
        }
        log.borrow().starts_with("waiting: ")
    };
    spin_for_at_most(servo_test, page_limit(Duration::from_secs(10)), waiting);
    let log = log.into_inner();
    if log.starts_with("waiting: ") {
        return Err(format!("no '{last}', {log}"));
    }
    Ok(log)
}

fn drag_out_of_the_frame(multiprocess: bool) -> Result<(), String> {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let port = request.headers()["host"].to_str().unwrap();
            let port = port.rsplit(':').next().unwrap();
            let body = match request.uri().path() {
                "/frame" => FRAME.to_owned(),
                path => {
                    let query = if path == "/capture" { "?capture" } else { "" };
                    format!(
                        "{PAGE}<iframe sandbox=allow-scripts \
                         src='http://127.0.0.1:{port}/frame{query}' \
                         onload=\"log.push('loaded')\"></iframe>"
                    )
                },
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );
    let mut base = url.url().into_url();
    base.set_host(Some("localhost")).unwrap();

    // A page that has loaded, with its frame, and is drawn.
    let open = |path: &str| {
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(base.join(path).unwrap())
            .build();
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        webview
    };

    for captured in [true, false] {
        let webview = open(if captured { "capture" } else { "plain" });
        take_log(&servo_test, &webview, "loaded")?;
        wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

        move_to(&webview, 50., 150.);
        take_log(&servo_test, &webview, "pointermove slider 50 50")?;
        button(&webview, MouseButtonAction::Down, 50., 150.);
        let expected = if captured {
            "NotFoundError,has true,pointerdown slider 50 50,got"
        } else {
            "pointerdown slider 50 50"
        };
        let last = expected.rsplit(',').next().unwrap();
        let heard = take_log(&servo_test, &webview, last)?;
        if heard != expected {
            return Err(format!("the press: {heard}"));
        }

        // Over the page, then outside it: the frame is told, with its own positions, and the
        // page hears nothing. Without capture the target there is the frame's root element.
        let target = if captured { "slider" } else { "html" };
        for (x, y, frame_y) in [(50., 50., -50), (900., -40., -140)] {
            move_to(&webview, x, y);
            let expected = format!("pointermove {target} {x} {frame_y}");
            let heard = take_log(&servo_test, &webview, &expected)?;
            if heard != expected {
                return Err(format!("the drag: {heard}"));
            }
        }
        button(&webview, MouseButtonAction::Up, 900., -40.);
        let mut expected = vec![format!("pointerup {target} 900 -140")];
        if captured {
            expected.push("lost".into());
        }
        expected.push(format!("mouseup {target} 900 -140"));
        let heard = take_log(&servo_test, &webview, expected.last().unwrap())?;
        if heard != expected.join(",") {
            return Err(format!("the release: {heard}"));
        }

        // The drag has ended: the page hears the pointer again.
        move_to(&webview, 60., 40.);
        take_log(&servo_test, &webview, "page mousemove")?;
    }

    // A page with a drag going on in its frame.
    let pressed = || -> Result<WebView, String> {
        let webview = open("capture");
        take_log(&servo_test, &webview, "loaded")?;
        wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
        move_to(&webview, 50., 150.);
        take_log(&servo_test, &webview, "pointermove slider 50 50")?;
        button(&webview, MouseButtonAction::Down, 50., 150.);
        take_log(&servo_test, &webview, "got")?;
        Ok(webview)
    };

    // A further button, over a disabled control, is the capture target's.
    let webview = pressed()?;
    for action in [MouseButtonAction::Down, MouseButtonAction::Up] {
        webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
            action,
            MouseButton::Auxiliary,
            DevicePoint::new(170., 120.).into(),
        )));
    }
    take_log(&servo_test, &webview, "mouseup slider 170 20")?
        .contains("middle mousedown slider")
        .then_some(())
        .ok_or("the second button was not the capture target's")?;
    // The views of a test lie on top of each other, and a hit test takes the topmost: each
    // case closes its view before the next one opens.
    drop(webview);

    // A frame that goes away during a drag takes the press with it.
    let webview = pressed()?;
    evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.querySelector('iframe').remove()",
    )
    .map_err(|error| format!("{error:?}"))?;
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
    move_to(&webview, 60., 40.);
    take_log(&servo_test, &webview, "page mousemove")?;
    drop(webview);

    // So does a new page in the place of the page around the frame.
    let webview = pressed()?;
    evaluate_javascript(&servo_test, webview.clone(), "location = '/plain'")
        .map_err(|error| format!("{error:?}"))?;
    take_log(&servo_test, &webview, "loaded")?;
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
    move_to(&webview, 60., 40.);
    take_log(&servo_test, &webview, "page mousemove")?;
    drop(webview);

    // A tab that is hidden, whose release goes to the tab that is shown then, and a window that
    // loses the focus, whose release may go nowhere: the press is taken away.
    let hide: fn(&WebView) = |webview| {
        webview.hide();
        webview.show();
    };
    let unfocus: fn(&WebView) = |webview| {
        webview.set_focused(false);
        webview.set_focused(true);
    };
    for (case, take_away) in [("hidden", hide), ("unfocused", unfocus)] {
        let webview = pressed()?;
        take_away(&webview);
        let heard =
            take_log(&servo_test, &webview, "lost").map_err(|error| format!("{case}: {error}"))?;
        if heard !=
            "pressure 0.5,pointercancel slider 50 50,pointerout slider,pointerleave slider,lost"
        {
            return Err(format!("{case}: {heard}"));
        }
        wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
        // The pointer had left the frame's page, so it comes over the slider anew.
        move_to(&webview, 50., 150.);
        let heard = take_log(&servo_test, &webview, "pointermove slider 50 50")
            .map_err(|error| format!("{case}: {error}"))?;
        if heard != "pointerover slider,pointermove slider 50 50" {
            return Err(format!("{case}: anew over the slider: {heard}"));
        }
        // The page hears the pointer again, with no button down.
        move_to(&webview, 60., 40.);
        take_log(&servo_test, &webview, "page mousemove")
            .map_err(|error| format!("{case}: {error}"))?;
        let buttons = evaluate_javascript(&servo_test, webview.clone(), "buttons");
        if buttons != Ok(JSValue::Number(0.)) {
            return Err(format!("{case}: buttons {buttons:?}"));
        }
        // The capture has ended, and the next press is a new one.
        move_to(&webview, 150., 190.);
        let heard = take_log(&servo_test, &webview, "pointermove body 150 90")
            .map_err(|error| format!("{case}: {error}"))?;
        if heard != "pointermove body 150 90" {
            return Err(format!("{case}: back in the frame: {heard}"));
        }
        button(&webview, MouseButtonAction::Down, 50., 150.);
        take_log(&servo_test, &webview, "got").map_err(|error| format!("{case}: {error}"))?;
        button(&webview, MouseButtonAction::Up, 50., 150.);
        let heard = take_log(&servo_test, &webview, "click slider 50 50")
            .map_err(|error| format!("{case}: {error}"))?;
        if heard != "pointerup slider 50 50,lost,mouseup slider 50 50,click slider 50 50" {
            return Err(format!("{case}: the next press: {heard}"));
        }
    }
    Ok(())
}

fn test_a_drag_stays_with_its_frame_in_one_process() {
    drag_out_of_the_frame(false).unwrap();
}

fn test_a_drag_stays_with_its_frame_in_several_processes() {
    drag_out_of_the_frame(true).unwrap();
}
