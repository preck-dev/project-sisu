// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A display list that holds only what is near the visible area (issue #2357): which boxes are
//! left out of it, and which are listed however far away they are.
//!
//! Every page here has a box far below the visible area, `#far`, and what is around it differs.
//! Only the box that ends the page is left out beside it, unless the test says otherwise.

use std::rc::Rc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use servo::{
    InputEvent, JSValue, Key, KeyState, KeyboardEvent, MouseButton, MouseButtonAction,
    MouseButtonEvent, NamedKey, Preferences, Scroll, WebView, WebViewBuilder,
};
use url::Url;
use webrender_api::units::{DevicePoint, DeviceVector2D};

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

fn open(source: &str, interest_area: &str) -> (ServoTest, WebView) {
    open_with(source, interest_area, |_| {})
}

fn open_with(
    source: &str,
    interest_area: &str,
    set: impl FnOnce(&mut Preferences) + 'static,
) -> (ServoTest, WebView) {
    let interest_area = interest_area.to_owned();
    let test = ServoTest::new_with_builder(move |builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_servo_helpers_enabled = true;
        preferences.layout_display_list_interest_area = interest_area;
        set(&mut preferences);
        builder.preferences(preferences)
    });
    test.set_deadline(Duration::from_secs(60));
    // A `#` would end the address there.
    let page = source.replace('%', "%25").replace('#', "%23");
    let url = Url::parse(&format!("data:text/html,{page}")).unwrap();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(test.servo(), test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    webview.show();
    webview.resize(PhysicalSize::new(500, 500));
    test.spin(move || !delegate.new_frame_ready.get());
    (test, webview)
}

fn number(test: &ServoTest, webview: &WebView, script: &str) -> f64 {
    match evaluate_javascript(test, webview.clone(), script) {
        Ok(JSValue::Number(number)) => number,
        other => panic!("{script} gave {other:?}"),
    }
}

/// How many boxes the list leaves out, after `script` has changed the page.
fn left_out(test: &ServoTest, webview: &WebView, script: &str) -> f64 {
    number(
        test,
        webview,
        &format!(
            "{script}; document.body.style.color = \
             document.body.style.color == 'red' ? 'blue' : 'red'; \
             ServoTestUtils.forceLayout(); ServoTestUtils.leftOutOfLastList()"
        ),
    )
}

/// `#top` starts at the top, so it is always listed. `#far` begins 20,000 pixels below, and the
/// box after it ends the page.
const PAGE: &str = "<!DOCTYPE html><style>\
    body { margin: 0 } \
    div { height: 20px } \
    #top { height: 20000px } \
    </style><div id=top></div><div id=far></div><div></div>";

#[test]
fn test_boxes_far_from_the_visible_area_are_left_out_only_when_asked_for() {
    let (test, webview) = open(PAGE, "always");
    assert_eq!(left_out(&test, &webview, "0"), 2.0);
}

#[test]
fn test_every_box_is_listed_when_the_preference_says_off() {
    let (test, webview) = open(PAGE, "off");
    assert_eq!(left_out(&test, &webview, "0"), 0.0);
}

/// The inspector can highlight any node, also one far away, so its list is whole.
#[test]
fn test_every_box_is_listed_while_the_inspector_highlights_a_node() {
    let (test, webview) = open(PAGE, "always");
    let highlight = "ServoTestUtils.highlightNode(document.getElementById('far'))";
    assert_eq!(left_out(&test, &webview, highlight), 0.0);
    let off = "ServoTestUtils.highlightNode(null)";
    assert_eq!(left_out(&test, &webview, off), 2.0);
}

/// Each of these lets `#far` reach into the listed area, or has a reason to keep it listed.
/// The box after it stays left out.
#[test]
fn test_boxes_that_can_be_seen_or_are_needed_stay_listed() {
    let (test, webview) = open(PAGE, "always");
    let far = "document.getElementById('far')";
    for style in [
        "outline: 30000px solid red",
        "outline: 1px solid red; outline-offset: 30000px",
        "box-shadow: 0 -30000px red",
        "text-shadow: 0 -30000px red",
        "filter: drop-shadow(0 -30000px red)",
        "border: 1px solid; border-image: linear-gradient(red, blue) 1; border-image-outset: 30000px",
        "position: sticky; top: 0",
        "position: fixed",
        "transform: translateY(-20000px)",
        "position: relative; top: -20000px",
        "background-image: url(http://192.0.2.1/never.png)",
    ] {
        let script = format!("{far}.style.cssText = '{style}'");
        assert_eq!(left_out(&test, &webview, &script), 1.0, "{style}");
    }
    // And back again: nothing of the above is kept.
    let script = format!("{far}.style.cssText = ''");
    assert_eq!(left_out(&test, &webview, &script), 2.0);

    for content in [
        "<iframe></iframe>",
        "<div style=\"float: left; width: 1px; margin-top: -20000px\"></div>",
    ] {
        let script = format!("{far}.innerHTML = '{content}'");
        assert_eq!(left_out(&test, &webview, &script), 1.0, "{content}");
    }
}

