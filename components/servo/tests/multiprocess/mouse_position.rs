// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where the mouse is (issue #2687): `offsetX`/`offsetY` from the padding edge of the target,
//! and `movementX`/`movementY` from one move to the next. The numbers are the ones that Edge
//! gives for the same page and the same moves, where the comments do not say otherwise.

use dpi::PhysicalSize;
use euclid::Scale;
use servo::{
    InputEvent, JSValue, MouseButton, MouseButtonAction, MouseButtonEvent, MouseMoveEvent, WebView,
    WebViewBuilder,
};
use servo_config::opts;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript, wait_for_webview_scene_to_be_up_to_date,
};
use crate::wait_for_title;

tests![
    test_mouse_position_and_movement_at_100_percent,
    test_mouse_position_and_movement_at_150_percent,
    test_mouse_position_and_movement_at_200_percent,
];

const PAGE: &str = r#"<!DOCTYPE html><meta charset=utf-8><title>loading</title>
<style>
  body { margin: 0 }
  div.c { position: absolute; width: 60px; height: 40px }
  #box { left: 20px; top: 20px; border: 0 solid; border-width: 7px 0 0 9px; padding: 20px }
  #frac { left: 200.4px; top: 20.6px; border-left: 3px solid }
  #sc { left: 320px; top: 20px; width: 100px; height: 100px; overflow: scroll; border: 5px solid }
  #inner { width: 300px; height: 300px; margin: 10px }
  #tr { left: 20px; top: 160px; transform: translate(30px, 10px); border: 5px solid }
  #rot { left: 160px; top: 160px; transform: rotate(90deg); border-left: 5px solid }
  #scl { left: 300px; top: 160px; transform: scale(2); transform-origin: 0 0; border: 5px solid }
  #par { left: 460px; top: 160px; width: 80px; transform: rotate(180deg) }
  #kid { margin: 5px; width: 40px; height: 20px }
  #line { position: absolute; left: 20px; top: 340px; width: 200px; border: 4px solid }
  #before { display: inline-block; width: 50px; height: 10px }
  #span { border-left: 6px solid; padding-left: 30px }
  svg { position: absolute; left: 240px; top: 390px; border: 5px solid }
  iframe { position: absolute; left: 360px; top: 390px; width: 200px; height: 120px;
           border: 6px solid; padding: 8px }
  #tall { position: absolute; top: 0; left: 0; width: 1px; height: 3000px }
</style>
<div class=c id=box></div>
<div class=c id=frac></div>
<div class=c id=sc><div id=inner></div></div>
<div class=c id=tr></div>
<div class=c id=rot></div>
<div class=c id=scl></div>
<div class=c id=par><div id=kid></div></div>
<div id=line><span id=before></span><span id=span>text</span></div>
<svg width=80 height=60><rect id=rect x=20 y=10 width=50 height=40 /></svg>
<iframe id=frame srcdoc="<!DOCTYPE html><body style='margin:0'>
<div id=f style='position:absolute;left:10px;top:10px;width:100px;height:60px;border:4px solid'></div>
<script>for (const t of ['mousedown','mousemove','pointermove'])
  addEventListener(t, e => parent.rec(e, 'frame:'), true);</script>"></iframe>
