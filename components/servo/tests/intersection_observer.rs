/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! An `IntersectionObserver` with a `delay` holds back the targets that are not due, and
//! nothing else. It asks them again when they are due, also on a page that stands still.
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// Counts the rendering updates that the script thread plans for itself. A page that
/// stands still must not have any, or the processor does not sleep.
struct PlannedUpdates(AtomicUsize);

static PLANNED_UPDATES: PlannedUpdates = PlannedUpdates(AtomicUsize::new(0));

impl log::Log for PlannedUpdates {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target().starts_with("script::")
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) &&
            record.args().to_string() == "Scheduling ScriptThread animation frame."
        {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn flush(&self) {}
}

/// Two elements in view. `observe(name, ids, options)` writes what an observer is told
/// into `told`, and `frames` lets some rendering updates and the tasks after them pass.
/// `sleep` waits without asking for a rendering update.
const PAGE: &str = "data:text/html,<!DOCTYPE html>\
<div id=a style='width:50px;height:50px'></div>\
<div id=b style='width:50px;height:50px'></div>\
<script>\
window.told = [];\
window.done = false;\
window.observe = (name, ids, options) => {\
  const observer = new IntersectionObserver(entries => {\
    for (const e of entries) told.push(name + ':' + e.target.id + ':' + e.isIntersecting);\
  }, options);\
  for (const id of ids) observer.observe(document.getElementById(id));\
  return observer;\
};\
window.sleep = ms => new Promise(resolve => setTimeout(resolve, ms));\
window.frames_ = async () => {\
  for (let i = 0; i < 10; i++) {\
    await new Promise(resolve => requestAnimationFrame(resolve));\
    await new Promise(resolve => setTimeout(resolve));\
  }\
};\
</script>";

/// Run `script` (the body of an async function) in [`PAGE`] and return what was told.
/// Then leave the page alone for a second: with nothing left to tell, it must plan no
/// rendering update.
fn told_after(script: &str) -> String {
    log::set_logger(&PLANNED_UPDATES).expect("Each test runs in its own process");
    log::set_max_level(log::LevelFilter::Debug);

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.dom_intersection_observer_enabled = true;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(PAGE).unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    evaluate_javascript(
        &servo_test,
        webview.clone(),
        format!("(async () => {{ {script} window.done = true; }})();"),
    )
    .expect("The script of the test starts");
    servo_test.spin(|| {
        evaluate_javascript(&servo_test, webview.clone(), "window.done") !=
            Ok(JSValue::Boolean(true))
    });

    assert!(
        PLANNED_UPDATES.0.load(Ordering::Relaxed) > 0,
        "The planning of rendering updates is not seen, so nothing can be said about it"
    );
    // The clone keeps the page open: it closes with the last handle, and a closed page
    // is quiet whatever the engine does.
    let told = match evaluate_javascript(&servo_test, webview.clone(), "told.join(' ')") {
        Ok(JSValue::String(told)) => told,
        other => panic!("Expected a string, got {other:?}"),
    };

    PLANNED_UPDATES.0.store(0, Ordering::Relaxed);
    let quiet_since = Instant::now();
    servo_test.spin(|| quiet_since.elapsed() < Duration::from_secs(1));
    assert_eq!(
        PLANNED_UPDATES.0.load(Ordering::Relaxed),
        0,
        "A page with nothing left to tell still plans rendering updates"
    );
    told
}

/// A target that is not due must not hold back the targets observed after it.
#[test]
fn test_delayed_target_does_not_hold_back_later_targets() {
    let told = told_after(
        "const observer = observe('delayed', ['a'], { delay: 60000 });\
         await frames_();\
         observer.observe(document.getElementById('b'));\
         await frames_();",
    );
    assert_eq!(told, "delayed:a:true delayed:b:true");
}

/// An observer with a delay must not hold back another observer, whichever came first.
#[test]
fn test_delayed_observer_does_not_hold_back_other_observers() {
    let told = told_after(
        "observe('before', ['a'], {});\
         observe('delayed', ['a'], { delay: 60000 });\
         observe('after', ['a'], {});\
         await frames_();\
         told.length = 0;\
         document.getElementById('a').style.display = 'none';\
         await frames_();",
    );
    assert_eq!(told, "before:a:false after:a:false");
}

