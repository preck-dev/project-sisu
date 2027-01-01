/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A page's menu button: `pointer-events` with a value of SVG on an HTML element, where it means
//! `auto`, and a `click` that says which pointer made it (issue #2377). The boundary events of
//! a pointer that comes from outside, and the `detail` of pointer events (issue #2424).
//! Removed elements, frames and drags out of the page (issue #2432).
//! <https://svgwg.org/svg2-draft/interact.html#PointerEventsProperty>
//! <https://w3c.github.io/pointerevents/#the-click-auxclick-and-contextmenu-events>

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use servo::{
    InputEvent, JSValue, MouseButton, MouseButtonAction, MouseButtonEvent, MouseLeftViewportEvent,
    MouseMoveEvent, TouchEvent, TouchEventType, TouchId, TouchPointerType, WebView, WebViewBuilder,
    WebViewPoint,
};
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};

/// The `click` of a tap names the finger, not the mouse whose events stand in for it.
#[test]
fn test_click_of_a_tap_names_the_finger() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = "data:text/html,<!DOCTYPE html><style>\
                body { margin: 0 } button { display: block; width: 200px; height: 100px }\
                </style><button>Menu</button><script>\
                let down; const button = document.querySelector('button'); \
                button.onpointerdown = e => { down = e.pointerId }; \
                button.onclick = e => { document.title = \
                    [e.constructor.name, e.pointerType, e.pointerId === down, e.isPrimary].join(' ') }\
                </script>";
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    // Below the time limit of the test runner, so that a wait that fails says so.
    servo_test.set_deadline(Duration::from_secs(10));
    for event_type in [TouchEventType::Down, TouchEventType::Up] {
        webview.notify_input_event(InputEvent::Touch(TouchEvent::new(
            event_type,
            TouchId(1),
            WebViewPoint::Device(DevicePoint::new(100., 50.)),
            TouchPointerType::Touch,
        )));
    }
    // Either kind of event ends the wait, so that the assertion says which one came.
    servo_test.spin(|| {
        webview.page_title().is_none_or(|title| {
            !title.starts_with("PointerEvent") && !title.starts_with("MouseEvent")
        })
    });
    assert_eq!(
        webview.page_title().as_deref(),
        Some("PointerEvent touch true false")
    );
}

/// A header that lets the pointer through, and gives it back to the box with the menu button.
#[test]
fn test_pointer_events_all_gives_clicks_back_under_none() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = "data:text/html,<!DOCTYPE html><style>\
                body { margin: 0 } \
                header { pointer-events: none } \
                div { pointer-events: all } \
                button { display: block; width: 200px; height: 100px }\
                </style><header><div><button onclick=\"document.title += 'open'\">Menu\
                </button></div></header>";
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let evaluate = |script: &str| evaluate_javascript(&servo_test, webview.clone(), script);

    // Every value of SVG is taken, not dropped.
    assert_eq!(
        evaluate(
            "['visiblePainted', 'visibleFill', 'visibleStroke', 'visible', 'painted', 'fill', \
             'stroke', 'all'].filter(v => !CSS.supports('pointer-events', v)).join()"
        ),
        Ok(JSValue::String(String::new()))
    );
    assert_eq!(
        evaluate("getComputedStyle(document.querySelector('button')).pointerEvents"),
        Ok(JSValue::String("all".into()))
    );

    click_at_point(&webview, DevicePoint::new(100., 50.), MouseButton::Primary);
    servo_test.spin(|| webview.page_title().as_deref() != Some("open"));
}

/// A menu that the mouse opens by hovering, and whose click handler leaves the mouse alone: the
/// handler closes the menu for every other click. It needs the `pointerType` of the click.
#[test]
fn test_click_of_the_mouse_is_a_pointer_event() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = "data:text/html,<!DOCTYPE html><style>\
                body { margin: 0 } button { display: block; width: 200px; height: 100px }\
                </style><button>Menu</button><script>\
                const button = document.querySelector('button'); \
                let open = false; const seen = []; \
                button.onpointerenter = () => { open = true }; \
                for (const type of ['click', 'auxclick', 'dblclick']) button.addEventListener(type, e => { \
                    seen.push([type, e.constructor.name, e.pointerType, e.pointerId, e.button, e.detail, e.isTrusted].join(' ')); \
                    if (type == 'click' %26%26 e.pointerType != 'mouse') open = !open; \
                    document.title = String(seen.length) })\
                </script>";
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    let point = DevicePoint::new(100., 50.);
    click_at_point(&webview, point, MouseButton::Primary);
    click_at_point(&webview, point, MouseButton::Primary);
    click_at_point(&webview, point, MouseButton::Auxiliary);
    servo_test.spin(|| webview.page_title().as_deref() != Some("4"));

    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), "[open, ...seen].join()"),
        Ok(JSValue::String(
            "true,\
             click PointerEvent mouse 0 0 1 true,\
             click PointerEvent mouse 0 0 2 true,\
             dblclick MouseEvent   0 2 true,\
             auxclick PointerEvent mouse 0 1 1 true"
                .into()
        ))
    );
}