<div id=tall></div>
<script>
  window.log = [];
  window.rec = (e, prefix = '') => log.push([prefix + e.type, e.target.id || e.target.nodeName,
    e.offsetX, e.offsetY, e.movementX, e.movementY].join(' '));
  for (const t of ['mousedown', 'mousemove', 'pointermove', 'pointerdown'])
    addEventListener(t, e => rec(e), true);
  onload = () => {
    document.getElementById('sc').scrollTo(30, 40);
    document.title = 'loaded';
  };
  // What is read during a dispatch stays; what is not is `pageX`, `pageY`.
  window.kept = () => {
    const box = document.getElementById('box'), said = [];
    const read = new MouseEvent('x', {clientX: 100, clientY: 200});
    box.addEventListener('x', () => read.offsetX + read.offsetY, {once: true});
    box.dispatchEvent(read);
    const unread = new MouseEvent('y', {clientX: 100, clientY: 200});
    box.dispatchEvent(unread);
    // A click that a script makes has no place on the screen.
    box.addEventListener('click', event => {
      said.push(event.offsetX, event.offsetY);
    }, {once: true});
    box.click();
    const before = [read.offsetX, read.offsetY, unread.offsetX, unread.offsetY, ...said];
    // Initialised again, the event no longer says what was read of it.
    read.initMouseEvent('x', true, true, window, 0, 0, 0, 30, 40,
      false, false, false, false, 0, null);
    return [...before, read.offsetX, read.offsetY].join(' ');
  };
  window.synthetic = () => ['box', 'tr', 'scl', 'rect', 'BODY'].map(id => {
    const element = id == 'BODY' ? document.body : document.getElementById(id);
    const event = new MouseEvent('x', {clientX: 100, clientY: 200, movementX: 3.5, movementY: -2});
    let seen;
    element.addEventListener('x', () => seen = [id, event.offsetX, event.offsetY], {once: true});
    element.dispatchEvent(event);
    return [...seen, event.movementX, event.movementY].join(' ');
  }).join(', ');
</script>"#;

struct Page {
    servo_test: ServoTest,
    webview: WebView,
    scale: f32,
}

impl Page {
    fn new(scale: f32) -> Self {
        let servo_test = ServoTest::new_with_builder(|builder| {
            let mut opts = opts::Opts::default();
            opts.multiprocess = true;
            builder.opts(opts)
        });
        let delegate = std::rc::Rc::new(WebViewDelegateImpl::default());
        // A URL drops line ends, and a `//` comment would then take the rest of the script.
        let address = PAGE
            .replace('%', "%25")
            .replace('#', "%23")
            .replace('\n', "%0A");
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate)
            .hidpi_scale_factor(Scale::new(scale))
            .url(Url::parse(&format!("data:text/html,{address}")).expect("an address"))
            .build();
        webview.resize(PhysicalSize::new(
            (700. * scale) as u32,
            (600. * scale) as u32,
        ));
        assert!(wait_for_title(&servo_test, &webview, "loaded"));
        wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
        Page {
            servo_test,
            webview,
            scale,
        }
    }

    fn script(&self, script: &str) -> String {
        match evaluate_javascript(&self.servo_test, self.webview.clone(), script) {
            Ok(JSValue::String(answer)) => answer,
            other => panic!("{script}: {other:?}"),
        }
    }

    fn point(&self, x: f32, y: f32) -> DevicePoint {
        DevicePoint::new(x * self.scale, y * self.scale)
    }

    /// The lines of the log that start with `kind`, once `kind` has come.
    fn lines_after(&self, event: InputEvent, kind: &str) -> Vec<String> {
        self.script("log.length = 0, ''");
        self.webview.notify_input_event(event);
        self.servo_test.spin_for(
            || format!("a {kind}"),
            || {
                !self
                    .script("log.join('\\n')")
                    .lines()
                    .any(|line| line.starts_with(kind))
            },
        );
        self.script("log.join('\\n')")
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Move to `(x, y)`: what `mousemove` says, which `pointermove` has to say too.
    fn move_to(&self, x: f32, y: f32, frame: &str) -> String {
        let lines = self.lines_after(
            InputEvent::MouseMove(MouseMoveEvent::new(self.point(x, y).into())),
            &format!("{frame}mousemove"),
        );
        let after = |kind: &str| {
            let kind = format!("{frame}{kind} ");
            lines
                .iter()
                .find_map(|line| line.strip_prefix(&kind))
                .unwrap_or_else(|| panic!("no {kind}in {lines:?}"))
                .to_owned()
        };
        let mouse = after("mousemove");
        assert_eq!(after("pointermove"), mouse, "at ({x}, {y})");
        mouse
    }

    /// Target, `offsetX` and `offsetY` at `(x, y)`.
    fn offset_at(&self, x: f32, y: f32, frame: &str) -> String {
        let line = self.move_to(x, y, frame);
        line.split(' ').take(3).collect::<Vec<_>>().join(" ")
    }

    fn button_event(&self, action: MouseButtonAction, x: f32, y: f32) -> InputEvent {
        InputEvent::MouseButton(MouseButtonEvent::new(
            action,
            MouseButton::Primary,
            self.point(x, y).into(),
        ))
    }
}

