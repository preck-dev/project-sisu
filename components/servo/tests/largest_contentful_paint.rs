/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Largest Contententful Paint JS API unit tests.
use std::rc::Rc;
use std::thread::sleep;
use std::time::Duration;

use euclid::Point2D;
use servo::{InputEvent, JSValue, MouseButton, MouseMoveEvent, WebView, WebViewBuilder};
use servo_config::prefs::Preferences;
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

// Page with a single 50x50 red square image using a data URL.
static DATA_URL_FOR_PAGE_WITH_SINGLE_RED_SQUARE: &str = "data:text/html,<!DOCTYPE html>\
<div><img src='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEklEQVQIW2P8z8AARAwMjDAGACwBA/+8RVWvAAAAAElFTkSuQmCC'\
style='width: 50px; height: 50px;'></div>";

// Observer script that buffers all largest-contentful-paint entries
// into `window.lcpEntries`.
static OBSERVER_SCRIPT: &str = "
    window.lcpEntries = [];
    new PerformanceObserver(list => {
        window.lcpEntries.push(...list.getEntries());
    }).observe({type: 'largest-contentful-paint', buffered: true});
";

// Script that appends a 100x100 image and sets `window.image2Done` once it has
// been loaded and painted.
static APPEND_LARGER_IMAGE_SCRIPT: &str = r#"
    window.image2Done = false;
    (async () => {
        const img = document.createElement('img');
        img.id = 'image2';
        img.style.width = '100px';
        img.style.height = '100px';
        img.src = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAYAAACNMs+9AAAAFElEQVR4nGP4z8DwnxjMMKqQvgoBksPHOas6/LEAAAAASUVORK5CYII=';
        document.body.appendChild(img);
        await new Promise(resolve => { img.addEventListener('load', resolve); });
        await new Promise(resolve => requestAnimationFrame(() => resolve()));
        window.image2Done = true;
    })();
"#;

fn lcp_entry_count(servo_test: &ServoTest, webview: &WebView) -> usize {
    match evaluate_javascript(&servo_test, webview.clone(), "window.lcpEntries.length;")
        .expect("Should always be able to get LCP count")
    {
        JSValue::Number(number) => return number as usize,
        value => unreachable!("Got an unexpected lcpEntries value: {value:?}"),
    }
}

#[test]
fn test_largest_contentful_paint_js_api() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.largest_contentful_paint_enabled = true;
        builder.preferences(preferences)
    });

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(DATA_URL_FOR_PAGE_WITH_SINGLE_RED_SQUARE).unwrap())
        .build();

    // Wait for the page to load and render before evaluating the LCP to ensure we don't miss LCP candidate.
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    if let Err(err) = evaluate_javascript(&servo_test, webview.clone(), OBSERVER_SCRIPT) {
        panic!("Failed to evaluate LCP observer script: {:?}", err);
    }

    // The single image should produce exactly one LCP entry.
    while lcp_entry_count(&servo_test, &webview) == 0 {
        sleep(Duration::from_millis(1));
    }
    assert_eq!(lcp_entry_count(&servo_test, &webview), 1);

    // Check the entry's fields.
    let lcp = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "window.lcpEntries[0].toJSON();",
    );
    if let Ok(JSValue::Object(obj)) = lcp {
        assert_eq!(
            obj.get("name"),
            Some(JSValue::String(String::new())).as_ref()
        );
        assert_eq!(obj.get("duration"), Some(JSValue::Number(0.0)).as_ref());
        assert_eq!(
            obj.get("entryType"),
            Some(JSValue::String("largest-contentful-paint".into())).as_ref()
        );
        assert_eq!(obj.get("size"), Some(JSValue::Number(4.0)).as_ref());
        assert!(obj.get("renderTime").is_some());
        assert!(obj.get("loadTime").is_some());
        // The entry's element should be present while the image is attached.
        assert!(obj.get("element") != Some(JSValue::Null).as_ref());
    } else {
        panic!("No entries for Largest Contentful Paint were recorded.");
    }

    // Removing the image detaches it from the DOM, so the entry's element
    // should become null and its id should become the empty string.
    if let Err(err) = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.querySelector('img').remove();",
    ) {
        panic!("Failed to remove the image: {:?}", err);
    }
    assert_eq!(
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "window.lcpEntries[0].element === null;"
        ),
        Ok(JSValue::Boolean(true))
    );
}