/// A positioned box is painted on its own, so the box around it says nothing about it.
#[test]
fn test_a_positioned_box_is_judged_apart_from_the_box_around_it() {
    let (test, webview) = open(PAGE, "always");
    let inside = |style: &str| {
        format!("document.getElementById('far').innerHTML = '<div style=\"{style}\"></div>'")
    };
    // Far away too: both, and the box that ends the page.
    let script = inside("position: relative");
    assert_eq!(left_out(&test, &webview, &script), 3.0);
    // In view: only it is listed.
    let script = inside("position: relative; top: -20000px");
    assert_eq!(left_out(&test, &webview, &script), 2.0);
}

/// Boxes inside a filtered box can be shown far from their place.
#[test]
fn test_nothing_inside_a_filtered_box_is_left_out() {
    let (test, webview) = open(PAGE, "always");
    let script = "const far = document.getElementById('far'); \
                  far.style.filter = 'drop-shadow(0 -30000px red)'; \
                  far.innerHTML = '<div></div>'";
    assert_eq!(left_out(&test, &webview, script), 1.0);
}

/// `Paint` is given new values of a moving box without a new list, so its list has to hold it.
#[test]
fn test_a_box_that_an_animation_moves_stays_listed() {
    let (test, webview) = open(PAGE, "always");
    let script = "const sheet = document.createElement('style'); \
                  sheet.textContent = '@keyframes go { from { opacity: 0.9 } to { opacity: 0.1 } }'; \
                  document.head.append(sheet); \
                  document.getElementById('far').style.animation = 'go 1000s linear'";
    left_out(&test, &webview, script);
    // The box is bound once the animation has moved it, which takes some pictures.
    let deadline = Instant::now() + Duration::from_secs(10);
    while left_out(&test, &webview, "0") != 1.0 {
        assert!(Instant::now() < deadline, "The moving box stays left out");
    }
}

/// `overflow: hidden` on both axes with nothing to scroll is no scroll frame, so the content of
/// such a box around the whole page is judged box by box (issue #2357). Any other box that
/// scrolls stays one, also while it has nothing to scroll.
#[test]
fn test_what_is_in_a_hidden_box_with_nothing_to_scroll_is_left_out() {
    let (test, webview) = open(
        "<!DOCTYPE html><style>body { margin: 0 } #wrap { overflow: hidden } \
         #wrap div { height: 20px } #wrap #top { height: 20000px } \
         </style><div id=wrap><div id=top></div><div></div><div></div></div>",
        "always",
    );
    assert_eq!(left_out(&test, &webview, "0"), 2.0);
    for (style, left) in [
        ("overflow: auto", 0.0),
        ("overflow-x: hidden; overflow-y: scroll", 0.0),
        // Something to scroll to: the two boxes at the end of it are far from what it shows.
        ("height: 100px", 2.0),
        ("", 2.0),
    ] {
        let script = format!("document.getElementById('wrap').style.cssText = '{style}'");
        assert_eq!(left_out(&test, &webview, &script), left, "{style}");
    }
}

/// A box whose block is kept moves with what is above it, and what it can scroll to moves with
/// it: it still has nothing to scroll (issue #2357).
#[test]
fn test_a_hidden_box_that_has_moved_still_has_nothing_to_scroll() {
    let (test, webview) = open(
        "<!DOCTYPE html><style>body { margin: 0 } #wrap { overflow: hidden } \
         #above { height: 100px } #wrap div { height: 20px } #wrap #top { height: 20000px } \
         </style><div id=above></div><div id=wrap><div id=top></div><div></div><div></div></div>",
        "always",
    );
    assert_eq!(left_out(&test, &webview, "0"), 2.0);
    for height in ["200px", "50px"] {
        let script = format!("document.getElementById('above').style.height = '{height}'");
        assert_eq!(left_out(&test, &webview, &script), 2.0, "{height}");
    }
}

