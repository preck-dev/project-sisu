/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! WebView embedder controls API unit tests.
use std::rc::Rc;

use euclid::Point2D;
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{
    DeviceIntPoint, EmbedderControl, InputMethodType, JSValue, MouseButton, RgbColor, Scroll,
    SimpleDialog, WebViewBuilder, WebViewPoint, WebViewVector,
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

#[test]
fn test_a_select_keeps_its_list_on_the_press_that_focuses_it() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,\
                    <!DOCTYPE html>\
                        <select style=\"position: absolute; top: 20px; left: 10px; width: 100px; height: 100px\">\
                            <option>one</option>\
                        </select>",
            )
            .unwrap(),
        )
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    click_at_point(&webview, Point2D::new(50., 50.), MouseButton::Primary);
    servo_test.spin(|| delegate.number_of_controls_shown.get() != 1);
    // What the page's thread sends before it answers this has arrived by then.
    let _ = evaluate_javascript(&servo_test, webview.clone(), "1");
    assert_eq!(delegate.number_of_controls_hidden.get(), 0);

    // It is hidden when the element loses the focus.
    click_at_point(&webview, Point2D::new(300., 300.), MouseButton::Primary);
    servo_test.spin(|| delegate.number_of_controls_hidden.get() != 1);
}

/// A dialog carries the origin of the document that asks, and a frame of another origin than
/// the tab's page shows none (<https://html.spec.whatwg.org/multipage/#cannot-show-simple-dialogs>).
#[test]
fn test_a_dialog_names_its_origin_and_a_frame_of_another_origin_shows_none() {
    let servo_test = ServoTest::new();
    static PAGE: &[u8] = b"<!DOCTYPE html>\
        <script>onmessage = event => { document.title = 'frame got ' + event.data }</script>\
        <iframe sandbox='allow-scripts allow-modals' \
            srcdoc=\"<script>parent.postMessage(String(confirm('from the frame')), '*')</script>\">\
        </iframe>";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(PAGE.to_vec());
        };
    let (server, url) = make_server(handler);
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.as_url().clone())
        .build();

    // The frame is sandboxed without `allow-same-origin`: its origin is its own, and `confirm`
    // answers at once. A dialog that was shown instead ends the wait too, and fails below.
    servo_test.spin(|| {
        delegate.active_dialog.borrow().is_none() &&
            webview.page_title().as_deref() != Some("frame got false")
    });
    assert!(delegate.active_dialog.borrow().is_none());

    webview.evaluate_javascript("setTimeout(() => alert('from the page'))", |_| {});
    servo_test.spin(|| delegate.active_dialog.borrow().is_none());
    let Some(SimpleDialog::Alert(dialog)) = delegate.active_dialog.borrow_mut().take() else {
        unreachable!("Expected an alert");
    };
    assert_eq!(dialog.message(), "from the page");
    let origin = url.as_url().origin().ascii_serialization();
    let dialog = SimpleDialog::Alert(dialog);
    assert_eq!(dialog.origin(), origin);
    let page = dialog.id().pipeline_id;
    assert_eq!(dialog.page(), page);
    drop(dialog);

    // A frame names the page that it is in: the window judges its box by that page.
    webview.evaluate_javascript(
        "setTimeout(() => { const frame = document.createElement('iframe'); \
         document.body.append(frame); frame.contentWindow.alert('from the frame') })",
        |_| {},
    );
    servo_test.spin(|| delegate.active_dialog.borrow().is_none());
    let dialog = delegate
        .active_dialog
        .borrow_mut()
        .take()
        .expect("an alert");
    assert_ne!(dialog.id().pipeline_id, page);
    assert_eq!(dialog.page(), page);
    drop(dialog);

    let _ = server.close();
}

#[test]
fn test_color_value_change_event() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,\
                    <!DOCTYPE html>\
                    <input id=\"color\" type=\"color\">\
                    <script>\
                        window.events = [];\
                        const color = document.getElementById('color');\
                        color.addEventListener('input', () => events.push(['input', color.value]));\
                        color.addEventListener('change', () => events.push(['change', color.value]));\
                    </script>",
            )
            .unwrap(),
        )
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    click_at_point(&webview, DevicePoint::new(50., 30.), MouseButton::Primary);
    servo_test.spin(|| {
        !delegate
            .controls_shown
            .borrow()
            .iter()
            .any(|control| matches!(control, EmbedderControl::ColorPicker(_)))
    });

    let mut controls = delegate.controls_shown.borrow_mut();
    let index = controls
        .iter()
        .position(|control| matches!(control, EmbedderControl::ColorPicker(_)))
        .expect("expected color picker control");
    let EmbedderControl::ColorPicker(mut picker) = controls.remove(index) else {
        unreachable!();
    };

    picker.select(Some(RgbColor {
        red: 0x12,
        green: 0x34,
        blue: 0x56,
    }));
    picker.submit();

    let result = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "JSON.stringify(window.events)",
    );
    assert_eq!(
        result,
        Ok(JSValue::String(
            r##"[["input","#123456"],["change","#123456"]]"##.into()
        ))
    );
}