/// The page stands still after the change, so nothing but the end of the delay can cause
/// the rendering update that tells it.
#[test]
fn test_change_within_the_delay_is_told_when_the_delay_ends() {
    let told = told_after(
        "const a = document.getElementById('a');\
         a.style.display = 'none';\
         const times = [];\
         new IntersectionObserver(([entry]) => {\
           told.push(entry.isIntersecting);\
           times.push(entry.time);\
           a.style.display = '';\
         }, { delay: 200 }).observe(a);\
         await sleep(1500);\
         told.push(times[1] - times[0] >= 200);",
    );
    assert_eq!(told, "false true true");
}

/// The longest delay there is: longer than the machine has been running.
#[test]
fn test_first_report_is_not_held_back() {
    let told = told_after(
        "observe('delayed', ['a'], { delay: 2147483647 });\
         await frames_();",
    );
    assert_eq!(told, "delayed:a:true");
}

/// Two targets that are due at different times, and nothing changes: neither may ask for
/// a rendering update, or each update would hold back the other one and ask again.
#[test]
fn test_unchanged_targets_do_not_keep_the_page_awake() {
    let told = told_after(
        "const observer = observe('delayed', ['a'], { delay: 500 });\
         await sleep(250);\
         observer.observe(document.getElementById('b'));\
         await sleep(1500);",
    );
    assert_eq!(told, "delayed:a:true delayed:b:true");
}

/// Of the targets of an observer that are held back, the one that is due first sets the
/// time: `a` must not wait for `b`.
#[test]
fn test_each_target_is_told_when_its_own_delay_ends() {
    let told = told_after(
        "const first = {};\
         const observer = new IntersectionObserver(entries => {\
           for (const { target: { id }, time } of entries) {\
             if (!(id in first)) { first[id] = time; continue; }\
             const gap = time - first[id];\
             told.push(id + ':' + (gap >= 1500 && gap < 1900));\
           }\
         }, { delay: 1500 });\
         observer.observe(document.getElementById('a'));\
         await sleep(700);\
         observer.observe(document.getElementById('b'));\
         await sleep(100);\
         document.getElementById('a').style.display = 'none';\
         document.getElementById('b').style.display = 'none';\
         await sleep(2500);",
    );
    assert_eq!(told, "a:true b:true");
}

/// The same between observers: the short delay must not wait for the long one.
#[test]
fn test_each_observer_is_told_when_its_own_delay_ends() {
    let told = told_after(
        "const watch = (name, delay, limit) => {\
           let first;\
           new IntersectionObserver(([{ time }]) => {\
             if (first === undefined) { first = time; return; }\
             told.push(name + ':' + (time - first >= delay && time - first < limit));\
           }, { delay }).observe(document.getElementById('a'));\
         };\
         watch('short', 500, 2000);\
         watch('long', 2500, 4000);\
         await sleep(100);\
         document.getElementById('a').style.display = 'none';\
         await sleep(3500);",
    );
    assert_eq!(told, "short:true long:true");
}

/// Script for [`told_after`]. `frame(document, style, body)` adds an `iframe` of this
/// page's own site and returns its document. `seen(document)` puts a target that fills
/// 100 pixels square into a frame's document and records what its observer of the
/// implicit root is told: whether it intersects, and the intersection rectangle.
const FRAMES: &str = "\
    document.body.textContent = '';\
    window.frame = async (parent, style, body = '') => {\
      const frame = parent.createElement('iframe');\
      frame.style.cssText = 'display:block;position:fixed;margin:0;border:0;' + style;\
      frame.srcdoc = '<!DOCTYPE html><body style=margin:0>' + body;\
      const loaded = new Promise(resolve => frame.onload = resolve);\
      parent.body.append(frame);\
      await loaded;\
      return frame.contentDocument;\
    };\
    window.seen = async inner => {\
      const target = inner.createElement('div');\
      target.style.cssText = 'width:100px;height:100px';\
      inner.body.append(target);\
      new inner.defaultView.IntersectionObserver(([e]) => {\
        const r = e.intersectionRect;\
        told.push(e.isIntersecting + ':' + [r.x, r.y, r.width, r.height].map(Math.round));\
      }).observe(target);\
      await frames_();\
    };";