/// The list that is built after a script has scrolled is cut around the new place.
#[test]
fn test_the_list_is_cut_around_where_the_page_is_scrolled_to() {
    let (test, webview) = open(PAGE, "always");
    // `#top` begins above the area and reaches into it; `#far` and the last box are in view.
    assert_eq!(left_out(&test, &webview, "scrollTo(0, 20000)"), 0.0);
}

/// `#a` starts at the top, `#far` begins 20,000 pixels below it, and the box that ends the page
/// as far below that. From the top, `#far` and what follows it are left out; from `#far`, only
/// `#a` and the last box are.
const PLACES: &str = "<!DOCTYPE html><style>\
    body { margin: 0 } \
    div { height: 20px } \
    .gap { height: 20000px } \
    </style><div id=a></div><div class=gap></div><div id=far></div><div class=gap></div><div></div>\
    <script>\
    function change() { \
        document.body.style.color = document.body.style.color == 'red' ? 'blue' : 'red'; \
        ServoTestUtils.forceLayout(); \
        return ServoTestUtils.leftOutOfLastList(); \
    } \
    </script>";

/// Two lists in quick succession leave a cut one behind.
const BURST: &str = "change(); change()";

/// Waits, without a change to the page, until the last list leaves out `count` boxes.
fn wait_for_left_out(test: &ServoTest, webview: &WebView, count: f64) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while number(test, webview, "ServoTestUtils.leftOutOfLastList()") != count {
        assert!(Instant::now() < deadline, "The list never left out {count}");
    }
}

#[test]
fn test_a_list_is_cut_only_while_lists_follow_each_other_quickly() {
    let (test, webview) = open(PLACES, "burst");
    assert_eq!(number(&test, &webview, BURST), 3.0);
    let pause = "const until = performance.now() + 300; while (performance.now() < until) {}";
    let script = format!("{BURST}; {pause}; change()");
    assert_eq!(number(&test, &webview, &script), 0.0);
}

#[test]
fn test_the_whole_page_is_listed_again_once_it_is_at_rest() {
    // With the preference as it is by default.
    let (test, webview) = open(PLACES, "");
    assert_eq!(number(&test, &webview, BURST), 3.0);
    wait_for_left_out(&test, &webview, 0.0);
}

/// The list of the new place is there when `scrollTo` returns, before `Paint` hears of the
/// scroll.
#[test]
fn test_a_script_that_jumps_gets_a_list_of_the_new_place() {
    let (test, webview) = open(PLACES, "burst");
    let jump = "scrollTo(0, 20020); ServoTestUtils.leftOutOfLastList()";
    // With nothing else to do for layout.
    let script = format!("{BURST}; {jump}");
    assert_eq!(number(&test, &webview, &script), 2.0);
    // With a change that the same reflow takes in.
    let script = format!("scrollTo(0, 0); {BURST}; document.body.style.color = 'green'; {jump}");
    assert_eq!(number(&test, &webview, &script), 2.0);
}

#[test]
fn test_a_page_that_a_script_sends_gliding_gets_a_whole_list_first() {
    let (test, webview) = open(PLACES, "burst");
    let script = format!(
        "{BURST}; scrollTo({{ top: 20020, behavior: 'smooth' }}); \
         ServoTestUtils.leftOutOfLastList()"
    );
    assert_eq!(number(&test, &webview, &script), 0.0);
}

/// With "always", so that the list is cut without a burst.
#[test]
fn test_a_scroll_that_leaves_the_listed_area_brings_a_new_list() {
    let (test, webview) = open(PLACES, "always");
    assert_eq!(number(&test, &webview, "change()"), 3.0);
    webview.notify_scroll_event(
        Scroll::Delta(DeviceVector2D::new(0., 20020.).into()),
        DevicePoint::new(100., 100.).into(),
    );
    wait_for_left_out(&test, &webview, 2.0);
}

