/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! WebView embedder controls API unit tests.
use std::rc::Rc;

use euclid::Point2D;
use servo::{
    DeviceIntPoint, EmbedderControl, InputMethodType, JSValue, MouseButton, Scroll, SelectElement,
    SelectElementOption, SelectElementOptionOrOptgroup, WebView, WebViewBuilder, WebViewPoint,
    WebViewVector,
};
use url::Url;
use webrender_api::units::{DeviceIntSize, DevicePoint};

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};

#[test]
fn test_control_show_and_hide() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,\
                    <!DOCTYPE html>\
                        <select id=select style=\"position: absolute; top: 20px; left: 10px; width: 100px; height: 100px\">\
                            <option>one</option>\
                        </select>
                        <script>\
                            select.addEventListener('click', () => {\
                                setTimeout(() => select.parentNode.removeChild(select), 100);\
                            });\
                        </script>",
            )
            .unwrap(),
        )
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    click_at_point(&webview, Point2D::new(50., 50.), MouseButton::Primary);

    // The form control should be shown and then immediately hidden.
    servo_test.spin(|| delegate.number_of_controls_shown.get() != 1);
    assert_eq!(
        delegate.last_embedder_control_rect().min,
        DeviceIntPoint::new(10, 20)
    );
    servo_test.spin(|| delegate.number_of_controls_hidden.get() != 1);
}

#[test]
fn test_control_rect_with_pinch_zoom() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,\
                    <!DOCTYPE html>\
                        <input id=input style=\"position: absolute; left: 100px; top: 50px; width: 100px; height: 50px; box-sizing: border-box;\">"
            )
            .unwrap(),
        )
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    // Pinch zoom at the origin.
    webview.adjust_pinch_zoom(2.0, Default::default());
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.getElementById('input').focus()",
    );

    // The form control should be shown and then immediately hidden.
    servo_test.spin(|| delegate.number_of_controls_shown.get() != 1);
    assert_eq!(
        delegate.last_embedder_control_rect().min,
        DeviceIntPoint::new(200, 100)
    );
    assert_eq!(
        delegate.last_embedder_control_rect().size(),
        DeviceIntSize::new(200, 100)
    );
}

#[test]
fn test_control_rect_with_scrolling() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,\
                    <!DOCTYPE html>\
                        <input id=input style=\"position: absolute; left: 100px; top: 200px; width: 100px; height: 100px\">
                        <div style=\"width: 10000px; height: 1000px\"></div>"
            )
            .unwrap(),
        )
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let point = DevicePoint::new(10., 10.);
    webview.notify_scroll_event(
        Scroll::Delta(WebViewVector::Device(point.to_vector())),
        WebViewPoint::Device(point),
    );
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.getElementById('input').focus()",
    );

    // The form control should be shown and then immediately hidden.
    servo_test.spin(|| delegate.number_of_controls_shown.get() != 1);
    assert_eq!(
        delegate.last_embedder_control_rect().min,
        DeviceIntPoint::new(90, 190)
    );
}

#[test]
fn test_control_rect_in_iframe() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,\
                    <!DOCTYPE html>\
                        <iframe id=frame style=\"position: absolute; translate: 20px 20px; left: 30px; top: 30px; border: 0;\" \
                        srcdoc=\"<input id=input style='position: absolute; left: 10px; top: 10px; width: 100px; height: 100px'>\">"
            )
            .unwrap(),
        )
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    // The position of a control in a frame is worked out from what painting knows of the frame,
    // and the first new frame may come before it has the frame's content (issue #1084).
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.getElementById('frame').contentDocument.getElementById('input').focus({ preventScroll: true })",
    );

    // The form control should be shown and then immediately hidden.
    servo_test.spin(|| delegate.number_of_controls_shown.get() != 1);
    assert_eq!(
        delegate.last_embedder_control_rect().min,
        DeviceIntPoint::new(60, 60)
    );
}