fn move_to(webview: &WebView, y: f32) {
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(50., y).into(),
    )));
}

fn leave_window(webview: &WebView) {
    webview.notify_input_event(InputEvent::MouseLeftViewport(
        MouseLeftViewportEvent::default(),
    ));
}

/// Wait for the `mousemove` that the page or its frame logs last, and empty the log.
fn take_log(servo_test: &ServoTest, webview: &WebView, moved: &str) -> String {
    // The log as it is, emptied once it ends with the awaited `mousemove`.
    let script =
        format!("log.at(-1) === '{moved}' ? log.splice(0).join() : 'waiting: ' + log.join()");
    let log = RefCell::new(String::new());
    servo_test.spin_for(
        || format!("'{moved}' in the log, {}", log.borrow()),
        || {
            match evaluate_javascript(servo_test, webview.clone(), &script) {
                Ok(JSValue::String(value)) => *log.borrow_mut() = value,
                other => panic!("the log: {other:?}"),
            }
            log.borrow().starts_with("waiting: ")
        },
    );
    log.into_inner()
}

/// `pointerenter` and `mouseenter` of these elements, in this order.
fn entered(elements: &[&str]) -> Vec<String> {
    elements
        .iter()
        .flat_map(|e| [format!("pointerenter {e}"), format!("mouseenter {e}")])
        .collect()
}

fn left(elements: &[&str]) -> Vec<String> {
    elements
        .iter()
        .flat_map(|e| [format!("pointerleave {e}"), format!("mouseleave {e}")])
        .collect()
}

fn log_of(parts: &[Vec<String>], moved: &str) -> String {
    let mut all = parts.concat();
    all.push(moved.to_owned());
    all.join(",")
}

/// A menu that opens when it is pointed at, on the very first move onto the page, and again
/// after the pointer left the window. No element is entered twice without having been left.
#[test]
fn test_the_pointer_enters_a_page_from_outside() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = "data:text/html,<!DOCTYPE html><style> body { margin: 0 } \
                div { width: 200px; height: 100px } </style>\
                <div id=outer><div id=inner></div></div><script> \
                const log = []; \
                for (const e of [document.documentElement, document.body, outer, inner]) \
                for (const type of ['pointerenter', 'mouseenter', 'pointerleave', 'mouseleave']) \
                e.addEventListener(type, () => log.push(type + ' ' + (e.id || e.localName))); \
                onmousemove = e => log.push('move ' + e.clientY) </script>";
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
    servo_test.set_deadline(Duration::from_secs(10));
    let down = ["html", "body", "outer", "inner"];
    let up = ["inner", "outer", "body", "html"];

    move_to(&webview, 50.);
    assert_eq!(
        take_log(&servo_test, &webview, "move 50"),
        log_of(&[entered(&down)], "move 50")
    );

    // The window sends one more move after a return (issue #2398): nothing is entered again.
    move_to(&webview, 50.);
    move_to(&webview, 60.);
    assert_eq!(take_log(&servo_test, &webview, "move 60"), "move 60");

    leave_window(&webview);
    move_to(&webview, 50.);
    assert_eq!(
        take_log(&servo_test, &webview, "move 50"),
        log_of(&[left(&up), entered(&down)], "move 50")
    );

    // All three reach the page before its next frame, as it is busy meanwhile: the leave
    // stays between the two moves.
    webview.evaluate_javascript(
        "for (const end = Date.now() + 500; Date.now() < end;);",
        |_| {},
    );
    move_to(&webview, 60.);
    leave_window(&webview);
    move_to(&webview, 50.);
    assert_eq!(
        take_log(&servo_test, &webview, "move 50"),
        log_of(
            &[vec!["move 60".to_owned()], left(&up), entered(&down)],
            "move 50"
        )
    );
}