/// The drawing side moves the page while the person scrolls it, and lists are still cut.
#[test]
fn test_lists_are_cut_while_the_person_scrolls_too() {
    let (test, webview) = open(PLACES, "burst");
    let deadline = Instant::now() + Duration::from_secs(10);
    // Notch after notch of a wheel: one that comes before `Paint` can tell what is under the
    // pointer scrolls nothing.
    while number(&test, &webview, "scrollY") == 0.0 {
        webview.notify_scroll_event(
            Scroll::Delta(DeviceVector2D::new(0., 10.).into()),
            DevicePoint::new(100., 100.).into(),
        );
        assert!(Instant::now() < deadline, "The page never scrolled");
    }
    assert_eq!(number(&test, &webview, BURST), 3.0);
}

/// `#near` begins six viewports below the top: outside what is listed around a page at rest, and
/// inside what is listed while the person scrolls it.
const NEAR: &str = "<!DOCTYPE html><style>\
    body { margin: 0 } \
    div { height: 20px } \
    .gap { height: 3000px } \
    .far { height: 20000px } \
    </style><div id=a></div><div class=gap></div><div id=near></div><div class=far></div><div></div>\
    <script>\
    function change() { \
        document.body.style.color = document.body.style.color == 'red' ? 'blue' : 'red'; \
        ServoTestUtils.forceLayout(); \
        return ServoTestUtils.leftOutOfLastList(); \
    } \
    </script>";

#[test]
fn test_more_is_listed_while_the_person_scrolls() {
    let (test, webview) = open(NEAR, "burst");
    // At rest `#near`, the box after it and the last box are left out.
    assert_eq!(number(&test, &webview, BURST), 3.0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while number(&test, &webview, "scrollY") == 0.0 {
        webview.notify_scroll_event(
            Scroll::Delta(DeviceVector2D::new(0., 10.).into()),
            DevicePoint::new(100., 100.).into(),
        );
        assert!(Instant::now() < deadline, "The page never scrolled");
    }
    assert_eq!(number(&test, &webview, BURST), 1.0);
}

/// 4,000 rows. `change()` changes one of them and has the page listed again.
const ROWS: &str = "<!DOCTYPE html><style>body { margin: 0 } div { height: 20px } \
    #box { height: 100px; overflow: auto } #box div { height: 400px } \
    </style><div id=box><div></div></div><div id=row></div>\
    <script>\
    for (let i = 0; i < 3999; i++) { document.body.append(document.createElement('div')); } \
    function change() { \
        row.style.color = row.style.color == 'red' ? 'blue' : 'red'; \
        ServoTestUtils.forceLayout(); \
        return ServoTestUtils.leftOutOfLastList(); \
    } \
    </script>";

/// Waits until lists that follow each other quickly are cut again.
fn wait_until_cut_again(test: &ServoTest, webview: &WebView) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while number(test, webview, BURST) == 0.0 {
        assert!(
            Instant::now() < deadline,
            "The lists stay whole after the glide"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn wait_for(test: &ServoTest, webview: &WebView, script: &str, reached: impl Fn(f64) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !reached(number(test, webview, script)) {
        assert!(Instant::now() < deadline, "{script} never got there");
    }
}

fn press(webview: &WebView, key: NamedKey) {
    for state in [KeyState::Down, KeyState::Up] {
        webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
            state,
            Key::Named(key),
        )));
    }
}

/// Presses the key and waits until the page has had it.
fn press_and_wait(test: &ServoTest, webview: &WebView, key: NamedKey) {
    evaluate_javascript(
        test,
        webview.clone(),
        "window.keys = 0; onkeyup = () => keys++",
    )
    .unwrap();
    press(webview, key);
    wait_for(test, webview, "keys", |keys| keys == 1.0);
}

/// Issue #2714.
#[test]
fn test_lists_are_cut_again_after_a_key_has_moved_the_page() {
    let (test, webview) = open(ROWS, "burst");
    evaluate_javascript(
        &test,
        webview.clone(),
        "onkeydown = () => { change(); window.before = change(); }; \
         addEventListener('keyup', () => window.after = ServoTestUtils.leftOutOfLastList())",
    )
    .unwrap();
    press_and_wait(&test, &webview, NamedKey::PageDown);
    // Cut before the key, whole once the glide is asked for.
    assert!(number(&test, &webview, "before") > 0.0);
    assert_eq!(number(&test, &webview, "after"), 0.0);
    evaluate_javascript(&test, webview.clone(), "onkeydown = null").unwrap();
    wait_for(&test, &webview, "scrollY", |y| y > 0.0);
    wait_until_cut_again(&test, &webview);

    // A second key, from a cut list. At the top the key for up has no way to go, and no
    // picture ever moves.
    evaluate_javascript(&test, webview.clone(), "scrollTo(0, 0)").unwrap();
    press_and_wait(&test, &webview, NamedKey::ArrowUp);
    wait_until_cut_again(&test, &webview);
}