/// The page of a frame begins at the content box of its `iframe` element, after the
/// border and the padding. The frame hangs over the top left corner of the window, so
/// what is seen of the target tells where the frame's page was placed.
#[test]
fn test_frame_is_placed_by_its_content_box() {
    let told = told_after(&format!(
        "{FRAMES} await seen(await frame(document, \
           'left:-100px;top:-80px;width:200px;height:200px;\
            border:solid;border-width:10px 0 0 10px;padding:30px 0 0 40px'));"
    ));
    // The content box begins at (-50, -40) of the window.
    assert_eq!(told, "true:50,40,50,60");
}

/// The same for a frame in a frame: each `iframe` element adds its border and padding.
#[test]
fn test_frame_in_a_frame_is_placed_by_content_boxes() {
    let told = told_after(&format!(
        "{FRAMES} const outer = await frame(document, \
           'left:-100px;top:-60px;width:300px;height:300px;border:5px solid;padding:15px'); \
         await seen(await frame(outer, \
           'left:0;top:0;width:200px;height:200px;border:5px solid;padding:25px'));"
    ));
    // The content boxes begin at (-80, -40) of the window and at (30, 30) of the outer
    // frame: together at (-50, -10).
    assert_eq!(told, "true:50,10,50,90");
}

/// A `transform` of the `iframe` element moves, scales and turns the frame's page with
/// its padding.
#[test]
fn test_transformed_frame_is_placed_by_its_content_box() {
    let told = told_after(&format!(
        "{FRAMES} const size = 'top:0;width:100px;height:100px;'; \
         await seen(await frame(document, size + \
           'left:-100px;border:10px solid;padding:20px;transform-origin:0 0;\
            transform:scale(2)')); \
         await seen(await frame(document, size + \
           'left:-100px;padding-right:40px;transform:rotate(180deg)')); \
         await seen(await frame(document, size + \
           'left:0;padding:20px;transform:scaleX(0)')); \
         await seen(await frame(document, size + \
           'left:200px;top:200px;padding:20px;transform:rotate(45deg)'));"
    ));
    // Scaled: the content box begins at (-40, 60) and is twice as large, so the left 20
    // pixels of the frame's page are cut off. Turned half round: the left edge of the
    // frame's page is at 40 of the window and its right edge at -60. Scaled to no width:
    // nothing of the page can be seen. Turned an eighth and wholly in view: all of the
    // target, and no more than it, although its bounding box in the window is larger.
    assert_eq!(
        told,
        "true:20,0,80,100 true:0,0,40,100 false:0,0,0,0 true:0,0,100,100"
    );
}

/// A frame that is turned edge-on shows nothing of its page, also when the line that is left
/// of it is neither level nor upright, or when it also reaches past the viewer. A frame of
/// no size is not turned, and its target still counts as seen, at its edge.
#[test]
fn test_frame_turned_edge_on_shows_nothing() {
    let told = told_after(&format!(
        "{FRAMES} const size = 'left:100px;top:100px;width:100px;height:100px;'; \
         await seen(await frame(document, size + 'transform:rotateX(90deg)')); \
         await seen(await frame(document, size + 'transform:rotate(45deg) rotateX(90deg)')); \
         for (const [distance, left, top] of [[200, 0, 20], [100, 10, 100], [50, 10, 20]]) \
           await seen(await frame(document, \
             `left:${{left}}px;top:${{top}}px;width:300px;height:600px;\
              transform:perspective(${{distance}}px) rotateX(90deg)`)); \
         await seen(await frame(document, 'left:100px;top:100px;width:0;height:0'));"
    ));
    assert_eq!(
        told,
        "false:0,0,0,0 false:0,0,0,0 false:0,0,0,0 false:0,0,0,0 false:0,0,0,0 \
         true:0,0,0,0"
    );
}

/// With strong perspective a part of a frame is behind the viewer. What is in front of the
/// viewer is still seen.
#[test]
fn test_frame_that_passes_the_viewer_is_seen_in_front_of_it() {
    let told = told_after(&format!(
        "{FRAMES} await seen(await frame(document, \
           'left:0;top:0;width:200px;height:200px;\
            transform:perspective(20px) rotateY(30deg)'));"
    ));
    // The viewer is passed 40 pixels left of the frame's middle, and the window ends 30
    // pixels left of it.
    assert_eq!(told, "true:70,0,30,100");
}