#[test]
fn test_input_mode_ime() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,\
                    <!DOCTYPE html>\
                    <input id=default>\
                    <input id=email inputmode=email>\
                    <input id=tel inputmode=tel>\
                    <input id=url inputmode=url>\
                    <input id=numeric inputmode=numeric>\
                    <input id=decimal inputmode=decimal>\
                    <input id=search inputmode=search>\
                    <input id=text inputmode=text>\
                    <input id=none inputmode=none>\
                    <input id=override type=email inputmode=tel>",
            )
            .unwrap(),
        )
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let cases = [
        ("default", InputMethodType::Text),
        ("email", InputMethodType::Email),
        ("tel", InputMethodType::Tel),
        ("url", InputMethodType::Url),
        ("numeric", InputMethodType::Number),
        ("decimal", InputMethodType::Number),
        ("search", InputMethodType::Search),
        ("text", InputMethodType::Text),
        ("none", InputMethodType::Text),
        ("override", InputMethodType::Email),
    ];

    for (id, expected_type) in cases {
        delegate.reset();
        let _ = evaluate_javascript(
            &servo_test,
            webview.clone(),
            &format!("document.getElementById('{id}').focus()"),
        );
        let captured_delegate = delegate.clone();
        servo_test.spin(move || captured_delegate.number_of_controls_shown.get() != 1);
        let controls = delegate.controls_shown.borrow();
        assert_eq!(controls.len(), 1);
        let EmbedderControl::InputMethod(ime) = &controls[0] else {
            unreachable!("Expected embedder control to be an IME");
        };
        assert_eq!(ime.input_method_type(), expected_type);
    }
}

/// A page with one `<select>` whose content `script` builds. It writes each `input` and
/// `change` event of the list, with the value at that moment, into `log`.
fn select_page(servo_test: &ServoTest, script: &str) -> (WebView, Rc<WebViewDelegateImpl>) {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = format!(
        "<!DOCTYPE html>\
        <select id=select style='position: absolute; top: 0; left: 0; width: 100px; height: 100px'></select>\
        <script>\
            function make(parent, tag, name) {{\
                const element = parent.appendChild(document.createElement(tag));\
                if (tag == 'option') {{ element.value = element.textContent = name; }}\
                if (tag == 'optgroup') {{ element.label = name; }}\
                return element;\
            }}\
            var log = [];\
            for (const type of ['input', 'change']) {{\
                select.addEventListener(type, () => log.push(type + ':' + select.value));\
            }}\
            {script}\
        </script>"
    );
    let mut url = Url::parse("data:text/html,").unwrap();
    url.set_path(&format!("text/html,{page}"));
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(servo_test, &webview, &delegate);
    (webview, delegate)
}

fn open_select(
    servo_test: &ServoTest,
    webview: &WebView,
    delegate: &WebViewDelegateImpl,
) -> SelectElement {
    click_at_point(webview, Point2D::new(50., 50.), MouseButton::Primary);
    servo_test.spin(|| delegate.controls_shown.borrow().is_empty());
    match delegate.controls_shown.borrow_mut().pop() {
        Some(EmbedderControl::SelectElement(select_element)) => select_element,
        _ => panic!("The control of a list was expected"),
    }
}

fn choose(mut menu: SelectElement, ids: &[usize]) {
    menu.select(ids.to_vec());
    menu.submit();
}