/// Issue #2714.
#[test]
fn test_lists_are_cut_again_after_a_smooth_scroll() {
    let (test, webview) = open(ROWS, "burst");
    // Whole before the glide starts, and while it goes on.
    let script = format!(
        "{BURST}; scrollTo({{ top: 2000, behavior: 'smooth' }}); \
         const first = ServoTestUtils.leftOutOfLastList(); change(); first + change()"
    );
    assert_eq!(number(&test, &webview, &script), 0.0);
    wait_for(&test, &webview, "scrollY", |y| y == 2000.0);
    wait_until_cut_again(&test, &webview);
}

/// Issue #2714. A box that glides is stopped by a scroll that jumps, also one to where it is,
/// and the stop is heard as a scroll. A box that stands has nothing to stop.
#[test]
fn test_a_box_glides_no_more_once_it_has_arrived() {
    let (test, webview) = open(ROWS, "burst");
    let run = |script: &str| evaluate_javascript(&test, webview.clone(), script).unwrap();
    run(
        "window.heard = 0; box.addEventListener('scroll', () => heard++); \
         box.scrollTo({ top: 200, behavior: 'smooth' })",
    );
    wait_for(&test, &webview, "box.scrollTop", |top| top == 200.0);
    // Long enough for the last report of the glide.
    let pause = || {
        let until = Instant::now() + Duration::from_millis(500);
        while Instant::now() < until {
            run("0");
        }
    };
    pause();
    run("heard = 0; box.scrollTop = 200");
    pause();
    assert_eq!(number(&test, &webview, "heard"), 0.0);
}

/// Issue #2714. The end of a glide can be heard after the next one has been asked for, and
/// says nothing about that one: a scroll that jumps still has to stop it.
#[test]
fn test_the_late_end_of_a_glide_does_not_end_the_next_one() {
    let (test, webview) = open(ROWS, "burst");
    let run = |script: &str| evaluate_javascript(&test, webview.clone(), script).unwrap();
    // The first glide ends while the script is busy.
    run("box.scrollTo({ top: 200, behavior: 'smooth' }); \
         const until = performance.now() + 600; while (performance.now() < until) {} \
         box.scrollTo({ top: 0, behavior: 'smooth' })");
    // A jump to where script knows the box to be: nothing tells painting of it but the stop.
    let at = number(
        &test,
        &webview,
        "const at = box.scrollTop; box.scrollTop = at; at",
    );
    assert!(at > 0.0, "The second glide has already arrived");
    let until = Instant::now() + Duration::from_millis(800);
    while Instant::now() < until {
        run("0");
    }
    assert_eq!(number(&test, &webview, "box.scrollTop"), at);
}

/// Issue #2938. Takes the thumb of the page's scroll bar after a cut list, and returns what is
/// left out at once, with nothing changed on the page, and what two lists in quick succession
/// then leave out; lets go and waits until such lists are cut again.
fn left_out_while_the_bar_is_held(most_bytes: i64) -> (f64, f64) {
    let (test, webview) = open_with(PLACES, "burst", move |preferences| {
        preferences.gfx_scroll_bars_enabled = true;
        preferences.layout_display_list_held_bar_max_bytes = most_bytes;
    });
    assert_eq!(number(&test, &webview, BURST), 3.0);
    // The thumb is at the top of the right edge.
    let thumb = |action| {
        webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
            action,
            MouseButton::Primary,
            DevicePoint::new(495., 10.).into(),
        )));
    };
    thumb(MouseButtonAction::Down);
    let at_once = number(
        &test,
        &webview,
        "ServoTestUtils.forceLayout(); ServoTestUtils.leftOutOfLastList()",
    );
    let held = number(&test, &webview, BURST);
    thumb(MouseButtonAction::Up);
    assert_eq!(number(&test, &webview, BURST), 3.0, "Let go");
    (at_once, held)
}

#[test]
fn test_no_list_is_cut_while_the_scroll_bar_is_held() {
    assert_eq!(left_out_while_the_bar_is_held(1 << 30), (0.0, 0.0));
}

