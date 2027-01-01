// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! "Copy image" of a page's menu (issue #2575): the page's process hands over the pixels that it
//! decoded, through the first process, also of a picture and of a frame of another site, and the
//! page is not told.

use std::cell::RefCell;
use std::rc::Rc;

use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use image::ImageEncoder;
use image::codecs::png::PngEncoder;
use net::test_util::{make_body, make_server};
use servo::{
    ClipboardDelegate, ClipboardImage, ContextMenu, ContextMenuAction, ContextMenuItem,
    DevicePoint, EmbedderControl, JSValue, MouseButton, WebView, WebViewBuilder,
};
use servo_config::opts;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};
use crate::wait_for_title;

tests![test_copy_image_hands_over_the_pixels_in_several_processes];

/// Three pixels: opaque red, half transparent green, and nothing.
const PIXELS: [u8; 12] = [255, 0, 0, 255, 0, 200, 0, 128, 0, 0, 0, 0];

/// The pictures that the embedder was given to copy.
#[derive(Default)]
struct Pictures(RefCell<Vec<ClipboardImage>>);

impl ClipboardDelegate for Pictures {
    fn set_image(&self, _webview: WebView, image: ClipboardImage) {
        self.0.borrow_mut().push(image);
    }
}

fn menu_at(
    servo_test: &ServoTest,
    webview: &WebView,
    delegate: &Rc<WebViewDelegateImpl>,
    y: f32,
) -> ContextMenu {
    click_at_point(webview, DevicePoint::new(50.0, y), MouseButton::Secondary);
    let shown = delegate.clone();
    servo_test.spin_for(
        || format!("the menu at {y}"),
        move || {
            !shown
                .controls_shown
                .borrow()
                .iter()
                .any(|control| matches!(control, EmbedderControl::ContextMenu(_)))
        },
    );
    let mut controls = delegate.controls_shown.borrow_mut();
    let at = controls
        .iter()
        .position(|control| matches!(control, EmbedderControl::ContextMenu(_)))
        .expect("the menu");
    let EmbedderControl::ContextMenu(menu) = controls.remove(at) else {
        unreachable!("It was looked for");
    };
    menu
}

fn can_copy(menu: &ContextMenu) -> bool {
    menu.items()
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Item {
                action: ContextMenuAction::CopyImage,
                enabled,
                ..
            } => Some(*enabled),
            _ => None,
        })
        .expect("a picture's menu has \"Copy Image\"")
}

fn test_copy_image_hands_over_the_pixels_in_several_processes() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        builder.opts(opts).preferences(preferences)
    });

    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&PIXELS, 3, 1, image::ExtendedColorType::Rgba8)
        .expect("a picture");
    let mut other_png = Vec::new();
    PngEncoder::new(&mut other_png)
        .write_image(&[0, 0, 255, 255], 1, 1, image::ExtendedColorType::Rgba8)
        .expect("a picture");
    let (_server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            // The same server under another name is another site.
            let host = request
                .headers()
                .get("host")
                .and_then(|host| host.to_str().ok())
                .unwrap_or_default();
            let other = if host.starts_with("localhost") {
                host.replace("localhost", "127.0.0.1")
            } else {
                host.replace("127.0.0.1", "localhost")
            };
            let (kind, body) = match request.uri().path() {
                "/picture.png" => ("image/png", png.clone()),
                "/other.png" => ("image/png", other_png.clone()),
                "/vector.svg" => (
                    "image/svg+xml",
                    b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>".to_vec(),
                ),
                "/frame" => (
                    "text/html",
                    b"<!DOCTYPE html><body style='margin:0'>\
                      <img src='/picture.png' style='width:100px;height:100px'>"
                        .to_vec(),
                ),
                "/page" => (
                    "text/html",
                    format!(
                        "<!DOCTYPE html><title>loading</title>\
                         <style>body {{ margin: 0 }} img, iframe {{ position: absolute; left: 0; \
                         width: 100px; height: 100px; border: 0 }}</style>\
                         <img src='http://{other}/picture.png' style='top: 0'>\
                         <img src='/missing.png' style='top: 100px'>\
                         <img src='/vector.svg' style='top: 200px'>\
                         <iframe src='http://{other}/frame' style='top: 300px'></iframe>\
                         <script>for (const type of ['copy', 'clipboardchange']) \
                         document.addEventListener(type, () => document.title = 'saw ' + type); \
                         onload = () => document.title = 'ready';</script>"
                    )
                    .into_bytes(),
                ),
                _ => {
                    *response.status_mut() = StatusCode::NOT_FOUND;
                    ("text/plain", Vec::new())
                },
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body);
        },
    );

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let pictures = Rc::new(Pictures::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.join("/page").expect("an address").into_url())
        .delegate(delegate.clone())
        .clipboard_delegate(pictures.clone())
        .build();
    assert!(wait_for_title(&servo_test, &webview, "ready"));
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    // The picture of another site, then the one in a frame of another site.
    for (copied, y) in [(1, 50.0), (2, 350.0)] {
        let menu = menu_at(&servo_test, &webview, &delegate, y);
        assert!(can_copy(&menu), "at {y}");
        menu.select_for_user(ContextMenuAction::CopyImage);
        let waiting = pictures.clone();
        servo_test.spin_for(
            || format!("the picture at {y}"),
            move || waiting.0.borrow().len() < copied,
        );
        let pictures = pictures.0.borrow();
        let picture = &pictures[copied - 1];
        // The picture's own size, not the size that it is shown in.
        assert_eq!((picture.width, picture.height), (3, 1));
        let pixels = picture.pixels();
        assert_eq!(pixels.len(), 12);
        assert_eq!(pixels[..4], PIXELS[..4], "opaque red");
        // Colours are kept multiplied with alpha, so a half transparent one may be off by one.
        for (got, wanted) in pixels[4..8].iter().zip(&PIXELS[4..8]) {
            assert!(
                got.abs_diff(*wanted) <= 1,
                "half green: {:?}",
                &pixels[4..8]
            );
        }
        assert_eq!(pixels[11], 0, "transparent");
    }

    // The page gives the element another picture while the menu is open: the one that the menu
    // was opened on is copied.
    let menu = menu_at(&servo_test, &webview, &delegate, 50.0);
    let changed = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "const picture = document.images[0]; \
         picture.onload = () => document.title = 'changed'; \
         picture.src = '/other.png';",
    );
    assert!(changed.is_ok(), "{changed:?}");
    assert!(wait_for_title(&servo_test, &webview, "changed"));
    menu.select_for_user(ContextMenuAction::CopyImage);
    let waiting = pictures.clone();
    servo_test.spin_for(
        || "the picture of before".to_owned(),
        move || waiting.0.borrow().len() < 3,
    );
    {
        let pictures = pictures.0.borrow();
        assert_eq!((pictures[2].width, pictures[2].height), (3, 1));
        assert_eq!(pictures[2].pixels()[..4], PIXELS[..4]);
    }

    // A picture that did not load, and one that is not made of pixels.
    for y in [150.0, 250.0] {
        let menu = menu_at(&servo_test, &webview, &delegate, y);
        assert!(!can_copy(&menu), "at {y}");
        menu.dismiss();
    }

    assert_eq!(
        evaluate_javascript(&servo_test, webview, "document.title"),
        Ok(JSValue::String("changed".to_owned())),
        "the page was told"
    );
}