/// The labels in the order shown, a group as `name[..]`. Each option has its number after it.
fn shown(menu: &SelectElement) -> String {
    let option = |option: &SelectElementOption| format!("{}={}", option.label, option.id);
    menu.options()
        .iter()
        .map(|entry| match entry {
            SelectElementOptionOrOptgroup::Option(entry) => option(entry),
            SelectElementOptionOrOptgroup::Optgroup { label, options } => format!(
                "{label}[{}]",
                options.iter().map(option).collect::<Vec<_>>().join(" ")
            ),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The selected values, then the events since the last call.
fn selection_and_events(servo_test: &ServoTest, webview: &WebView) -> String {
    let result = evaluate_javascript(
        servo_test,
        webview.clone(),
        "Array.from(select.selectedOptions, option => option.value).join() + ' | ' + \
         log.splice(0).join()",
    );
    match result {
        Ok(JSValue::String(result)) => result,
        other => panic!("Unexpected result: {other:?}"),
    }
}

/// Wait for the two events of a choice, which come as a task of their own.
fn wait_for_events(servo_test: &ServoTest, webview: &WebView) {
    servo_test.spin(|| {
        evaluate_javascript(servo_test, webview.clone(), "log.length") != Ok(JSValue::Number(2.))
    });
}

fn run_script(servo_test: &ServoTest, webview: &WebView, script: &str) {
    evaluate_javascript(servo_test, webview.clone(), script).expect("The script should run");
}

#[test]
fn test_select_shows_every_option_and_sets_the_chosen_one() {
    let servo_test = ServoTest::new();
    let (webview, delegate) = select_page(
        &servo_test,
        "make(select, 'option', 'a');\
         make(make(select, 'div'), 'option', 'b');\
         const group = make(select, 'optgroup', 'G');\
         make(group, 'option', 'c');\
         make(make(group, 'div'), 'option', 'd');\
         make(make(group, 'optgroup', 'Inner'), 'option', 'never');\
         make(group, 'option', 'e');\
         make(make(make(select, 'div'), 'optgroup', 'H'), 'option', 'f');\
         make(select, 'optgroup', 'Empty');\
         make(select, 'option', 'g');",
    );

    let menu = open_select(&servo_test, &webview, &delegate);
    assert_eq!(shown(&menu), "a=0 b=1 G[c=2 d=3 e=4] H[f=5] Empty[] g=6");
    assert_eq!(menu.selected_options(), vec![0]);
    choose(menu, &[3]);
    wait_for_events(&servo_test, &webview);
    assert_eq!(
        selection_and_events(&servo_test, &webview),
        "d | input:d,change:d"
    );

    let menu = open_select(&servo_test, &webview, &delegate);
    assert_eq!(menu.selected_options(), vec![3]);
    choose(menu, &[6]);
    wait_for_events(&servo_test, &webview);
    assert_eq!(
        selection_and_events(&servo_test, &webview),
        "g | input:g,change:g"
    );
}

#[test]
fn test_select_options_added_and_removed_while_open() {
    let servo_test = ServoTest::new();
    let (webview, delegate) = select_page(
        &servo_test,
        "for (const name of ['a', 'b', 'c']) { make(select, 'option', name); }",
    );

    // The chosen option moves; the number must not.
    let menu = open_select(&servo_test, &webview, &delegate);
    run_script(
        &servo_test,
        &webview,
        "select.options[1].remove(); select.prepend(new Option('new'))",
    );
    choose(menu, &[2]);
    wait_for_events(&servo_test, &webview);
    assert_eq!(
        selection_and_events(&servo_test, &webview),
        "c | input:c,change:c"
    );

    // The chosen option is gone.
    let menu = open_select(&servo_test, &webview, &delegate);
    assert_eq!(shown(&menu), "new=0 a=1 c=2");
    run_script(&servo_test, &webview, "select.options[1].remove()");
    choose(menu, &[1]);
    assert_eq!(selection_and_events(&servo_test, &webview), "c | ");
}

#[test]
fn test_select_answer_after_the_page_changed_the_list() {
    let servo_test = ServoTest::new();
    let (webview, delegate) = select_page(
        &servo_test,
        "for (const name of ['a', 'b', 'c']) { make(select, 'option', name); }",
    );

    // What the user chose now reads otherwise, or cannot be chosen.
    for change in [
        "select.options[1].textContent = 'other'",
        "select.options[1].disabled = true",
        "select.multiple = true",
    ] {
        run_script(
            &servo_test,
            &webview,
            "select.multiple = false; select.options[1].textContent = 'b'; \
             select.options[1].disabled = false; select.value = 'a'",
        );
        let menu = open_select(&servo_test, &webview, &delegate);
        run_script(&servo_test, &webview, change);
        choose(menu, &[1]);
        assert_eq!(
            selection_and_events(&servo_test, &webview),
            "a | ",
            "{change}"
        );
    }

    // Closed without a choice: what the page has set meanwhile stays.
    run_script(
        &servo_test,
        &webview,
        "select.multiple = false; select.value = 'a'",
    );
    let menu = open_select(&servo_test, &webview, &delegate);
    run_script(&servo_test, &webview, "select.value = 'c'");
    drop(menu);
    assert_eq!(selection_and_events(&servo_test, &webview), "c | ");
}

#[test]
fn test_select_multiple_keeps_what_the_page_selected_while_open() {
    let servo_test = ServoTest::new();
    let (webview, delegate) = select_page(
        &servo_test,
        "select.multiple = true;\
         for (const name of ['a', 'b', 'c', 'd']) { make(select, 'option', name); }\
         select.options[0].selected = true;",
    );

    // The user takes `a` out and `c` in; the page selects `b` and adds a selected option.
    let menu = open_select(&servo_test, &webview, &delegate);
    run_script(
        &servo_test,
        &webview,
        "select.options[1].selected = true; select.add(new Option('e', 'e', true, true))",
    );
    choose(menu, &[2]);
    wait_for_events(&servo_test, &webview);
    assert_eq!(
        selection_and_events(&servo_test, &webview),
        "b,c,e | input:b,change:b"
    );
}