#[test]
fn test_largest_contentful_paint_js_api_with_mouse_move() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.largest_contentful_paint_enabled = true;
        builder.preferences(preferences)
    });

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(DATA_URL_FOR_PAGE_WITH_SINGLE_RED_SQUARE).unwrap())
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    if let Err(err) = evaluate_javascript(&servo_test, webview.clone(), OBSERVER_SCRIPT) {
        panic!("Failed to evaluate LCP observer script: {:?}", err);
    }

    // The initial image should produce exactly one LCP entry.
    while lcp_entry_count(&servo_test, &webview) == 0 {
        sleep(Duration::from_millis(1));
    }
    assert_eq!(lcp_entry_count(&servo_test, &webview), 1);

    // A mouse move is not an activation-triggering input event, so it should not
    // halt LCP calculation.
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(10., 10.).into(),
    )));

    // Append a larger image
    if let Err(err) = evaluate_javascript(&servo_test, webview.clone(), APPEND_LARGER_IMAGE_SCRIPT)
    {
        panic!("Failed to evaluate append image script: {:?}", err);
    }

    // Wait for the larger image to load and a rendering update to happen.
    loop {
        if evaluate_javascript(&servo_test, webview.clone(), "window.image2Done === true;") ==
            Ok(JSValue::Boolean(true))
        {
            break;
        }
    }

    // Wait for the larger image's LCP entry to be reported.
    while lcp_entry_count(&servo_test, &webview) == 1 {
        sleep(Duration::from_millis(1));
    }
    assert_eq!(lcp_entry_count(&servo_test, &webview), 2);
}

#[test]
fn test_largest_contentful_paint_js_api_with_mouse_click_and_reload() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.largest_contentful_paint_enabled = true;
        builder.preferences(preferences)
    });

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(DATA_URL_FOR_PAGE_WITH_SINGLE_RED_SQUARE).unwrap())
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    // Observe all largest-contentful-paint entries (buffered).
    if let Err(err) = evaluate_javascript(&servo_test, webview.clone(), OBSERVER_SCRIPT) {
        panic!("Failed to evaluate LCP observer script: {:?}", err);
    }

    // The initial image should produce exactly one LCP entry.
    while lcp_entry_count(&servo_test, &webview) == 0 {
        sleep(Duration::from_millis(1));
    }
    assert_eq!(lcp_entry_count(&servo_test, &webview), 1);

    // Input events are delivered asynchronously, so make the page report when
    // it has actually received the click.
    if let Err(error) = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "window.mouseDownDispatched = false; \
         window.addEventListener('mousedown', () => { \
             window.mouseDownDispatched = true; \
         }, { once: true });",
    ) {
        panic!("Failed to install mousedown listener: {:?}", error);
    }

    // Simulate a click, which should halt LCP calculation.
    click_at_point(&webview, Point2D::new(1., 1.), MouseButton::Primary);

    // Wait for the click to be dispatched before appending the larger image.
    while evaluate_javascript(
        &servo_test,
        webview.clone(),
        "window.mouseDownDispatched === true;",
    ) != Ok(JSValue::Boolean(true))
    {
        sleep(Duration::from_millis(1));
    }

    // Append a larger image; it should not be reported because LCP is halted.
    if let Err(err) = evaluate_javascript(&servo_test, webview.clone(), APPEND_LARGER_IMAGE_SCRIPT)
    {
        panic!("Failed to evaluate append image script: {:?}", err);
    }

    // Wait for the larger image to load and a rendering update to happen.
    loop {
        if evaluate_javascript(&servo_test, webview.clone(), "window.image2Done === true;") ==
            Ok(JSValue::Boolean(true))
        {
            break;
        }
    }

    // The LCP entry count should still be 1: the larger image was not reported.
    // TODO: This check can miss late-added LCP entries.
    assert_eq!(lcp_entry_count(&servo_test, &webview), 1);

    // Reloading the WebView should re-enable LCP reporting.
    webview.reload();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    if let Err(err) = evaluate_javascript(&servo_test, webview.clone(), OBSERVER_SCRIPT) {
        panic!("Failed to evaluate LCP observer script: {:?}", err);
    }

    // After reload, it should produce exactly one LCP entry.
    while lcp_entry_count(&servo_test, &webview) == 0 {
        sleep(Duration::from_millis(1));
    }
    assert_eq!(lcp_entry_count(&servo_test, &webview), 1);
}