/// A frame is inside the page: pointing at it does not leave the page, and coming back from it
/// does not enter the page a second time.
#[test]
fn test_the_pointer_in_a_frame_has_not_left_the_page() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = "data:text/html,<!DOCTYPE html><style> body { margin: 0 } \
                div, iframe { display: block; width: 200px; height: 100px; border: 0 } </style>\
                <div id=menu></div><iframe id=frame srcdoc=\"<body style='margin:0;height:100px'>\">\
                </iframe><div id=other></div><script> \
                const logs = [[], []]; \
                onload = () => { \
                [window, frame.contentWindow].forEach((w, i) => { \
                const d = w.document; \
                for (const e of [d.documentElement, d.body, ...d.querySelectorAll('div')]) \
                for (const type of ['pointerenter', 'mouseenter', 'pointerleave', 'mouseleave']) \
                e.addEventListener(type, () => logs[i].push(type + ' ' + (e.id || e.localName))); \
                w.onmousemove = e => logs[i].push('move ' + e.clientY) }); \
                document.title = 'ready' } </script>";
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    servo_test.spin(|| webview.page_title().as_deref() != Some("ready"));
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
    // Below the time limit of the test runner, so that a wait that fails says so.
    servo_test.set_deadline(Duration::from_secs(10));

    // What the page and the frame have logged since the step before. The two documents take
    // their input one after the other, so there is no order between the two logs.
    let step = |page: &[Vec<String>], frame: &[Vec<String>]| {
        let join = |parts: &[Vec<String>]| parts.concat().join(",");
        let expected = format!("{}|{}", join(page), join(frame));
        let seen = RefCell::new(String::new());
        servo_test.spin_for(
            || format!("the logs '{expected}', not '{}'", seen.borrow()),
            || {
                match evaluate_javascript(
                    &servo_test,
                    webview.clone(),
                    "logs.map(l => l.join()).join('|')",
                ) {
                    Ok(JSValue::String(value)) => *seen.borrow_mut() = value,
                    other => panic!("the logs: {other:?}"),
                }
                *seen.borrow() != expected
            },
        );
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "logs.forEach(l => l.length = 0)",
        )
        .expect("the logs are emptied");
    };
    let moved = |y: &str| vec![format!("move {y}")];
    let in_frame = || [entered(&["html", "body"]), moved("50")];
    let out_of_frame = || left(&["body", "html"]);

    move_to(&webview, 50.);
    step(&[entered(&["html", "body", "menu"]), moved("50")], &[]);
    move_to(&webview, 150.);
    step(&[], &in_frame());
    move_to(&webview, 250.);
    step(
        &[left(&["menu"]), entered(&["other"]), moved("250")],
        &[out_of_frame()],
    );

    // Out of the window from inside the frame: the page is told at once, not only when the
    // pointer comes back (issue #2432).
    move_to(&webview, 150.);
    step(&[], &in_frame());
    leave_window(&webview);
    step(&[left(&["other", "body", "html"])], &[out_of_frame()]);
    move_to(&webview, 50.);
    step(&[entered(&["html", "body", "menu"]), moved("50")], &[]);

    // Out of the window from the page, and back straight into the frame: the page is entered
    // when the pointer is first on it again.
    leave_window(&webview);
    move_to(&webview, 150.);
    step(&[left(&["menu", "body", "html"])], &in_frame());
    move_to(&webview, 250.);
    step(
        &[entered(&["html", "body", "other"]), moved("250")],
        &[out_of_frame()],
    );
}

/// `detail` is the count of clicks on `click` and `auxclick`, and 0 on every other pointer
/// event. The mouse events keep their count.
#[test]
fn test_pointer_events_have_no_click_count() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = "data:text/html,<!DOCTYPE html><style> body { margin: 0 } \
                button { display: block; width: 200px; height: 100px } </style>\
                <button>Menu</button><script> const seen = new Set(); \
                const button = document.querySelector('button'); \
                for (const type of ['pointerover', 'pointerenter', 'pointermove', 'pointerdown', \
                'pointerup', 'pointerout', 'pointerleave', 'mousedown', 'mouseup', 'click', \
                'auxclick', 'contextmenu']) \
                button.addEventListener(type, e => { seen.add(type + ' ' + e.detail); \
                if (type == 'pointerleave') document.title = 'left' }) </script>";
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
    servo_test.set_deadline(Duration::from_secs(10));

    let point = DevicePoint::new(100., 50.);
    for button in [
        MouseButton::Primary,
        MouseButton::Auxiliary,
        MouseButton::Secondary,
    ] {
        click_at_point(&webview, point, button);
    }
    leave_window(&webview);
    servo_test.spin(|| webview.page_title().as_deref() != Some("left"));

    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), "[...seen].sort().join()"),
        Ok(JSValue::String(
            "auxclick 1,click 1,contextmenu 0,mousedown 1,mouseup 1,pointerdown 0,\
             pointerenter 0,pointerleave 0,pointermove 0,pointerout 0,pointerover 0,pointerup 0"
                .into()
        ))
    );
}