#[test]
fn test_a_page_too_large_for_whole_lists_is_cut_while_the_scroll_bar_is_held() {
    assert_eq!(left_out_while_the_bar_is_held(0), (3.0, 3.0));
}

/// Issue #2990. The page is short when its last whole list is built, and then gets long: the
/// whole list that its held scroll bar asks for is given up, and a cut one takes its place.
#[test]
fn test_a_page_that_grew_too_long_is_cut_while_the_scroll_bar_is_held() {
    let (test, webview) = open_with(PLACES, "burst", |preferences| {
        preferences.gfx_scroll_bars_enabled = true;
        // Far more than the list of `PLACES`, far less than that of the rows.
        preferences.layout_display_list_held_bar_max_bytes = 32 * 1024;
    });
    // `poke` changes one box only, so that two lists follow each other quickly on a slow build.
    // The second list after the rows is cut, and no whole list saw them.
    let grow = "window.poke = () => { \
                    const a = document.getElementById('a'); \
                    a.style.width = a.style.width == '1px' ? '2px' : '1px'; \
                    ServoTestUtils.forceLayout(); \
                    return ServoTestUtils.leftOutOfLastList(); \
                }; \
                document.body.insertAdjacentHTML('beforeend', \
                    '<div>A row of a long page</div>'.repeat(2000)); \
                poke(); poke()";
    assert!(number(&test, &webview, grow) > 1000.0);
    webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
        MouseButtonAction::Down,
        MouseButton::Primary,
        DevicePoint::new(495., 2.).into(),
    )));
    let at_once = number(
        &test,
        &webview,
        "ServoTestUtils.forceLayout(); ServoTestUtils.leftOutOfLastList()",
    );
    assert!(at_once > 1000.0, "{at_once}");
    let held = number(&test, &webview, "poke(); poke()");
    assert!(held > 1000.0, "{held}");
}

/// `#box` has a scroll bar of its own and holds what `PLACES` holds, on a page that is not long.
const BOXED: &str = "<!DOCTYPE html><style>\
    body { margin: 0 } \
    div { height: 20px } \
    #box { height: 200px; overflow: auto } \
    .gap { height: 20000px } \
    </style><div id=box><div id=a></div><div class=gap></div><div id=far></div>\
    <div class=gap></div><div></div></div>\
    <script>\
    function change() { \
        document.body.style.color = document.body.style.color == 'red' ? 'blue' : 'red'; \
        ServoTestUtils.forceLayout(); \
        return ServoTestUtils.leftOutOfLastList(); \
    } \
    </script>";

const LEFT_OUT: &str = "ServoTestUtils.leftOutOfLastList()";

#[test]
fn test_boxes_far_from_what_a_scroll_frame_shows_are_left_out() {
    let (test, webview) = open(BOXED, "always");
    assert_eq!(number(&test, &webview, "change()"), 3.0);
}

/// The list of the new place is there when the assignment returns.
#[test]
fn test_a_script_that_jumps_in_a_scroll_frame_gets_a_list_of_the_new_place() {
    let (test, webview) = open(BOXED, "burst");
    let jump = "document.getElementById('box').scrollTop = 20020; \
                ServoTestUtils.leftOutOfLastList()";
    let script = format!("{BURST}; {jump}");
    assert_eq!(number(&test, &webview, &script), 2.0);
}

#[test]
fn test_a_scroll_frame_that_a_script_sends_gliding_gets_a_whole_list_first() {
    let (test, webview) = open(BOXED, "burst");
    let script = format!(
        "{BURST}; document.getElementById('box').scrollTo({{ top: 20020, behavior: 'smooth' }}); \
         {LEFT_OUT}"
    );
    assert_eq!(number(&test, &webview, &script), 0.0);
}

/// The box and the page are at different places here: the glide starts where the box is.
#[test]
fn test_a_scroll_frame_with_a_cut_list_glides_from_where_it_is() {
    let (test, webview) = open(BOXED, "burst");
    let script = format!(
        "document.getElementById('box').scrollTop = 5000; {BURST}; \
         window.cut = {LEFT_OUT}; \
         document.getElementById('box').scrollTo({{ top: 20020, behavior: 'smooth' }}); \
         window.at = document.getElementById('box').scrollTop; \
         {LEFT_OUT}"
    );
    assert_eq!(number(&test, &webview, &script), 0.0);
    assert!(number(&test, &webview, "cut") > 0.0);
    assert_eq!(number(&test, &webview, "at"), 5000.0);
}