/// Open `DATA_URL_FOR_PAGE_WITH_SINGLE_RED_SQUARE` with the testing hooks, and wait for the
/// image's LCP entry.
fn open_page_with_one_lcp_entry(servo_test: &ServoTest) -> WebView {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(DATA_URL_FOR_PAGE_WITH_SINGLE_RED_SQUARE).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(servo_test, &webview, &delegate);
    run(servo_test, &webview, OBSERVER_SCRIPT);
    wait_for_lcp_entries(servo_test, &webview, 1);
    webview
}

fn lcp_test_with_hooks() -> ServoTest {
    ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.largest_contentful_paint_enabled = true;
        preferences.dom_servo_helpers_enabled = true;
        preferences.dom_testutils_enabled = true;
        builder.preferences(preferences)
    })
}

fn run(servo_test: &ServoTest, webview: &WebView, script: &str) -> JSValue {
    evaluate_javascript(servo_test, webview.clone(), script).expect("The script should run")
}

fn wait_for_lcp_entries(servo_test: &ServoTest, webview: &WebView, count: usize) {
    while lcp_entry_count(servo_test, webview) < count {
        sleep(Duration::from_millis(1));
    }
}

/// Lay the page out `times` times, each time after a change.
fn lay_out(servo_test: &ServoTest, webview: &WebView, times: usize) {
    // Reading `offsetWidth` makes a reflow that builds no display list. Such a reflow has no
    // new candidate to hand out.
    run(
        servo_test,
        webview,
        &format!(
            "for (let i = 0; i < {times}; i++) {{ \
                 document.body.style.background = i % 2 ? 'white' : 'silver'; \
                 document.body.offsetWidth; \
                 ServoTestUtils.forceLayout(); \
             }}"
        ),
    );
}

fn lcp_candidate_count(servo_test: &ServoTest, webview: &WebView) -> JSValue {
    run(servo_test, webview, "ServoTestUtils.lcpCandidateCount()")
}

#[test]
fn test_layouts_do_not_keep_a_reported_lcp_candidate() {
    let servo_test = lcp_test_with_hooks();
    let webview = open_page_with_one_lcp_entry(&servo_test);

    lay_out(&servo_test, &webview, 1000);

    assert_eq!(
        lcp_candidate_count(&servo_test, &webview),
        JSValue::Number(0.)
    );
}

#[test]
fn test_layouts_do_not_keep_replaced_lcp_candidates() {
    let servo_test = lcp_test_with_hooks();
    let webview = open_page_with_one_lcp_entry(&servo_test);

    // 10 candidates, each larger than the one before, and 100 layouts after each. The blocks of
    // text stay on the page, so many more of them would make each layout slow.
    for candidate in 1..=10 {
        run(
            &servo_test,
            &webview,
            &format!(
                "{{ const div = document.createElement('div'); \
                    div.style = 'position: absolute; top: 0; left: 0; font: 8px/8px monospace'; \
                    div.innerHTML = 'wwwwwwwwwwwwwwwwwwwwwwwwwwwwww<br>'.repeat({candidate}); \
                    document.body.append(div); }}"
            ),
        );
        wait_for_lcp_entries(&servo_test, &webview, candidate + 1);
        lay_out(&servo_test, &webview, 100);
    }

    assert_eq!(
        lcp_candidate_count(&servo_test, &webview),
        JSValue::Number(0.)
    );
}

#[test]
fn test_removed_lcp_element_can_be_collected() {
    let servo_test = lcp_test_with_hooks();
    let webview = open_page_with_one_lcp_entry(&servo_test);

    run(
        &servo_test,
        &webview,
        "{ const div = document.createElement('div'); \
           div.style = 'font-size: 40px'; \
           div.textContent = 'a larger candidate '.repeat(20); \
           document.body.append(div); }",
    );
    wait_for_lcp_entries(&servo_test, &webview, 2);
    lay_out(&servo_test, &webview, 2);
    assert_eq!(
        run(
            &servo_test,
            &webview,
            "window.ref = new WeakRef(window.lcpEntries[1].element); \
             window.lcpEntries[1].element === document.body.lastElementChild",
        ),
        JSValue::Boolean(true)
    );

    run(
        &servo_test,
        &webview,
        "document.body.lastElementChild.remove()",
    );
    lay_out(&servo_test, &webview, 2);
    while run(
        &servo_test,
        &webview,
        "TestUtils.gc(), window.ref.deref() === undefined",
    ) != JSValue::Boolean(true)
    {
        sleep(Duration::from_millis(10));
    }
    assert_eq!(
        run(&servo_test, &webview, "window.lcpEntries[1].element"),
        JSValue::Null
    );
}