/// A page that logs the boundary events of these elements and its `mousemove`.
fn logging_page(servo_test: &ServoTest, body: &str) -> (WebView, Rc<WebViewDelegateImpl>) {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = format!(
        "data:text/html,<!DOCTYPE html><style> body {{ margin: 0 }} \
         div, iframe {{ display: block; width: 200px; height: 100px; border: 0 }} \
         .over {{ position: absolute; top: 0; left: 0; height: auto }} </style>{body}<script> \
         var log = []; \
         function watch(e) {{ \
         for (const type of ['pointerenter', 'mouseenter', 'pointerleave', 'mouseleave']) \
         e.addEventListener(type, () => log.push(type + ' ' + (e.id || e.localName))) }} \
         for (const e of [document.documentElement, ...document.querySelectorAll('body, div')]) \
         watch(e); \
         onmousemove = e => log.push('move ' + e.clientY); \
         onload = () => document.title = 'ready' </script>"
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(&page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(servo_test, &webview, &delegate);
    servo_test.spin(|| webview.page_title().as_deref() != Some("ready"));
    wait_for_webview_scene_to_be_up_to_date(servo_test, &webview);
    servo_test.set_deadline(Duration::from_secs(10));
    (webview, delegate)
}

fn change_page(servo_test: &ServoTest, webview: &WebView, script: &str) {
    evaluate_javascript(servo_test, webview.clone(), script).expect("the page is changed");
    wait_for_webview_scene_to_be_up_to_date(servo_test, webview);
}

/// The element under the pointer is removed: the next move enters what is there now, and
/// does not enter again what stayed around the removed one (issue #2432).
#[test]
fn test_the_pointer_enters_what_is_left_after_a_removal() {
    let servo_test = ServoTest::new();
    let (webview, _delegate) = logging_page(
        &servo_test,
        "<div id=under><div id=deep></div></div>\
         <div id=popup class=over><div id=item></div></div>",
    );

    move_to(&webview, 50.);
    assert_eq!(
        take_log(&servo_test, &webview, "move 50"),
        log_of(&[entered(&["html", "body", "popup", "item"])], "move 50")
    );

    // Only the item goes: the popup around it has been entered already.
    change_page(
        &servo_test,
        &webview,
        "item.remove(); popup.style.height = '100px'",
    );
    move_to(&webview, 60.);
    assert_eq!(take_log(&servo_test, &webview, "move 60"), "move 60");

    change_page(&servo_test, &webview, "popup.remove()");
    move_to(&webview, 70.);
    assert_eq!(
        take_log(&servo_test, &webview, "move 70"),
        log_of(&[entered(&["under", "deep"])], "move 70")
    );

    // An element that removes itself while the move onto it is being handled.
    change_page(
        &servo_test,
        &webview,
        "const trap = document.createElement('div'); trap.id = 'trap'; trap.className = 'over'; \
         trap.style.height = '100px'; document.body.append(trap); watch(trap); \
         trap.onmousemove = () => trap.remove()",
    );
    move_to(&webview, 80.);
    assert_eq!(
        take_log(&servo_test, &webview, "move 80"),
        log_of(&[left(&["deep", "under"]), entered(&["trap"])], "move 80")
    );
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
    move_to(&webview, 90.);
    assert_eq!(
        take_log(&servo_test, &webview, "move 90"),
        log_of(&[entered(&["under", "deep"])], "move 90")
    );
}

/// A popup with a frame closes under the pointer, which went into the frame from the popup.
#[test]
fn test_the_pointer_enters_what_is_left_after_a_frame_is_removed() {
    let servo_test = ServoTest::new();
    let (webview, _delegate) = logging_page(
        &servo_test,
        "<div id=under style='height:300px'><div id=deep style='height:300px'></div></div>\
         <div id=popup class=over><div id=head></div>\
         <iframe srcdoc=\"<body style='margin:0;height:100px' \
         onmousemove='parent.log.push(1 && `frame`)'>\"></iframe></div>",
    );

    move_to(&webview, 50.);
    assert_eq!(
        take_log(&servo_test, &webview, "move 50"),
        log_of(&[entered(&["html", "body", "popup", "head"])], "move 50")
    );
    move_to(&webview, 150.);
    assert_eq!(take_log(&servo_test, &webview, "frame"), "frame");

    change_page(&servo_test, &webview, "popup.remove()");
    move_to(&webview, 160.);
    assert_eq!(
        take_log(&servo_test, &webview, "move 160"),
        log_of(&[entered(&["under", "deep"])], "move 160")
    );
}

/// A button pressed on the page and released outside it: the page, or the frame it was pressed
/// in, gets the release, and then the leave (issue #2432).
#[test]
fn test_a_release_outside_the_page_comes_before_the_leave() {
    let servo_test = ServoTest::new();
    let (webview, _delegate) = logging_page(
        &servo_test,
        "<div id=slider></div>\
         <iframe srcdoc=\"<body style='margin:0;height:100px'><script>\
         const tell = what => parent.log.push('frame ' + what); \
         onmousedown = () => tell('down'); onmouseup = e => tell('up ' + e.clientY); \
         document.documentElement.onmouseleave = () => tell('left') </script>\"></iframe>\
         <script>onmousedown = () => log.push('down'); onclick = () => log.push('click'); \
         onmouseup = e => log.push('up ' + e.target.localName + ' ' + e.clientY)</script>",
    );
    let button = |action, y| {
        webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
            action,
            MouseButton::Primary,
            DevicePoint::new(50., y).into(),
        )));
    };

    move_to(&webview, 50.);
    // Near enough to the edge for a click, which a release outside is not.
    button(MouseButtonAction::Down, 5.);
    button(MouseButtonAction::Up, -3.);
    leave_window(&webview);
    let mut expected = entered(&["html", "body", "slider"]);
    expected.extend(["move 50".into(), "down".into(), "up html -3".into()]);
    expected.extend(left(&["slider", "body"]));
    expected.extend(left(&["html"]));
    assert_eq!(
        take_log(&servo_test, &webview, "mouseleave html"),
        expected.join(",")
    );

    move_to(&webview, 150.);
    button(MouseButtonAction::Down, 150.);
    button(MouseButtonAction::Up, -20.);
    leave_window(&webview);
    assert_eq!(
        take_log(&servo_test, &webview, "frame left"),
        "frame down,frame up -120,frame left"
    );
}