#[test]
fn test_a_scroll_frame_is_listed_whole_again_once_the_page_is_at_rest() {
    let (test, webview) = open(BOXED, "");
    assert_eq!(number(&test, &webview, BURST), 3.0);
    wait_for_left_out(&test, &webview, 0.0);
}

/// Turns the wheel over the top of the page until `offset` is no longer zero.
fn wheel_until_scrolled(test: &ServoTest, webview: &WebView, delta: f32, offset: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        webview.notify_scroll_event(
            Scroll::Delta(DeviceVector2D::new(0., delta).into()),
            DevicePoint::new(100., 100.).into(),
        );
        if number(test, webview, offset) != 0.0 {
            break;
        }
        assert!(Instant::now() < deadline, "Nothing scrolled");
    }
}

#[test]
fn test_a_scroll_that_leaves_the_listed_area_of_a_scroll_frame_brings_a_new_list() {
    let (test, webview) = open(BOXED, "always");
    assert_eq!(number(&test, &webview, "change()"), 3.0);
    // One turn, as for the page: a second one would take the box to its end.
    webview.notify_scroll_event(
        Scroll::Delta(DeviceVector2D::new(0., 20020.).into()),
        DevicePoint::new(100., 100.).into(),
    );
    wait_for_left_out(&test, &webview, 2.0);
}

/// `#near` begins six viewports of the box below its top: outside what is listed around a box at
/// rest, and inside what is listed while the person scrolls it.
#[test]
fn test_more_of_a_scroll_frame_is_listed_while_the_person_scrolls_it() {
    let (test, webview) = open(
        &BOXED.replace(
            "<div id=a></div>",
            "<div id=a></div><div style='height: 1200px'></div><div></div>",
        ),
        "burst",
    );
    // `#near`, the gap after it, `#far`, the other gap and the last box.
    assert_eq!(number(&test, &webview, BURST), 5.0);
    wheel_until_scrolled(
        &test,
        &webview,
        10.,
        "document.getElementById('box').scrollTop",
    );
    assert_eq!(number(&test, &webview, BURST), 3.0);
}

/// An area inside an area: each is cut around what it shows itself.
#[test]
fn test_a_scroll_frame_inside_a_scroll_frame_is_cut_too() {
    let (test, webview) = open(
        "<!DOCTYPE html><style>body { margin: 0 } div { height: 20px } \
         #outer { height: 300px; overflow: auto } #inner { height: 200px; overflow: auto } \
         .gap { height: 20000px }</style>\
         <div id=outer><div id=inner><div class=gap></div><div></div></div>\
         <div class=gap></div><div></div></div>",
        "always",
    );
    // The last box of each; the gap of the outer one reaches into what it shows.
    assert_eq!(left_out(&test, &webview, "0"), 2.0);
    // The inner one alone jumps to its end.
    let script = "document.getElementById('inner').scrollTop = 20000";
    assert_eq!(left_out(&test, &webview, script), 1.0);
    // The outer one too. The inner one stays listed: what it holds reaches to where the outer
    // one now is, so only its own rule applies to what is in it.
    let script = "document.getElementById('outer').scrollTop = 20000";
    assert_eq!(left_out(&test, &webview, script), 0.0);
}

/// The boxes of a scroll frame under a transform are placed by it, and judged in its own
/// coordinates.
#[test]
fn test_a_scroll_frame_in_a_moved_box_is_cut_around_what_it_shows() {
    let (test, webview) = open(
        &BOXED
            .replace(
                "<div id=box>",
                "<div style='transform: translateY(100px); height: 200px'><div id=box>",
            )
            .replace("<div></div></div>", "<div></div></div></div>"),
        "always",
    );
    assert_eq!(number(&test, &webview, "change()"), 3.0);
    let script = "document.getElementById('box').scrollTop = 20020; change()";
    assert_eq!(number(&test, &webview, script), 2.0);
}

/// A box that goes while it glides sends no end of its glide, and must not keep lists whole.
#[test]
fn test_lists_are_cut_again_after_a_gliding_box_has_gone() {
    let (test, webview) = open(ROWS, "burst");
    let run = |script: &str| evaluate_javascript(&test, webview.clone(), script).unwrap();
    run("box.scrollTo({ top: 200, behavior: 'smooth' }); box.remove()");
    wait_until_cut_again(&test, &webview);
}