fn mouse_position_and_movement(scale: f32) {
    let page = Page::new(scale);

    // All of them, then one comparison: a failure names every place that is wrong.
    let mut results = vec![
        (
            page.script("synthetic()"),
            "box 71 173 3.5 -2, tr 45 25 3.5 -2, scl -105 15 3.5 -2, \
             rect -145 -195 3.5 -2, BODY 100 200 3.5 -2",
        ),
        (page.script("kept()"), "71 173 100 200 0 0 30 40"),
    ];
    for (x, y, expected) in [
        (70., 60., "box 41 33"),
        // On the border: left of and above the padding edge.
        (23., 50., "box -6 23"),
        (230., 40., "frac 27 19"),
        // What is scrolled does not count for the scroller itself, and does for its child.
        // Taken on its left border: where Edge's scrollbar is, there is none here.
        (322., 28., "sc -3 3"),
        (350., 60., "inner 45 65"),
        (80., 200., "tr 25 25"),
        // At 150 percent the 5px border is 7 device pixels wide, and Edge too says 22.
        (
            190.,
            170.,
            if scale == 1.5 {
                "rot 18 22"
            } else {
                "rot 18 23"
            },
        ),
        (350., 210., "scl 20 20"),
        (500., 180., "kid 35 15"),
        // A shape in an `svg` is measured from the `svg`.
        (290., 420., "svg 45 25"),
        (600., 10., "HTML 600 10"),
    ] {
        results.push((page.offset_at(x, y, ""), expected));
    }
    // An inline box: from its own padding edge, as CSSOM View says. Edge measures from the
    // block around it. The height of the line depends on the font.
    let span = page.offset_at(90., 352., "");
    let span = span.rsplit_once(' ').map_or("", |(start, _)| start);
    results.push((span.to_owned(), "span 10"));

    // How far the pointer came, in CSS pixels.
    page.move_to(100., 100., "");
    results.push((page.move_to(110., 105., ""), "box 81 78 10 5"));
    results.push((page.move_to(117., 99., ""), "box 88 72 7 -6"));
    results.push((page.move_to(125., 101., ""), "box 96 74 8 2"));
    // Only a move says how far.
    let down = page.lines_after(
        page.button_event(MouseButtonAction::Down, 125., 101.),
        "mousedown",
    );
    results.push((
        down.join(", "),
        "pointerdown box 96 74 0 0, mousedown box 96 74 0 0",
    ));
    results.push((page.move_to(130., 111., ""), "HTML 130 111 5 10"));
    page.webview
        .notify_input_event(page.button_event(MouseButtonAction::Up, 130., 111.));

    // A frame is told nothing of where the pointer was outside it, and neither is the page of
    // where it was in the frame.
    page.move_to(345., 450., "");
    results.push((page.move_to(390., 450., "frame:"), "f 2 32 0 0"));
    results.push((page.move_to(400., 447., "frame:"), "f 12 29 10 -3"));
    results.push((page.move_to(345., 450., ""), "HTML 345 450 0 0"));
    results.push((page.move_to(355., 450., ""), "HTML 355 450 10 0"));

    // With the page scrolled.
    page.script("scrollTo(0, 7), ''");
    wait_for_webview_scene_to_be_up_to_date(&page.servo_test, &page.webview);
    results.push((page.offset_at(70., 60., ""), "box 41 40"));
    results.push((page.offset_at(350., 210., ""), "scl 20 24"));
    results.push((page.offset_at(404., 429., "frame:"), "f 16 18"));

    let (got, expected): (Vec<_>, Vec<_>) = results.into_iter().unzip();
    assert_eq!(got, expected);
}

fn test_mouse_position_and_movement_at_100_percent() {
    mouse_position_and_movement(1.);
}

fn test_mouse_position_and_movement_at_150_percent() {
    mouse_position_and_movement(1.5);
}

fn test_mouse_position_and_movement_at_200_percent() {
    mouse_position_and_movement(2.);
}