/// The frame under the pointer is removed, and the pointer leaves the window without a move:
/// the page around the frame is told (issue #2432).
#[test]
fn test_the_pointer_leaves_the_window_after_its_frame_is_removed() {
    let servo_test = ServoTest::new();
    let (webview, _delegate) = logging_page(
        &servo_test,
        "<div id=popup><div id=head></div><iframe srcdoc=\"<body style='margin:0;height:100px' \
         onmousemove='parent.log.push(1 && `frame`)'>\"></iframe></div>",
    );

    move_to(&webview, 50.);
    assert_eq!(
        take_log(&servo_test, &webview, "move 50"),
        log_of(&[entered(&["html", "body", "popup", "head"])], "move 50")
    );
    move_to(&webview, 150.);
    assert_eq!(take_log(&servo_test, &webview, "frame"), "frame");

    change_page(
        &servo_test,
        &webview,
        "document.querySelector('iframe').remove()",
    );
    leave_window(&webview);
    assert_eq!(
        take_log(&servo_test, &webview, "mouseleave html"),
        left(&["head", "popup", "body", "html"]).join(",")
    );
}

/// An element removes itself while the pointer moves off it: the element moved onto is not
/// entered a second time by the next move (issue #2432).
#[test]
fn test_the_pointer_is_over_once_after_the_old_target_removes_itself() {
    let servo_test = ServoTest::new();
    let (webview, _delegate) = logging_page(
        &servo_test,
        "<div id=under style='height:300px'></div>\
         <div id=tip class=over style='height:100px'></div>",
    );
    change_page(
        &servo_test,
        &webview,
        "onmouseover = e => log.push('over ' + e.target.id); \
         tip.addEventListener('mouseleave', () => tip.remove())",
    );

    move_to(&webview, 50.);
    let mut expected = vec!["over tip".to_owned()];
    expected.extend(entered(&["html", "body", "tip"]));
    assert_eq!(
        take_log(&servo_test, &webview, "move 50"),
        log_of(&[expected], "move 50")
    );

    move_to(&webview, 150.);
    let mut expected = left(&["tip"]);
    expected.push("over under".to_owned());
    expected.extend(entered(&["under"]));
    assert_eq!(
        take_log(&servo_test, &webview, "move 150"),
        log_of(&[expected], "move 150")
    );

    move_to(&webview, 160.);
    assert_eq!(take_log(&servo_test, &webview, "move 160"), "move 160");
}