/// The way back into the frame's page: the bounding box of what is seen of a frame can
/// reach beyond the horizon of the frame's plane, which no point of the page is projected to.
#[test]
fn test_way_back_into_a_frame_with_a_slanted_horizon() {
    let told = told_after(&format!(
        "{FRAMES} await seen(await frame(document, \
           'left:0;top:0;width:200px;height:200px;\
            transform:rotate(45deg) perspective(20px) rotateY(30deg)'));"
    ));
    // What is left of 68 pixels in the frame's page is drawn above or left of the window.
    assert_eq!(told, "true:68,0,32,100");
}

/// Script for [`told_after`]. `apart(style, transform, wanted)` adds a sandboxed `iframe`,
/// which runs apart from this page as a frame of another site does: this page tells it
/// what of it is in view. Its target fills 100 pixels square. Only when the frame says that
/// it sees the target is `transform` set, so that the answer is not from before the frame
/// was told anything. What the frame says is recorded once it is `wanted`, or after five
/// seconds.
const APART: &str = "\
    document.body.textContent = '';\
    window.apart = async (style, transform, wanted) => {\
      const frame = document.createElement('iframe');\
      frame.sandbox = 'allow-scripts';\
      frame.style.cssText = 'display:block;position:fixed;margin:0;border:0;' + style;\
      let said = '';\
      const hear = event => { if (event.source === frame.contentWindow) said = event.data; };\
      addEventListener('message', hear);\
      frame.srcdoc = `<!DOCTYPE html><body style=margin:0>\
        <div style=width:100px;height:100px></div><script>\
        const threshold = Array.from({ length: 101 }, (_, i) => i / 100);\
        new IntersectionObserver(entries => {\
          const e = entries[entries.length - 1], r = e.intersectionRect;\
          parent.postMessage(\
            e.isIntersecting + ':' + [r.x, r.y, r.width, r.height].map(Math.round), '*');\
        }, { threshold }).observe(document.querySelector('div'));\
        </` + 'script>';\
      document.body.append(frame);\
      const until = async done => { for (let i = 0; i < 100 && !done(); i++) await sleep(50); };\
      await until(() => said.startsWith('true'));\
      if (!said.startsWith('true')) told.push('never-seen');\
      frame.style.transform = transform;\
      await until(() => said === wanted);\
      told.push(said);\
      removeEventListener('message', hear);\
      frame.remove();\
    };";

/// As [`test_frame_turned_edge_on_shows_nothing`], for a frame that runs apart.
#[test]
fn test_frame_apart_turned_edge_on_shows_nothing() {
    let told = told_after(&format!(
        "{APART} const size = 'left:100px;top:100px;width:100px;height:100px'; \
         const hidden = 'false:0,0,0,0'; \
         await apart(size, 'rotate(45deg) rotateX(90deg)', hidden); \
         for (const [distance, left, top] of [[200, 0, 20], [100, 10, 100], [50, 10, 20]]) \
           await apart(`left:${{left}}px;top:${{top}}px;width:300px;height:600px`, \
             `perspective(${{distance}}px) rotateX(90deg)`, hidden);"
    ));
    assert_eq!(
        told,
        "false:0,0,0,0 false:0,0,0,0 false:0,0,0,0 false:0,0,0,0"
    );
}

/// As [`test_frame_that_passes_the_viewer_is_seen_in_front_of_it`], for a frame that runs
/// apart.
#[test]
fn test_frame_apart_that_passes_the_viewer_is_seen_in_front_of_it() {
    let told = told_after(&format!(
        "{APART} await apart('left:0;top:0;width:200px;height:200px', \
           'perspective(20px) rotateY(30deg)', 'true:70,0,30,100');"
    ));
    assert_eq!(told, "true:70,0,30,100");
}

/// What a frame that runs apart is told is in the coordinates of its page, also when the
/// frame is turned: the left edge of its page is then on the right. The frame is also moved,
/// as it is told again only when the share of its target that is seen changes. It is below
/// the top of the window, so that the coordinates of the two pages differ.
#[test]
fn test_frame_apart_turned_round_is_told_its_own_coordinates() {
    let told = told_after(&format!(
        "{APART} await apart('left:-60px;top:40px;width:100px;height:100px', \
           'translateX(20px) rotate(180deg)', 'true:0,0,60,100');"
    ));
    assert_eq!(told, "true:0,0,60,100");
}
