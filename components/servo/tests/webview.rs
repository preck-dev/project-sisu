/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! WebView API unit tests.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use embedder_traits::{NamedCursor, RefreshDriver, UrlRequest};
use euclid::default::Size2D as UntypedSize2D;
use euclid::{Point2D, Scale, Size2D};
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use image::RgbaImage;
use itertools::Itertools;
use net::test_util::{Server, make_body, make_never_ending_body, make_server, replace_host_table};
use servo::JSValue::Boolean;
use servo::profile_traits::mem::MemoryReportResult;
use servo::{
    CreateNewWebViewRequest, Cursor, EmbedderControl, InputEvent, InputEventResult,
    InputMethodType, JSValue, Key, KeyState, KeyboardEvent, LoadStatus, MouseButton,
    MouseLeftViewportEvent, MouseMoveEvent, NamedKey, NavigationRequest, PipelineId, PrefValue,
    RenderingContext, Scroll, SimpleDialog, Theme, TraversalId, WebView, WebViewBuilder,
    WebViewDelegate, WebViewPoint, WebViewVector,
};
use servo_base::generic_channel::GenericCallback;
use servo_config::prefs::Preferences;
use servo_url::ServoUrl;
use surfman::{Error, Surface, SurfaceTexture};
use url::Url;
use webrender_api::units::{DeviceIntRect, DeviceIntSize, DevicePoint, DeviceVector2D};

use crate::common::{
    ServoTest, SimpleClipboardDelegate, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};

/// The size of the display lists WebRender is holding.
fn retained_display_list_bytes(servo_test: &ServoTest) -> usize {
    let report: Arc<Mutex<Option<MemoryReportResult>>> = Arc::default();
    let report_from_callback = report.clone();
    let callback = GenericCallback::new(move |result| {
        if let Ok(result) = result {
            *report_from_callback.lock().unwrap() = Some(result);
        }
    })
    .expect("Should be able to create a memory report callback");
    servo_test.servo().create_memory_report(callback);

    let waiting = report.clone();
    servo_test.spin(move || waiting.lock().unwrap().is_none());

    let result = report
        .lock()
        .unwrap()
        .take()
        .expect("Should have a memory report once the spin loop ends");
    result
        .results
        .iter()
        .flat_map(|process| process.reports.iter())
        .filter(|report| report.path == ["webrender", "display-list"])
        .map(|report| report.size)
        .sum()
}

#[test]
fn test_create_webview() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .build();

    servo_test.spin(move || !delegate.url_changed.get());

    let url = webview.url();
    assert!(url.is_some());
    assert_eq!(url.unwrap().to_string(), "about:blank");
}

/// A [`RenderingContext`] that provides no surfman connection, which the trait
/// permits: `connection()` returns `None`. Every other method must forward to the
/// inner context; a defaulted `prepare_for_rendering` would bind no framebuffer.
struct ConnectionlessRenderingContext(Rc<dyn RenderingContext>);

impl RenderingContext for ConnectionlessRenderingContext {
    fn prepare_for_rendering(&self) {
        self.0.prepare_for_rendering();
    }

    fn read_to_image(&self, source_rectangle: DeviceIntRect) -> Option<RgbaImage> {
        self.0.read_to_image(source_rectangle)
    }

    fn size(&self) -> PhysicalSize<u32> {
        self.0.size()
    }

    fn resize(&self, size: PhysicalSize<u32>) {
        self.0.resize(size);
    }

    fn present(&self) {
        self.0.present();
    }

    fn make_current(&self) -> Result<(), Error> {
        self.0.make_current()
    }

    fn gleam_gl_api(&self) -> Rc<dyn gleam::gl::Gl> {
        self.0.gleam_gl_api()
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        self.0.glow_gl_api()
    }

    fn create_texture(
        &self,
        surface: Surface,
    ) -> Option<(SurfaceTexture, u32, UntypedSize2D<i32>)> {
        self.0.create_texture(surface)
    }

    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        self.0.destroy_texture(surface_texture)
    }

    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        self.0.refresh_driver()
    }
}

#[test]
fn test_create_webview_without_surfman_connection() {
    let servo_test = ServoTest::new();
    let rendering_context = Rc::new(ConnectionlessRenderingContext(
        servo_test.rendering_context.clone(),
    ));
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), rendering_context)
        .delegate(delegate.clone())
        .build();

    servo_test.spin(move || !delegate.url_changed.get());

    let url = webview.url();
    assert!(url.is_some());
    assert_eq!(url.unwrap().to_string(), "about:blank");
}

#[test]
fn test_create_webview_http() {
    let servo_test = ServoTest::new();

    static MESSAGE: &'static [u8] = b"<!DOCTYPE html>\nHello";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);

    let delegate = Rc::new(WebViewDelegateImpl::default());

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.as_url().clone())
        .build();

    servo_test.spin(move || !delegate.url_changed.get());

    let _ = server.close();

    let url = webview.url();
    assert!(url.is_some());
    let url = url.unwrap();
    assert_eq!(url.scheme(), "http");
    let host = url.host_str();
    assert!(host.is_some());
    assert_eq!(host.unwrap(), "localhost");
}

#[test]
fn test_create_webview_http_custom_host() {
    let servo_test = ServoTest::new();

    static MESSAGE: &'static [u8] = b"<!DOCTYPE html>\n<title>Hello</title>";
    let handler =
        move |_: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            *response.body_mut() = make_body(MESSAGE.to_vec());
        };
    let (server, url) = make_server(handler);
    let port = url.port().unwrap();

    let ip = "127.0.0.1".parse().unwrap();
    let mut host_table = HashMap::new();
    host_table.insert("www.example.com".to_owned(), ip);

    replace_host_table(host_table);

    let custom_url = ServoUrl::parse(&format!("http://www.example.com:{}", port)).unwrap();

    let delegate = Rc::new(WebViewDelegateImpl::default());

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(custom_url.clone().into_url())
        .build();

    servo_test.spin(move || !delegate.load_status_changed.get() || !delegate.url_changed.get());

    let _ = server.close();

    let page_title = webview.page_title();
    assert!(page_title.is_some());
    assert_eq!(page_title.unwrap(), "Hello");

    let url = webview.url();
    assert!(url.is_some());
    assert_eq!(url.unwrap(), custom_url.into_url());
}

#[test]
fn test_stop_navigation_in_webview() {
    let servo_test = ServoTest::new();

    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.uri().path() == "/hang.js" {
                *response.body_mut() = make_never_ending_body();
                return;
            }

            response.headers_mut().insert(
                http::header::CONTENT_TYPE,
                HeaderValue::from_static("text/html"),
            );
            *response.body_mut() = make_body(
                b"<!DOCTYPE html> \
                    <div id=\"expected\">expected</div> \
                    <script src=\"hang.js\"></script> \
                    <div id=\"unexpected\">expected</div> \
                "
                .to_vec(),
            );
        };
    let (server, url) = make_server(handler);

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.as_url().clone())
        .build();

    servo_test.spin(|| webview.load_status() != LoadStatus::HeadParsed);
    webview.stop();
    servo_test.spin(|| webview.load_status() != LoadStatus::Stopped);

    // The content of the page up to the `<script>` tag should be processed.
    assert_eq!(
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "document.getElementById('expected') != undefined"
        ),
        Ok(JSValue::Boolean(true))
    );

    // The content of the page after the `<script>` tag should not be processed.
    assert_eq!(
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "document.getElementById('unexpected') == undefined"
        ),
        Ok(JSValue::Boolean(true))
    );

    let _ = server.close();
}

#[test]
fn test_create_webview_and_immediately_drop_webview_before_shutdown() {
    let servo_test = ServoTest::new();
    WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone()).build();
}

#[test]
#[cfg_attr(
    target_os = "windows",
    ignore = "the scene is only observable through a memory report, which aborts \
              the process on Windows (#37238)"
)]
fn test_closing_a_webview_removes_its_pipelines_from_the_scene() {
    let servo_test = ServoTest::new();
    let page_url = Url::parse(
        "data:text/html,<!DOCTYPE html>\
            <style>div{width:100px;height:20px;background:red;margin:2px}</style>\
            <div></div><div></div><div></div><div></div><div></div>",
    )
    .unwrap();

    // Both `WebView`s share the rendering context:
    // `Paint::remove_webview` drops the painter after last `WebView` is gone,
    // so a closed `WebView`'s state is only observable while another is alive.
    let kept_delegate = Rc::new(WebViewDelegateImpl::default());
    let kept = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(kept_delegate.clone())
        .url(page_url.clone())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &kept, &kept_delegate);
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &kept);

    let baseline = retained_display_list_bytes(&servo_test);

    let closed_delegate = Rc::new(WebViewDelegateImpl::default());
    let closed = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(closed_delegate.clone())
        .url(page_url)
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &closed, &closed_delegate);
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &closed);

    let with_both = retained_display_list_bytes(&servo_test);
    assert!(
        with_both > baseline,
        "A second loaded WebView should add retained display lists \
         ({baseline} bytes to {with_both} bytes)"
    );

    drop(closed);
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &kept);

    // Compare against the baseline rather than `with_both`: the root display
    // list is rebuilt on removal, so a plain decrease would pass even if the
    // closed WebView's pipelines were never removed.
    let after = retained_display_list_bytes(&servo_test);
    assert!(
        after.abs_diff(baseline) < with_both.abs_diff(baseline) / 2,
        "Closing a WebView should return the scene to its single-WebView size \
         (baseline {baseline}, with both {with_both}, after closing {after} bytes)"
    );
}

#[test]
fn test_a_refresh_with_a_long_time_waits() {
    let servo_test = ServoTest::new();
    for time in ["2147483", "18446744073709551615", "18446744073709551616"] {
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let url = format!(
            "data:text/html,<!DOCTYPE html><meta http-equiv=refresh content='{time};url=data:,'>page"
        );
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(&url).unwrap())
            .build();
        servo_test.spin(move || !delegate.load_status_changed.get());

        let result = evaluate_javascript(&servo_test, webview, "document.body.textContent");
        assert_eq!(result, Ok(JSValue::String("page".into())), "{time}");
    }
}

#[test]
fn test_theme_change() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse("data:text/html,page one").unwrap())
        .build();

    let is_dark_theme_script = "window.matchMedia('(prefers-color-scheme: dark)').matches";

    // The default theme is "light".
    let result = evaluate_javascript(&servo_test, webview.clone(), is_dark_theme_script);
    assert_eq!(result, Ok(JSValue::Boolean(false)));

    // Changing the theme updates the current page.
    webview.notify_theme_change(Theme::Dark);
    let result = evaluate_javascript(&servo_test, webview.clone(), is_dark_theme_script);
    assert_eq!(result, Ok(JSValue::Boolean(true)));

    delegate.reset();
    webview.load(Url::parse("data:text/html,page two").unwrap());
    servo_test.spin(move || !delegate.url_changed.get());

    // The theme persists after a navigation.
    let result = evaluate_javascript(&servo_test, webview.clone(), is_dark_theme_script);
    assert_eq!(result, Ok(JSValue::Boolean(true)));

    // Now test the same thing, but setting the theme immediately after creating the WebView.
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse("data:text/html,page one").unwrap())
        .build();
    webview.notify_theme_change(Theme::Dark);
    let result = evaluate_javascript(&servo_test, webview.clone(), is_dark_theme_script);
    assert_eq!(result, Ok(JSValue::Boolean(true)));
}

#[test]
fn test_theme_change_media_query_event() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                r#"data:text/html,<!DOCTYPE html><html><script>
            let mediaQueryChanges = 0;
            const mediaQueryList = window.matchMedia('(prefers-color-scheme: dark)');
            mediaQueryList.addEventListener('change', () => {
                mediaQueryChanges += 1;
                console.log(mediaQueryChanges);
            });
            </script></html>"#,
            )
            .unwrap(),
        )
        .build();

    // Check that we increment mediaQueryChanges each time the theme changes. The `change` event
    // is fired by a later "update the rendering" of the page, and a new frame alone does not say
    // that this one has run: an earlier one may still be on its way. So wait for the page to
    // report the change (issue #1084).
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let result = evaluate_javascript(&servo_test, webview.clone(), "mediaQueryChanges");
    assert_eq!(result, Ok(JSValue::Number(0.0)));

    servo_test.set_deadline(Duration::from_secs(15));
    let wait_for_changes = |count: usize| {
        servo_test.spin_for(
            || format!("change number {count} of the media query"),
            || delegate.console_messages.borrow().len() < count,
        );
        let result = evaluate_javascript(&servo_test, webview.clone(), "mediaQueryChanges");
        assert_eq!(result, Ok(JSValue::Number(count as f64)));
    };

    webview.notify_theme_change(Theme::Dark);
    wait_for_changes(1);

    webview.notify_theme_change(Theme::Light);
    wait_for_changes(2);
}

#[test]
fn test_cursor_change() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,<!DOCTYPE html><style> html { cursor: crosshair; margin: 0}</style><body>hello</body>",
            )
            .unwrap(),
        )
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(10., 10.).into(),
    )));

    servo_test.spin(|| !delegate.cursor_changed.get());
    assert_eq!(webview.cursor(), Cursor::Named(NamedCursor::Crosshair));

    delegate.reset();
    webview.notify_input_event(InputEvent::MouseLeftViewport(
        MouseLeftViewportEvent::default(),
    ));

    servo_test.spin(|| !delegate.cursor_changed.get());
    assert_eq!(webview.cursor(), Cursor::default());
}

// A test to ensure that the cursor doesn't change when hovering over a input with type color
#[test]
fn test_cursor_unchanged_input_color() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,<!DOCTYPE html><body><input type=\"color\"><p>Test text for Cursor change</p></body>",
            )
            .unwrap(),
        )
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(20., 65.).into(),
    )));

    let captured_delegate = delegate.clone();
    servo_test.spin(move || !captured_delegate.cursor_changed.get());
    assert_eq!(webview.cursor(), Cursor::Named(NamedCursor::Text));

    delegate.reset();
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(20., 25.).into(),
    )));

    let captured_delegate = delegate.clone();
    servo_test.spin(move || !captured_delegate.cursor_changed.get());
    assert_eq!(webview.cursor(), Cursor::default());
}

#[test]
fn test_cursor_vertical_writing_modes() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.layout_css_writing_mode_enabled = true;
        builder.preferences(preferences)
    });

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,<!DOCTYPE html> \
                    <div style=\"width: 100px; height: 100px; writing-mode: vertical-rl; cursor: text;\"></div>
                ",
            )
            .unwrap(),
        )
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(50., 50.).into(),
    )));
    let captured_delegate = delegate.clone();
    servo_test.spin(move || !captured_delegate.cursor_changed.get());
    assert_eq!(webview.cursor(), Cursor::Named(NamedCursor::VerticalText));
}

/// A window that a sandboxed frame opened stays sandboxed also when the embedder asks for the
/// load, so that its page takes no part in it (issue #925).
#[test]
fn test_sandboxed_popup_stays_sandboxed_on_load_by_embedder() {
    let servo_test = ServoTest::new();
    let (server, url) = make_server(
        |request: HyperRequest<Incoming>,
         response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/top" => "<iframe sandbox='allow-scripts allow-popups' src='/frame'></iframe>",
                "/frame" => "<script>window.open('/popup')</script>",
                _ => "<!DOCTYPE html>",
            };
            response
                .headers_mut()
                .insert("content-type", HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.as_bytes().to_vec());
        },
    );

    struct PopupDelegate {
        rendering_context: Rc<dyn RenderingContext>,
        popup: RefCell<Option<WebView>>,
    }

    impl WebViewDelegate for PopupDelegate {
        fn request_create_new(&self, parent_webview: WebView, request: CreateNewWebViewRequest) {
            let webview = request
                .builder(self.rendering_context.clone())
                .delegate(parent_webview.delegate())
                .build();
            self.popup.borrow_mut().replace(webview);
        }
    }

    let delegate = Rc::new(PopupDelegate {
        rendering_context: servo_test.rendering_context.clone(),
        popup: None.into(),
    });
    let _webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.as_url().join("/top").unwrap())
        .build();

    let waiting = delegate.clone();
    servo_test.spin(move || waiting.popup.borrow().is_none());
    let popup = delegate.popup.borrow().clone().unwrap();

    for path in ["/popup", "/other"] {
        let address = url.as_url().join(path).unwrap();
        if path == "/other" {
            popup.load(address.clone());
        }
        let waiting = popup.clone();
        servo_test.spin(move || {
            waiting.url() != Some(address.clone()) || waiting.load_status() != LoadStatus::Complete
        });
        assert_eq!(
            evaluate_javascript(&servo_test, popup.clone(), "self.origin"),
            Ok(JSValue::String("null".into())),
            "{path}"
        );
    }

    // Ensure that the popup WebView is released before the end of the test.
    *delegate.popup.borrow_mut() = None;
    let _ = server.close();
}

/// Whether the page `/inner`, below the sandboxed frame of `/top`, is "sandboxed" or "free":
/// in a frame inside that frame, or in a window that the frame's page opens (`middle`). No
/// sandbox lets a page set `document.domain`. The page puts the answer in its title, which the
/// embedder reads from a window, and a frame also tells the top page. `sandbox` has to allow
/// the same origin: without that, a page cannot reach the empty page of a frame or window that
/// it made, and `document.domain` throws for the opaque origin alone.
fn limits_below_a_sandboxed_frame(sandbox: &'static str, middle: &'static str) -> String {
    let servo_test = ServoTest::new();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/top" => format!(
                    "<script>onmessage = (event) => document.title = event.data</script>\
                     <iframe sandbox='{sandbox}' src='/middle'></iframe>"
                ),
                "/middle" => middle.to_owned(),
                _ => "<script>let limits = 'free';\
                      try { document.domain = document.domain } catch { limits = 'sandboxed' }\
                      document.title = limits;\
                      if (top !== window) top.postMessage(limits, '*')</script>"
                    .to_owned(),
            };
            response
                .headers_mut()
                .insert("content-type", HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(body.into_bytes());
        },
    );

    struct PopupDelegate {
        rendering_context: Rc<dyn RenderingContext>,
        popups: RefCell<Vec<WebView>>,
    }

    impl WebViewDelegate for PopupDelegate {
        fn request_create_new(&self, parent_webview: WebView, request: CreateNewWebViewRequest) {
            let webview = request
                .builder(self.rendering_context.clone())
                .delegate(parent_webview.delegate())
                .build();
            self.popups.borrow_mut().push(webview);
        }
    }

    let delegate = Rc::new(PopupDelegate {
        rendering_context: servo_test.rendering_context.clone(),
        popups: Default::default(),
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.as_url().join("/top").unwrap())
        .build();

    let title = |webview: &WebView| webview.page_title().filter(|title| !title.is_empty());
    let (top, waiting) = (webview.clone(), delegate.clone());
    let answer = move || title(&top).or_else(|| waiting.popups.borrow().iter().find_map(title));
    let waiting = answer.clone();
    servo_test.spin(move || waiting().is_none());
    let limits = answer().unwrap();

    // Ensure that the popup WebViews are released before the end of the test.
    delegate.popups.borrow_mut().clear();
    let _ = server.close();
    limits
}

/// A frame inside a sandboxed frame is sandboxed too.
#[test]
fn test_a_frame_inside_a_sandboxed_frame_is_sandboxed() {
    let limits = limits_below_a_sandboxed_frame(
        "allow-scripts allow-same-origin",
        "<iframe src='/inner'></iframe>",
    );
    assert_eq!(limits, "sandboxed");
}

/// A window that is opened from the empty page of a frame inside a sandboxed frame is sandboxed.
#[test]
fn test_a_window_from_an_empty_frame_in_a_sandboxed_frame_is_sandboxed() {
    let limits = limits_below_a_sandboxed_frame(
        "allow-scripts allow-same-origin allow-popups",
        "<body><script>\
            const frame = document.body.appendChild(document.createElement('iframe'));\
            const script = frame.contentDocument.createElement('script');\
            script.textContent = \"open('/inner')\";\
            frame.contentDocument.body.appendChild(script);\
        </script>",
    );
    assert_eq!(limits, "sandboxed");
}

/// A window that is opened from the empty page of a window that a sandboxed frame opened is
/// sandboxed too.
#[test]
fn test_a_window_of_a_window_of_a_sandboxed_frame_is_sandboxed() {
    let limits = limits_below_a_sandboxed_frame(
        "allow-scripts allow-same-origin allow-popups",
        "<script>\
            const empty = window.open('').document;\
            const script = empty.createElement('script');\
            script.textContent = \"open('/inner')\";\
            empty.body.appendChild(script);\
        </script>",
    );
    assert_eq!(limits, "sandboxed");
}

/// `allow-popups-to-escape-sandbox` still lets the windows of a sandboxed frame go free.
#[test]
fn test_a_window_that_escapes_the_sandbox_is_not_sandboxed() {
    let limits = limits_below_a_sandboxed_frame(
        "allow-scripts allow-same-origin allow-popups allow-popups-to-escape-sandbox",
        "<script>window.open('/inner')</script>",
    );
    assert_eq!(limits, "free");
}

/// A test that ensure that negative resize requests do not get passed to the embedder.
#[test]
fn test_negative_resize_to_request() {
    let servo_test = ServoTest::new();
    struct WebViewResizeTestDelegate {
        rendering_context: Rc<dyn RenderingContext>,
        popup: RefCell<Option<WebView>>,
        resize_request: Cell<Option<DeviceIntSize>>,
    }

    impl WebViewDelegate for WebViewResizeTestDelegate {
        fn request_create_new(&self, parent_webview: WebView, request: CreateNewWebViewRequest) {
            let webview = request
                .builder(self.rendering_context.clone())
                .delegate(parent_webview.delegate())
                .build();
            self.popup.borrow_mut().replace(webview.clone());
        }

        fn request_resize_to(&self, _: WebView, requested_outer_size: DeviceIntSize) {
            self.resize_request.set(Some(requested_outer_size));
        }
    }

    let delegate = Rc::new(WebViewResizeTestDelegate {
        rendering_context: servo_test.rendering_context.clone(),
        popup: None.into(),
        resize_request: None.into(),
    });

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,<!DOCTYPE html><script>\
                    let popup = window.open('about:blank');\
                    popup.resizeTo(-100, -100);\
                </script></body>",
            )
            .unwrap(),
        )
        .build();

    let load_webview = webview.clone();
    let _ = servo_test.spin(move || load_webview.load_status() != LoadStatus::Complete);

    let popup = delegate
        .popup
        .borrow()
        .clone()
        .expect("Should have created popup");

    let load_webview = popup.clone();
    let _ = servo_test.spin(move || load_webview.load_status() != LoadStatus::Complete);

    // Resize requests should be floored to 1.
    assert_eq!(
        delegate.resize_request.get(),
        Some(DeviceIntSize::new(1, 1))
    );

    // Ensure that the popup WebView is released before the end of the test.
    *delegate.popup.borrow_mut() = None;
}

/// This test verifies that trying to set the WebView size to a negative value does
/// not crash Servo.
#[test]
fn test_resize_webview_zero() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse("data:text/html,<!DOCTYPE html><body>hello</body>").unwrap())
        .build();
    webview.resize(PhysicalSize::new(0, 0));

    let load_webview = webview.clone();
    let _ = servo_test.spin(move || load_webview.load_status() != LoadStatus::Complete);

    // Reset the WebView size for other tests.
    webview.resize(PhysicalSize::new(500, 500));
}

/// This test ensure's that when a `WebView` is resize, input event are handled properly in the newly
/// exposed region.
#[test]
fn test_webview_resize_interactivity() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,<!DOCTYPE html>\
                <style>\
                    html { margin: 0; }\
                    div { margin-top: 500px; width: 100px; height: 100px; cursor: crosshair; }\
                </style>\
                <body><div></div></body>",
            )
            .unwrap(),
        )
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    // Resize the WebView to expose the `<div>`.
    assert_eq!(webview.size(), Size2D::new(500., 500.));
    webview.resize(PhysicalSize::new(600, 600));

    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(20., 520.).into(),
    )));

    let captured_delegate = delegate.clone();
    servo_test.spin(move || !captured_delegate.cursor_changed.get());
    assert_eq!(webview.cursor(), Cursor::Named(NamedCursor::Crosshair));
}

const CURSOR_HTML: &str = "data:text/html,<!DOCTYPE html>\
    <style>\
        div {\
            width: 100px;\
            height: 100px;\
            cursor: url(\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEklEQVQIW2P8z8AARAwMjDAGACwBA/+8RVWvAAAAAElFTkSuQmCC\"), default;\
        }\
    </style>\
    <body><div></div></body>\
";

/// The cursor follows a change of the page under a pointer that does not move (issue #2831).
#[test]
fn test_cursor_follows_a_change_under_a_still_pointer() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,<!DOCTYPE html><style>div { width: 100px; height: 100px; \
                 cursor: crosshair; }</style><body style=\"margin: 0\"><div></div></body>",
            )
            .unwrap(),
        )
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(50., 50.).into(),
    )));
    let captured_delegate = delegate.clone();
    servo_test.spin(move || !captured_delegate.cursor_changed.get());
    assert_eq!(webview.cursor(), Cursor::Named(NamedCursor::Crosshair));

    delegate.cursor_changed.set(false);
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "const style = document.querySelector('div').style; \
         style.cursor = 'text'; style.background = 'green';",
    );
    let captured_delegate = delegate.clone();
    servo_test.spin(move || !captured_delegate.cursor_changed.get());
    assert_eq!(webview.cursor(), Cursor::Named(NamedCursor::Text));
}

/// This test tests that moving a cursor into a custom cursor area will change to a custom cursor.
/// It then confirms that moving out of the area will revert to the default cursor.
#[test]
fn test_webview_custom_cursor() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(CURSOR_HTML).unwrap())
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    // First put the mouse an area not covered by the cursor. The WebView is initialized to have
    // Pointer as the cursor. The hit test will return a default cursor, so need to detect this
    // cursor change.
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(150., 100.).into(),
    )));
    let captured_delegate = delegate.clone();
    servo_test.spin(move || !captured_delegate.cursor_changed.get());
    assert!(matches!(
        webview.cursor(),
        Cursor::Named(NamedCursor::Default)
    ));

    // Now move into the cursor area
    delegate.cursor_changed.set(false);
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(50., 50.).into(),
    )));

    // Wait until cursor changes to custom
    let captured_delegate = delegate.clone();
    servo_test.spin(move || !captured_delegate.cursor_changed.get());
    assert!(matches!(webview.cursor(), Cursor::Image(_)));

    // Move back to non-cursor area
    delegate.cursor_changed.set(false);
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(150., 100.).into(),
    )));
    let captured_delegate = delegate.clone();
    servo_test.spin(move || !captured_delegate.cursor_changed.get());
    assert!(matches!(
        webview.cursor(),
        Cursor::Named(NamedCursor::Default)
    ));
}

/// This test checks if we correctly handle moving the cursor out of the custom cursor area before
/// the custom cursor image fetch is finished.
#[test]
fn test_webview_custom_cursor_quick_move_out_of_cursor_area() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(CURSOR_HTML).unwrap())
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(100., 100.).into(),
    )));

    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(150., 100.).into(),
    )));

    // Spin until the cursor is set to the default cursor.
    let captured_delegate = delegate.clone();
    servo_test.spin(move || !captured_delegate.cursor_changed.get());

    // Spin for 100 milliseconds to make sure we didn't switch back to the custom cursor.
    for _ in 0..100 {
        servo_test.servo.spin_event_loop();
        std::thread::sleep(Duration::from_millis(1));
    }

    assert!(matches!(
        webview.cursor(),
        Cursor::Named(NamedCursor::Default)
    ));

    // Move cursor back into the cursor area
    delegate.cursor_changed.set(false);
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
        DevicePoint::new(100., 100.).into(),
    )));

    let captured_delegate = delegate.clone();
    servo_test.spin(move || !captured_delegate.cursor_changed.get());
    assert!(matches!(webview.cursor(), Cursor::Image(_)));
}

#[test]
fn test_page_zoom() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .build();

    // Default zoom should be 1.0
    assert_eq!(webview.page_zoom(), 1.0);

    webview.set_page_zoom(1.5);
    assert_eq!(webview.page_zoom(), 1.5);

    webview.set_page_zoom(0.5);
    assert_eq!(webview.page_zoom(), 0.5);

    // Should clamp to minimum
    webview.set_page_zoom(-1.0);
    assert_eq!(webview.page_zoom(), 0.1);

    // Should clamp to maximum
    webview.set_page_zoom(100.0);
    assert_eq!(webview.page_zoom(), 10.0);
}

#[test]
fn test_viewport_meta_tag_initial_scale() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.viewport_meta_enabled = true;
        preferences.dom_visual_viewport_enabled = true;
        builder.preferences(preferences)
    });

    let initial_scale: f64 = 2.0;

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                format!(
                    "data:text/html,\
                    <!DOCTYPE html>\
                    <meta name=viewport content=\"initial-scale={}\">",
                    initial_scale
                )
                .as_str(),
            )
            .unwrap(),
        )
        .build();

    // Initially HiDPI should be 1.0
    assert_eq!(webview.hidpi_scale_factor().get(), 1.0);

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    // HiDPI should be same after parsing the viewport meta from page.
    assert_eq!(webview.hidpi_scale_factor().get(), 1.0);

    // devicePixelRatio should be unaffected by Meta Tag.
    assert_eq!(
        Ok(JSValue::Number(webview.hidpi_scale_factor().get() as f64)),
        evaluate_javascript(&servo_test, webview.clone(), "window.devicePixelRatio;")
    );

    // Meta Tag should affect VisualViewport Scale.
    assert_eq!(
        Ok(JSValue::Number(initial_scale)),
        evaluate_javascript(&servo_test, webview.clone(), "window.visualViewport.scale;")
    );
}

#[test]
fn test_show_and_hide_ime() {
    let servo_test = ServoTest::new();

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,<!DOCTYPE html> \
                <input type=\"text\" value=\"servo\" style=\"width: 200px; height: 200px;\">",
            )
            .unwrap(),
        )
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    click_at_point(&webview, Point2D::new(150., 150.), MouseButton::Primary);

    // The form control should be shown.
    let captured_delegate = delegate.clone();
    servo_test.spin(move || captured_delegate.number_of_controls_shown.get() != 1);

    {
        let controls = delegate.controls_shown.borrow();
        assert_eq!(controls.len(), 1);
        let EmbedderControl::InputMethod(ime) = &controls[0] else {
            unreachable!("Expected embedder control to be an IME");
        };

        assert_eq!(ime.input_method_type(), InputMethodType::Text);
        assert_eq!(ime.text(), "servo");
        assert_eq!(ime.insertion_point(), Some(5));
    }

    click_at_point(&webview, Point2D::new(300., 300.), MouseButton::Primary);

    // The form control should be hidden when the field no longer has focus.
    let captured_delegate = delegate.clone();
    servo_test.spin(move || captured_delegate.number_of_controls_hidden.get() != 1);
}

#[test]
fn test_alert_dialog() {
    test_simple_dialog("window.alert('Alert');", |dialog| {
        let SimpleDialog::Alert(..) = dialog else {
            unreachable!("Expected dialog to be a SimpleDialog::Alert");
        };
        assert_eq!(dialog.message(), "Alert");
    });
}

#[test]
fn test_prompt_dialog() {
    test_simple_dialog("window.prompt('Prompt');", |dialog| {
        let SimpleDialog::Prompt(..) = dialog else {
            unreachable!("Expected dialog to be a SimpleDialog::Prompt");
        };
        assert_eq!(dialog.message(), "Prompt");
    });
}

#[test]
fn test_confirm_dialog() {
    test_simple_dialog("window.confirm('Confirm');", |dialog| {
        let SimpleDialog::Confirm(..) = dialog else {
            unreachable!("Expected dialog to be a SimpleDialog::Confirm");
        };
        assert_eq!(dialog.message(), "Confirm");
    });
}

// A helper function to share code among the dialog tests.
//
// `prompt` must be a string that can be used in the `onclick` attribute and therefore must
// be escaped correctly. Use single quotes instead of double quotes for string literals.
fn test_simple_dialog(prompt: &str, validate: impl Fn(&SimpleDialog)) {
    let make_test_html = |prompt: &str| {
        let html = format!(
            "data:text/html,<!DOCTYPE html>\
            <input type=\"button\" value=\"click\" style=\"width: 200px; height: 200px;\"\
            onclick=\"{}\">",
            prompt
        );
        Url::parse(&html).unwrap()
    };

    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(make_test_html(prompt))
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    // The dialog should NOT be shown.
    assert!(delegate.active_dialog.borrow().is_none());

    click_at_point(&webview, Point2D::new(100., 100.), MouseButton::Primary);
    let captured_delegate = delegate.clone();
    servo_test.spin(move || captured_delegate.active_dialog.borrow().is_none());

    let active_dialog = delegate.active_dialog.borrow();
    validate(
        active_dialog
            .as_ref()
            .expect("the spin call above ensures this is not None"),
    );
}

#[test]
fn test_can_go_forward_and_can_go_back() {
    let servo_test = ServoTest::new();

    let page_1_url = Url::parse("data:text/html,<!DOCTYPE html> page 1").unwrap();
    let page_2_url = Url::parse("data:text/html,<!DOCTYPE html> page 2").unwrap();

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(page_1_url.clone())
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    assert!(!webview.can_go_forward());
    assert!(!webview.can_go_back());

    let load_webview = webview.clone();
    webview.load(page_2_url.clone());
    servo_test.spin(move || load_webview.url() != Some(page_2_url.clone()));

    assert!(!webview.can_go_forward());
    assert!(webview.can_go_back());

    webview.go_back(1);

    let load_webview = webview.clone();
    servo_test.spin(move || load_webview.url() != Some(page_1_url.clone()));

    assert!(webview.can_go_forward());
    assert!(!webview.can_go_back());
}

#[test]
fn test_pinch_zoom_update_dom_visual_viewport() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.dom_visual_viewport_enabled = true;
        builder.preferences(preferences)
    });

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse("data:text/html,<!DOCTYPE html><body>Hello world!</body>").unwrap())
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let eval_visual_viewport = |attribute: &str| match evaluate_javascript(
        &servo_test,
        webview.clone(),
        format!("window.visualViewport.{}", attribute),
    ) {
        Ok(JSValue::Number(number)) => Some(number),
        _ => None,
    };

    // Default value of the DOM visual viewport is initialized correctly.
    assert_eq!(eval_visual_viewport("scale"), Some(1.));
    assert_eq!(eval_visual_viewport("width"), Some(500.));
    assert_eq!(eval_visual_viewport("height"), Some(500.));
    assert_eq!(eval_visual_viewport("offsetLeft"), Some(0.));
    assert_eq!(eval_visual_viewport("offsetTop"), Some(0.));

    webview.adjust_pinch_zoom(5., DevicePoint::new(100., 100.));
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    // The visual viewport size and offset is correct after a pinch zoom.
    assert_eq!(eval_visual_viewport("scale"), Some(5.));
    assert_eq!(eval_visual_viewport("width"), Some(100.));
    assert_eq!(eval_visual_viewport("height"), Some(100.));
    assert_eq!(eval_visual_viewport("offsetLeft"), Some(80.));
    assert_eq!(eval_visual_viewport("offsetTop"), Some(80.));

    // Note that the scroll vector will be affected by the pinch zoom scale.
    webview.notify_scroll_event(
        Scroll::Delta(WebViewVector::Device(DeviceVector2D::new(100., 100.))),
        WebViewPoint::Device(DevicePoint::zero()),
    );
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    // The visual viewport size and offset is correct after the scroll event.
    assert_eq!(eval_visual_viewport("scale"), Some(5.));
    assert_eq!(eval_visual_viewport("width"), Some(100.));
    assert_eq!(eval_visual_viewport("height"), Some(100.));
    assert_eq!(eval_visual_viewport("offsetLeft"), Some(100.));
    assert_eq!(eval_visual_viewport("offsetTop"), Some(100.));
}

/// A page finds `window.visualViewport` without a preference (#2790), and its size
/// follows the zoom of the page and the scale of the screen.
#[test]
fn test_visual_viewport_is_there_and_follows_the_page_zoom() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse("data:text/html,<!DOCTYPE html><body>Hello world!</body>").unwrap())
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let eval = |script: &str| evaluate_javascript(&servo_test, webview.clone(), script);

    // The script asks for the object before anything changes, so that it has to be updated.
    assert_eq!(
        eval(
            "window.resizes = 0; visualViewport.onresize = () => window.resizes++; \
             [visualViewport.width, visualViewport.height, visualViewport.scale].join()"
        ),
        Ok(JSValue::String("500,500,1".into()))
    );

    webview.set_page_zoom(2.0);
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
    assert_eq!(
        eval("[visualViewport.width, visualViewport.height, window.resizes].join()"),
        Ok(JSValue::String("250,250,1".into()))
    );

    webview.set_hidpi_scale_factor(Scale::new(2.0));
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
    assert_eq!(
        eval("[visualViewport.width, visualViewport.height, window.resizes].join()"),
        Ok(JSValue::String("125,125,2".into()))
    );
}

/// Evaluates `script` until it gives the string `expected`, for ten seconds at most.
fn wait_for_string(servo_test: &ServoTest, webview: &WebView, script: &str, expected: &str) {
    let expected = Ok(JSValue::String(expected.into()));
    let start = Instant::now();
    loop {
        let result = evaluate_javascript(servo_test, webview.clone(), script);
        if result == expected {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{script}: {result:?} instead of {expected:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `resize`, `scroll` and `scrollend` of the `VisualViewport` under a pinch zoom, and its
/// offset after the window got smaller.
#[test]
fn test_visual_viewport_events_and_smaller_window() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse("data:text/html,<!DOCTYPE html><body>Hello world!</body>").unwrap())
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "window.seen = []; for (const type of ['resize', 'scroll', 'scrollend']) \
         visualViewport.addEventListener(type, () => seen.push(type));",
    );

    // Around the origin only the size changes, and nothing else asks for a rendering update.
    webview.adjust_pinch_zoom(5., DevicePoint::zero());
    wait_for_string(&servo_test, &webview, "seen.join()", "resize");

    let _ = evaluate_javascript(&servo_test, webview.clone(), "seen = []");
    webview.notify_scroll_event(
        Scroll::Delta(WebViewVector::Device(DeviceVector2D::new(10000., 10000.))),
        WebViewPoint::Device(DevicePoint::zero()),
    );
    wait_for_string(&servo_test, &webview, "seen.join()", "scroll,scrollend");
    let offset =
        "[visualViewport.offsetLeft, visualViewport.offsetTop, visualViewport.width].join()";
    wait_for_string(&servo_test, &webview, offset, "400,400,100");

    webview.resize(PhysicalSize::new(250, 250));
    wait_for_string(&servo_test, &webview, offset, "200,200,50");
}

/// A page that comes back from the history has the `VisualViewport` of the zoom of today.
#[test]
fn test_visual_viewport_of_a_page_from_the_history() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse("data:text/html,<!DOCTYPE html><title>a</title>").unwrap())
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    wait_for_string(
        &servo_test,
        &webview,
        "window.kept = 'yes'; String(visualViewport.width)",
        "500",
    );
    webview.load(Url::parse("data:text/html,<!DOCTYPE html><title>b</title>").unwrap());
    wait_for_string(&servo_test, &webview, "document.title", "b");

    webview.set_page_zoom(2.0);
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
    webview.go_back(1);
    wait_for_string(
        &servo_test,
        &webview,
        "[document.title, window.kept, visualViewport.width].join()",
        "a,yes,250",
    );
}

/// The `VisualViewport` of a frame of another origin follows the size of the frame.
#[test]
fn test_visual_viewport_of_a_frame_of_another_origin() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = "data:text/html,<!DOCTYPE html>\
        <script>onmessage = event => window.got = event.data</script>\
        <iframe style='width: 300px; border: 0' src=\"data:text/html,<script>\
        const tell = () => parent.postMessage(String(visualViewport.width), '*');\
        visualViewport.onresize = tell; tell()</script>\"></iframe>";
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(page).unwrap())
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    wait_for_string(&servo_test, &webview, "String(window.got)", "300");
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.querySelector('iframe').style.width = '200px'",
    );
    wait_for_string(&servo_test, &webview, "String(window.got)", "200");
}

/// A handler of `resize` that changes the size of its own frame gets a second `resize`.
#[test]
fn test_visual_viewport_resize_caused_by_its_own_handler() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,<!DOCTYPE html><iframe style='width: 300px; border: 0'></iframe>",
            )
            .unwrap(),
        )
        .build();

    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "const frame = document.querySelector('iframe'); \
         const viewport = frame.contentWindow.visualViewport; \
         window.seen = []; \
         viewport.onresize = event => { \
             seen.push(viewport.width + ' ' + event.constructor.name); \
             if (seen.length == 1) { frame.style.width = '100px'; frame.offsetWidth; } \
         }; \
         frame.style.width = '200px';",
    );
    // A plain `Event`: only the `resize` of the window is a `UIEvent`.
    wait_for_string(&servo_test, &webview, "seen.join()", "200 Event,100 Event");
}

#[test]
fn test_webview_load_with_headers() {
    let servo_test = ServoTest::new();
    let request_count = Arc::new(AtomicUsize::new(0));
    let request_count_clone = request_count.clone();

    let mut headers = HeaderMap::new();
    headers.append(HeaderName::from_static("world"), "hello".parse().unwrap());
    headers.append(HeaderName::from_static("second"), "header".parse().unwrap());
    headers.append(
        HeaderName::from_static("accept-encoding"),
        "customzip".parse().unwrap(),
    );
    static MESSAGE: &'static [u8] = b"<!DOCTYPE html>\nHello";
    let handler =
        move |req: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if req.uri().path() == "/favicon.ico" {
                return;
            }
            if request_count_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 2 {
                let headers = req.headers();
                assert_eq!(
                    headers.get("world"),
                    Some(&HeaderValue::from_static("hello"))
                );
                assert_eq!(
                    headers.get("second"),
                    Some(&HeaderValue::from_static("header"))
                );

                // headers should be added if they already exist.
                assert!(
                    headers
                        .get_all("accept-encoding")
                        .iter()
                        .contains(&HeaderValue::from_static("customzip"))
                );
                assert!(headers.get_all("accept-encoding").iter().count() > 1);
            } else {
                *response.body_mut() = make_body(MESSAGE.to_vec());
            }
        };
    let (server, url) = make_server(handler);

    let delegate = Rc::new(WebViewDelegateImpl::default());

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.url().into_url())
        .build();

    {
        let delegate = delegate.clone();
        servo_test.spin(move || !delegate.url_changed.get());
    }

    let urlrequest = UrlRequest::new(url.url().into_url()).headers(headers);
    webview.load_request(urlrequest);
    {
        let request_count = request_count.clone();
        servo_test.spin(move || request_count.load(std::sync::atomic::Ordering::SeqCst) < 2);
    }
    assert_eq!(request_count.load(std::sync::atomic::Ordering::SeqCst), 2);
    server.close();
}

#[test]
fn test_refused_svg_pictures_are_named_in_the_console() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());

    // Each group uses the one before twice: 25 of them are 33 million shapes.
    let picture = |name: &str| {
        let groups: String = (1..=25)
            .map(|level| {
                let below = format!("<use href='%23l{}'/>", level - 1).repeat(2);
                format!("<g id='l{level}'>{below}</g>")
            })
            .collect();
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' id='{name}' width='9' height='9'>\
                <path id='l0' d='M0 0h1v1z'/>{groups}</svg>"
        )
    };
    let address =
        |name: &str| format!("data:image/svg%2Bxml,{}", picture(name).replace('%', "%25"));
    let page = format!(
        "data:text/html,<!doctype html><img src=\"{}\">\
            <div style=\"width:9px;height:9px;background:url(&quot;{}&quot;)\"></div>{}",
        address("first"),
        address("second"),
        picture("third"),
    );
    let _webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(&page).unwrap())
        .build();

    // One for the `<img>`, one for the background and one for the inline `<svg>`.
    let captured = delegate.clone();
    servo_test.spin(move || captured.console_messages.borrow().len() < 3);
    let messages = delegate.console_messages.borrow();
    for (level, message) in messages.iter() {
        assert!(matches!(level, servo::ConsoleLogLevel::Warn), "{message}");
        assert!(message.contains("is not shown"), "{message}");
    }
}

#[test]
fn test_svg_pictures_that_are_not_drawn_are_named_in_the_console() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());

    // Each group is a layer as large as the picture.
    let group = "<g opacity='0.5'><rect width='9' height='9'/><rect width='8' height='8'/></g>";
    let picture = |name: &str| {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' id='{name}' width='2000' height='2000' \
                viewBox='0 0 9 9'>{}</svg>",
            group.repeat(200)
        )
    };
    let address = |name: &str| format!("data:image/svg%2Bxml,{}", picture(name));
    let page = format!(
        "data:text/html,<!doctype html><img src=\"{}\">\
            <div style=\"width:2000px;height:2000px;background:url(&quot;{}&quot;)\"></div>{}",
        address("first"),
        address("second"),
        picture("third"),
    );
    let _webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(&page).unwrap())
        .build();

    // One for the `<img>`, one for the background and one for the inline `<svg>`.
    let captured = delegate.clone();
    servo_test.spin(move || captured.console_messages.borrow().len() < 3);
    let messages = delegate.console_messages.borrow();
    for (level, message) in messages.iter() {
        assert!(matches!(level, servo::ConsoleLogLevel::Warn), "{message}");
        assert!(
            message.contains("is not shown at 2000 x 2000 pixels"),
            "{message}"
        );
    }
}

#[test]
fn test_console_log_and_error_ordering() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());

    let _webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse(
                "data:text/html,<!doctype html><script>\
                    console.log('Hello');\
                    DocumentFragment.prototype.querySelector.call(document, 'body');\
                </script>",
            )
            .unwrap(),
        )
        .build();

    // Wait until both messages have arrived through the embedder channel.
    let captured = delegate.clone();
    servo_test.spin(move || captured.console_messages.borrow().len() < 2);

    let messages = delegate.console_messages.borrow();
    assert_eq!(
        messages.len(),
        2,
        "Expected exactly 2 console messages, got: {messages:?}"
    );

    // The console.log("Hello") must arrive first.
    assert!(
        messages[0].1.contains("Hello"),
        "Expected first message to contain 'Hello', got: {:?}",
        messages[0].1
    );

    // The uncaught TypeError must arrive second.
    assert!(
        messages[1].1.contains("DocumentFragment") || messages[1].1.contains("querySelector"),
        "Expected second message to contain error info, got: {:?}",
        messages[1].1
    );
}

#[test]
fn test_preferences_change() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());

    let test_page =
        Url::parse("data:text/html,<div id=\"target\" style=\"backdrop-filter: sepia(1)\"></div>")
            .expect("Data URL failed to build");

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(test_page.clone())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    assert_eq!(
        // The backdrop-filter style is feature flagged by the layout_css_backdrop_filter_enabled
        // preference, so when it is disabled, the backdrop-filter style specified in the
        // stylesheet won't parse and the computed value undefined
        Ok(JSValue::Array(vec![
            JSValue::String(String::new()),
            JSValue::String(String::new())
        ])),
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "let old_value = target.style.getPropertyValue('backdrop-filter');
            target.style.backdropFilter = 'sepia(1)';
            let new_value = target.style.getPropertyValue('backdrop-filter');
            [old_value, new_value]"
        )
    );

    servo_test
        .servo()
        .set_preference("layout_css_backdrop_filter_enabled", PrefValue::Bool(true));

    webview.reload();

    assert_eq!(
        // When layout_css_backdrop_filter_enabled is enabled, the backdrop-filter style specified
        // in the stylesheet will parse and the computed value will be that value
        Ok(JSValue::Array(vec![
            JSValue::String("sepia(1)".to_string()),
            JSValue::String("opacity(0.5)".to_string())
        ])),
        evaluate_javascript(
            &servo_test,
            webview,
            "let old_value = target.style.getPropertyValue('backdrop-filter');
            target.style.backdropFilter = 'opacity(0.5)';
            let new_value = target.style.getPropertyValue('backdrop-filter');
            [old_value, new_value]"
        )
    );
}

#[test]
fn test_fullscreen() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());

    let test_page = Url::parse(
        "data:text/html,\
        <button onclick='this.requestFullscreen()'>click</button>\
        <a href=about:blank>click</a>",
    )
    .expect("Data URL failed to build");

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(test_page.clone())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    click_at_point(&webview, Point2D::new(10., 10.), MouseButton::Primary);

    let captured = delegate.clone();
    servo_test.spin(move || !captured.fullscreen.get());

    assert!(
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "document.querySelector('a').click();"
        )
        .is_ok()
    );

    let captured = delegate.clone();
    servo_test.spin(move || captured.fullscreen.get());
}

#[test]
fn test_webview_title_updates_when_document_title_is_updated() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let test_page = Url::parse(
        "data:text/html,\
        <script>document.title='Success';</script>",
    )
    .expect("Data URL failed to build");

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(test_page.clone())
        .build();

    // Wait for the page to load
    let load_webview = webview.clone();
    servo_test.spin(move || load_webview.load_status() != LoadStatus::Complete);

    assert_eq!(webview.page_title().as_deref(), Some("Success"));
}

#[test]
fn test_webview_title_updates_when_title_element_is_created_from_javascript() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let test_page = Url::parse(
        "data:text/html,\
        <body>\
        <script>\
        let title = document.createElement('title');\
        title.textContent = 'Success';\
        document.body.appendChild(title);\
        </script>",
    )
    .expect("Data URL failed to build");

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(test_page.clone())
        .build();

    // Wait for the page to load
    let load_webview = webview.clone();
    servo_test.spin(move || load_webview.load_status() != LoadStatus::Complete);

    assert_eq!(webview.page_title().as_deref(), Some("Success"));
}

#[test]
fn test_webview_clear_history() {
    /// The entries and the current index of the last report.
    #[derive(Default)]
    struct MyDelegate {
        history: RefCell<(Vec<Url>, usize)>,
    }
    impl WebViewDelegate for MyDelegate {
        fn notify_history_changed(&self, _webview: WebView, entries: Vec<Url>, current: usize) {
            *self.history.borrow_mut() = (entries, current);
        }
    }

    let servo_test = ServoTest::new();
    servo_test.set_deadline(Duration::from_secs(60));
    let delegate = Rc::new(MyDelegate::default());
    // A page can have its title before its entry is in the history, and a report can come after
    // the title it goes with: wait for the history itself before the next step.
    let wait_for_history = |length: usize, current: usize| {
        servo_test.spin_for(
            || {
                let history = delegate.history.borrow();
                format!(
                    "a history of {length} entries at {current}, not {} at {}",
                    history.0.len(),
                    history.1
                )
            },
            || {
                let history = delegate.history.borrow();
                (history.0.len(), history.1) != (length, current)
            },
        );
    };

    let url_1 = Url::parse("data:text/html,<body><title>Success</title></body>").unwrap();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url_1)
        .build();
    {
        let webview = webview.clone();
        servo_test.spin(move || webview.page_title() != Some("Success".into()));
    }
    wait_for_history(1, 0);
    let second_url =
        Url::parse("data:text/html,<script>document.title='Success2';</script>").unwrap();
    webview.load(second_url.clone());
    {
        let webview = webview.clone();
        servo_test.spin(move || webview.page_title() != Some("Success2".into()));
    }
    wait_for_history(2, 1);

    webview.load(Url::parse("data:text/html,<script>document.title='Success3';</script>").unwrap());
    {
        let webview = webview.clone();
        servo_test.spin(move || webview.page_title() != Some("Success3".into()));
    }
    wait_for_history(3, 2);

    assert!(webview.can_go_back());

    webview.go_back(1);
    {
        let webview = webview.clone();
        servo_test.spin(move || webview.page_title() != Some("Success2".into()));
    }
    wait_for_history(3, 1);
    assert!(webview.can_go_forward());

    webview.clear_session_history();
    wait_for_history(1, 0);

    assert!(!webview.can_go_back());
    assert!(!webview.can_go_forward());
    assert_eq!(delegate.history.borrow().0, vec![second_url]);
}

#[test]
fn test_hide_animating_webview() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse("data:text/html,<script>(function frame() { requestAnimationFrame(frame) })();</script>").unwrap())
        .build();

    // Show the WebView and wait for it to start animating.
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    servo_test.spin(|| !webview.animating());

    webview.hide();
    servo_test.spin(|| webview.animating());
}

#[test]
fn test_about_memory_page_loads() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    // Create a test page containing a custom MARKER
    let test_page = Url::parse(
        "data:text/html,\
        <body>\
        <h1>MARKER</h1>\
        <script>\
        let title = document.createElement('title');\
        title.textContent = 'Success';\
        document.body.appendChild(title);\
        </script>",
    )
    .expect("Data URL failed to build");

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(test_page.clone())
        .build();

    // Wait for the page to load
    servo_test.spin(|| webview.load_status() != LoadStatus::Complete);

    let about_memory_page = Url::parse("about:memory").expect("about:memory URL failed to build");
    let about_memory_webview =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(about_memory_page.clone())
            .build();

    // Wait for about:memory to load
    servo_test.spin(|| about_memory_webview.load_status() != LoadStatus::Complete);

    // Click the "Measure" button
    assert!(
        evaluate_javascript(
            &servo_test,
            about_memory_webview.clone(),
            "document.querySelector('#startButton').click();"
        )
        .is_ok()
    );

    // Spin until you find a report entry that contains the custom MARKER. Each report's heading
    // contains the document's URL. Since we placed the MARKER in a data: URL, it will be embedded
    // in the report's heading.
    servo_test.spin(|| {
        match evaluate_javascript(
            &servo_test,
            about_memory_webview.clone(),
            r#"Array.from(document.querySelectorAll('#reports .process h4')).some(heading => heading.textContent.includes('MARKER'))"#
        )
        .expect("failed to evaluate javascript")
        {
            Boolean(true) => false,
            Boolean(false) => true,
            value => panic!("unexpected JSValue: {value:?}"),
        }
    });
}

#[test]
fn test_about_memory_copy_button() {
    let servo_test = ServoTest::new();
    let clipboard_delegate = Rc::new(SimpleClipboardDelegate::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(Url::parse("about:memory").unwrap())
        .clipboard_delegate(clipboard_delegate.clone())
        .build();
    evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.querySelector('#startButton').click();",
    )
    .expect("failed to click Measure");
    servo_test.spin(|| {
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "document.querySelector('#copyButton').disabled",
        ) != Ok(JSValue::Boolean(false))
    });

    evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.querySelector('#copyButton').click();",
    )
    .expect("failed to click Copy");
    servo_test.spin(|| clipboard_delegate.data().is_empty());
    assert!(clipboard_delegate.data().starts_with('['));
}

#[test]
fn test_favicon_cleared_and_restored_on_history_traversal() {
    let servo_test = ServoTest::new();
    static PAGE_WITHOUT_FAVICON: &'static [u8] = b"<!DOCTYPE html>\nPage without favicon";
    static PAGE_WITH_FAVICON: &'static [u8] = b"<!DOCTYPE html>\
        <!-- This is a 2x2 red square image -->
        <link rel=\"icon\" href=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEklEQVQIW2P8z8AARAwMjDAGACwBA/+8RVWvAAAAAElFTkSuQmCC\">
        Page with favicon";
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/with-icon" => PAGE_WITH_FAVICON,
                "/without-icon" => PAGE_WITHOUT_FAVICON,
                "/favicon.ico" => {
                    *response.status_mut() = StatusCode::NOT_FOUND;
                    return;
                },
                _ => unreachable!("Asked for unknown URL"),
            };
            *response.body_mut() = make_body(body.to_vec());
        };
    let (server, url) = make_server(handler);

    let with_icon_url = url.join("/with-icon").unwrap().into_url();
    let without_icon_url = url.join("/without-icon").unwrap().into_url();

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(with_icon_url.clone())
        .build();
    servo_test
        .spin(|| webview.favicon().is_none() || webview.url().as_ref() != Some(&with_icon_url));

    // Loading the page without a favicon should clear it.
    webview.load(without_icon_url.clone());
    servo_test
        .spin(|| webview.favicon().is_some() || webview.url().as_ref() != Some(&without_icon_url));

    // Traversing history to the previous page should load the icon again.
    webview.go_back(1);
    servo_test
        .spin(|| webview.favicon().is_none() || webview.url().as_ref() != Some(&with_icon_url));

    // Traversing history to the next page should clear the icon again.
    webview.go_forward(1);
    servo_test
        .spin(|| webview.favicon().is_some() || webview.url().as_ref() != Some(&without_icon_url));

    let _ = server.close();
}

#[test]
fn test_favicon_fallback_to_favicon_ico() {
    let servo_test = ServoTest::new();
    static PAGE_WITHOUT_FAVICON: &'static [u8] = b"<!DOCTYPE html>\nPage without favicon";
    static RED_SQUARE_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x06, 0x00, 0x00, 0x00, 0x72,
        0xb6, 0x0d, 0x24, 0x00, 0x00, 0x00, 0x12, 0x49, 0x44, 0x41, 0x54, 0x08, 0x5b, 0x63, 0xfc,
        0xcf, 0xc0, 0x00, 0x44, 0x0c, 0x0c, 0x8c, 0x30, 0x06, 0x00, 0x2c, 0x01, 0x03, 0xff, 0xbc,
        0x45, 0x55, 0xaf, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/without-icon" => PAGE_WITHOUT_FAVICON,
                "/favicon.ico" => {
                    *response.status_mut() = StatusCode::OK;
                    response.headers_mut().insert(
                        hyper::header::CONTENT_TYPE,
                        HeaderValue::from_static("image/png"),
                    );
                    RED_SQUARE_PNG
                },
                _ => unreachable!("Asked for unknown URL"),
            };
            *response.body_mut() = make_body(body.to_vec());
        };
    let (server, url) = make_server(handler);

    let without_icon_url = url.join("/without-icon").unwrap().into_url();

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(without_icon_url.clone())
        .build();

    // The page has no <link rel="icon">, but /favicon.ico should be fetched as a fallback.
    servo_test
        .spin(|| webview.favicon().is_none() || webview.url().as_ref() != Some(&without_icon_url));
    assert!(webview.favicon().is_some());

    let _ = server.close();
}

/// The bytes of the answers that the network keeps for preloads.
fn kept_preload_bytes(servo_test: &ServoTest) -> usize {
    let report: Arc<Mutex<Option<MemoryReportResult>>> = Arc::default();
    let report_from_callback = report.clone();
    let callback = GenericCallback::new(move |result| {
        if let Ok(result) = result {
            *report_from_callback.lock().unwrap() = Some(result);
        }
    })
    .expect("Should be able to create a memory report callback");
    servo_test.servo().create_memory_report(callback);

    let waiting = report.clone();
    servo_test.spin(move || waiting.lock().unwrap().is_none());

    let result = report.lock().unwrap().take().expect("a memory report");
    result
        .results
        .iter()
        .flat_map(|process| process.reports.iter())
        .filter(|report| report.path == ["preloaded-resources"])
        .map(|report| report.size)
        .sum()
}

#[test]
fn test_the_preloads_of_a_page_that_goes_are_forgotten() {
    const SIZE: usize = 100_000;
    // For the whole test, and before the runner ends it after 20 seconds (`.config/nextest.toml`),
    // so that a failure shows its own message.
    let deadline = Instant::now() + Duration::from_secs(15);
    let servo_test = ServoTest::new();
    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let body = match request.uri().path() {
                "/" => b"<!DOCTYPE html><iframe src=/frame></iframe>".to_vec(),
                "/frame" => b"<!DOCTYPE html><link rel=preload as=fetch href=/unused>".to_vec(),
                _ => vec![b'a'; SIZE],
            };
            *response.body_mut() = make_body(body);
        };
    let (server, url) = make_server(handler);

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.as_url().clone())
        .build();
    servo_test.spin(move || !delegate.load_status_changed.get());

    // The answer comes on its own time, after the page has loaded or before.
    while kept_preload_bytes(&servo_test) < SIZE {
        assert!(Instant::now() < deadline, "the preload was not kept");
    }

    let removed = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.querySelector('iframe').remove(); true",
    );
    assert_eq!(removed, Ok(Boolean(true)));
    while kept_preload_bytes(&servo_test) > 0 {
        assert!(
            Instant::now() < deadline,
            "the preload of a page that is gone was kept"
        );
    }

    let _ = server.close();
}

/// A server that keeps every request open until the test answers it.
struct HeldServer {
    port: u16,
    requests: Arc<Mutex<Vec<(String, Option<TcpStream>)>>>,
}

impl HeldServer {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("Could not bind a listener");
        let port = listener.local_addr().expect("No local address").port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let accepted = requests.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let accepted = accepted.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(&stream);
                    let mut request_line = String::new();
                    if reader.read_line(&mut request_line).is_err() {
                        return;
                    }
                    let mut header = String::new();
                    while reader.read_line(&mut header).is_ok_and(|read| read > 2) {
                        header.clear();
                    }
                    if let Some(path) = request_line.split(' ').nth(1) {
                        accepted
                            .lock()
                            .unwrap()
                            .push((path.to_owned(), Some(stream)));
                    }
                });
            }
        });
        Self { port, requests }
    }

    fn url(&self, path: &str) -> Url {
        Url::parse(&format!("http://127.0.0.1:{}{path}", self.port)).unwrap()
    }

    fn requests_for(&self, path: &str) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(requested, _)| requested == path)
            .count()
    }

    fn wait_for_requests(&self, servo_test: &ServoTest, path: &str, count: usize) {
        spin_for(servo_test, path, || self.requests_for(path) >= count);
    }

    /// The browser closes every connection that asks for `path` within a second.
    fn wait_for_close(&self, servo_test: &ServoTest, path: &str) {
        let streams: Vec<TcpStream> = self
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(requested, _)| requested == path)
            .filter_map(|(_, stream)| stream.as_ref()?.try_clone().ok())
            .collect();
        assert!(!streams.is_empty(), "no open request for {path}");
        let start = Instant::now();
        for mut stream in streams {
            stream.set_nonblocking(true).unwrap();
            // Nothing to read yet, or something: the connection is open.
            while match stream.read(&mut [0; 64]) {
                Ok(read) => read > 0,
                Err(error) => error.kind() == ErrorKind::WouldBlock,
            } {
                assert!(
                    start.elapsed() < Duration::from_secs(1),
                    "the connection for {path} stayed open"
                );
                servo_test.servo().spin_event_loop();
                std::thread::sleep(Duration::from_millis(10));
            }
            stream.set_nonblocking(false).unwrap();
        }
    }

    /// Send only the headers of an answer of `length` bytes to the requests for `path` that are
    /// open, and keep them open for the body.
    fn answer_headers(&self, path: &str, length: usize) {
        for (requested, stream) in self.requests.lock().unwrap().iter_mut() {
            if requested == path &&
                let Some(stream) = stream
            {
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                     Connection: close\r\nContent-Length: {length}\r\n\r\n"
                );
            }
        }
    }

    /// A part of the body that [`Self::answer_headers`] announced; the connection stays open.
    fn send_part(&self, path: &str, part: &str) {
        for (requested, stream) in self.requests.lock().unwrap().iter_mut() {
            if requested == path &&
                let Some(stream) = stream
            {
                let _ = write!(stream, "{part}");
            }
        }
    }

    /// The body that [`Self::answer_headers`] announced.
    fn send_body(&self, path: &str, body: &str) {
        for (requested, stream) in self.requests.lock().unwrap().iter_mut() {
            if requested == path &&
                let Some(mut stream) = stream.take()
            {
                let _ = write!(stream, "{body}");
            }
        }
    }

    /// Answer the requests for `path` that are still open with 204, which leaves the document
    /// that asked where it is.
    fn answer_no_content(&self, path: &str) {
        for (requested, stream) in self.requests.lock().unwrap().iter_mut() {
            if requested == path &&
                let Some(mut stream) = stream.take()
            {
                // The browser may have given the request up.
                let _ = write!(
                    stream,
                    "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
                );
            }
        }
    }

    /// Answer the requests for `path` that are still open.
    fn answer(&self, path: &str, body: &str) {
        for (requested, stream) in self.requests.lock().unwrap().iter_mut() {
            if requested != path {
                continue;
            }
            if let Some(mut stream) = stream.take() {
                // The browser may have given the request up.
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                     Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            }
        }
    }
}

/// A server that answers every request at once with an empty page, and notes the paths.
fn page_server() -> (Server, Url, Arc<Mutex<Vec<String>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let noted = requests.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            noted.lock().unwrap().push(request.uri().path().to_owned());
            response.headers_mut().insert(
                hyper::header::CONTENT_TYPE,
                HeaderValue::from_static("text/html"),
            );
            *response.body_mut() = make_body(b"<!DOCTYPE html><title>page</title>".to_vec());
        },
    );
    (server, url.url().into_url(), requests)
}

/// Spin until `done`, and fail rather than hang if that never comes.
fn spin_for(servo_test: &ServoTest, what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    servo_test.spin(move || {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "gave up waiting for {what}"
        );
        !done()
    });
}

/// Give what must not happen the time to happen.
fn spin_a_while(servo_test: &ServoTest) {
    let start = Instant::now();
    servo_test.spin(move || start.elapsed() < Duration::from_secs(2));
}

fn wait_for_page(servo_test: &ServoTest, webview: &WebView, url: &Url) {
    spin_for(servo_test, url.as_str(), || {
        webview.url().as_ref() == Some(url) && webview.load_status() == LoadStatus::Complete
    });
}

/// The `about:blank` that a new tab begins with may be made after the page of an address
/// given to the tab at once; its empty title must not stay (issue #2308).
#[test]
fn test_a_new_tab_given_an_address_keeps_the_title_of_its_page() {
    let servo_test = ServoTest::new();
    let url = Url::parse("data:text/html,<title>Given</title>").unwrap();
    let webviews: Vec<WebView> = (0..40)
        .map(|_| {
            let webview =
                WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
                    .build();
            webview.load(url.clone());
            webview
        })
        .collect();
    for webview in &webviews {
        wait_for_page(&servo_test, webview, &url);
    }
    spin_a_while(&servo_test);
    let titles: Vec<_> = webviews
        .iter()
        .map(|webview| webview.page_title())
        .collect();
    assert_eq!(titles, vec![Some("Given".to_owned()); 40]);
}

/// A page that was busy while it was left has not heard of it yet: the title and the icon that
/// it sets then must not stay in place of those of the page shown (issue #2316).
#[test]
fn test_a_page_that_was_left_does_not_change_the_title_of_the_page_shown() {
    a_left_page_sets_late(Some("Late"));
}

/// The same for a page that sets only its icon late: no title of its comes to be noticed.
#[test]
fn test_a_page_that_was_left_does_not_change_the_icon_of_the_page_shown() {
    a_left_page_sets_late(None);
}

/// Leaves a page while `alert` keeps it busy, which lasts until the test answers it. The page
/// then sets its icon, and `late_title` if there is one.
fn a_left_page_sets_late(late_title: Option<&str>) {
    let servo_test = ServoTest::new();
    // Before nextest ends the test, so that the wait that failed is printed.
    servo_test.set_deadline(Duration::from_secs(15));
    let left = Url::parse(
        "data:text/html,<title>Left</title>\
         <link rel=icon href=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEklEQVQIW2P8z8AARAwMjDAGACwBA/+8RVWvAAAAAElFTkSuQmCC\">",
    )
    .unwrap();
    let shown = Url::parse("data:text/html,<title>Shown</title>").unwrap();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(left.clone())
        .build();
    wait_for_page(&servo_test, &webview, &left);
    servo_test.spin(|| webview.favicon().is_none());

    // The icon comes from the image cache the second time, so it is sent at once.
    let set_title = late_title
        .map(|title| format!("document.title = '{title}';"))
        .unwrap_or_default();
    let script = format!(
        "setTimeout(() => {{
            alert('busy');
            document.head.append(document.querySelector('link').cloneNode());
            {set_title}
        }}, 0)"
    );
    evaluate_javascript(&servo_test, webview.clone(), script).expect("Should start the timer");
    servo_test.spin(|| delegate.active_dialog.borrow().is_none());

    webview.load(shown.clone());
    wait_for_page(&servo_test, &webview, &shown);
    servo_test
        .spin(|| webview.page_title().as_deref() != Some("Shown") || webview.favicon().is_some());

    delegate.titles.borrow_mut().clear();
    delegate.favicon_changes.set(0);
    let Some(SimpleDialog::Alert(dialog)) = delegate.active_dialog.borrow_mut().take() else {
        panic!("Expected the alert of the page that was left");
    };
    dialog.confirm();
    servo_test.spin_for(
        || "the late icon and title of the page that was left".to_owned(),
        || {
            delegate.favicon_changes.get() == 0 ||
                late_title.is_some_and(|title| {
                    !delegate.titles.borrow().contains(&Some(title.to_owned()))
                })
        },
    );
    servo_test.spin_for(
        || "the title and the icon of the page shown".to_owned(),
        || webview.page_title().as_deref() != Some("Shown") || webview.favicon().is_some(),
    );
    spin_a_while(&servo_test);
    assert_eq!(webview.page_title().as_deref(), Some("Shown"));
    assert!(webview.favicon().is_none());

    webview.go_back(1);
    servo_test.spin_for(
        || "the newest title and icon of the page gone back to".to_owned(),
        || {
            webview.url().as_ref() != Some(&left) ||
                webview.page_title().as_deref() != Some(late_title.unwrap_or("Left")) ||
                webview.favicon().is_none()
        },
    );
}

/// The path of the address shown, and the length of the history.
fn shown_and_history_length(servo_test: &ServoTest, webview: &WebView) -> (String, f64) {
    let path = webview
        .url()
        .map_or_else(String::new, |url| url.path().into());
    match evaluate_javascript(servo_test, webview.clone(), "history.length") {
        Ok(JSValue::Number(length)) => (path, length),
        other => panic!("history.length gave {other:?}"),
    }
}

/// A page that is left while it loads says nothing more while it is away, and a page taken out
/// of the history fires no `load`: the load status is that of the page shown all the same
/// (issue #1370).
#[test]
fn test_load_status_after_a_traversal_is_that_of_the_page_shown() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let webview = web_view_showing(&servo_test, &first);
    let shows_loading = |page: &Url| {
        spin_for(&servo_test, page.as_str(), || {
            webview.url().as_ref() == Some(page) && webview.load_status() != LoadStatus::Complete
        });
    };

    // The second page is left while its picture is on the way.
    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);
    slow.answer("/b", "<!DOCTYPE html><img src='/held'>");
    slow.wait_for_requests(&servo_test, "/held", 1);
    shows_loading(&slow.url("/b"));

    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &first);

    // Taken out of the history, it still loads.
    webview.go_forward(1);
    shows_loading(&slow.url("/b"));
    slow.answer("/held", "");
    wait_for_page(&servo_test, &webview, &slow.url("/b"));
    server.close();
}

#[test]
fn test_typed_load_replaces_a_page_that_never_answers() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let typed = url.join("/c").unwrap();

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(first.clone())
        .build();
    wait_for_page(&servo_test, &webview, &first);

    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);
    webview.load(typed.clone());
    wait_for_page(&servo_test, &webview, &typed);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/c".into(), 2.0)
    );

    // The page that was pending answers late: it must change nothing, nor even be made.
    slow.answer("/b", "<!DOCTYPE html><img src='/from-b'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-b"), 0);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/c".into(), 2.0)
    );

    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &first);
    assert!(!webview.can_go_back());
    server.close();
}

#[test]
fn test_typed_load_replaces_the_first_page_of_a_new_tab() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let typed = url.join("/c").unwrap();

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .private(true)
        .url(slow.url("/b"))
        .build();
    slow.wait_for_requests(&servo_test, "/b", 1);
    webview.resize(PhysicalSize::new(300, 200));
    webview.load(typed.clone());
    wait_for_page(&servo_test, &webview, &typed);

    slow.answer("/b", "<!DOCTYPE html><img src='/from-b'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-b"), 0);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/c".into(), 1.0)
    );
    assert!(!webview.can_go_back());
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), "innerWidth"),
        Ok(JSValue::Number(300.0))
    );

    // The tab is still private: an ordinary tab does not see its cookie.
    assert_eq!(
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "document.cookie = 'kind=private'; document.cookie"
        ),
        Ok(JSValue::String("kind=private".into()))
    );
    let ordinary = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(typed.clone())
        .build();
    wait_for_page(&servo_test, &ordinary, &typed);
    assert_eq!(
        evaluate_javascript(&servo_test, ordinary, "document.cookie"),
        Ok(JSValue::String(String::new()))
    );
    server.close();
}

/// Lets every navigation go, and notes its path.
struct NavigationAsked(RefCell<Vec<String>>);

impl WebViewDelegate for NavigationAsked {
    fn request_navigation(&self, _webview: WebView, request: NavigationRequest) {
        self.0.borrow_mut().push(request.url.path().to_owned());
        request.allow();
    }
}

fn web_view_loading(servo_test: &ServoTest, url: Url) -> WebView {
    WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(url)
        .build()
}

#[test]
fn test_stop_ends_a_pending_page() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, requests) = page_server();
    let first = url.join("/a").unwrap();
    let webview = web_view_showing(&servo_test, &first);
    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);
    spin_for(&servo_test, "the pending address", || {
        webview.pending_load_url() == Some(slow.url("/b"))
    });
    // The page shown is complete for as long as the other has not come.
    assert_eq!(webview.load_status(), LoadStatus::Complete);

    webview.stop();
    assert_eq!(webview.pending_load_url(), None);
    spin_a_while(&servo_test);
    slow.answer("/b", "<!DOCTYPE html><img src='/from-b'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-b"), 0);
    assert_eq!(webview.pending_load_url(), None);
    assert_eq!(webview.load_status(), LoadStatus::Complete);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/a".into(), 1.0)
    );

    // The tab is usable, by the person and by the page.
    run_script(&servo_test, &webview, "location.href = '/c'");
    wait_for_page(&servo_test, &webview, &url.join("/c").unwrap());
    assert!(requests.lock().unwrap().iter().any(|path| path == "/c"));
    server.close();
}

#[test]
fn test_stop_gives_a_tab_without_a_page_the_empty_one() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let webview = web_view_loading(&servo_test, slow.url("/a"));
    slow.wait_for_requests(&servo_test, "/a", 1);
    spin_for(&servo_test, "the pending address", || {
        webview.pending_load_url() == Some(slow.url("/a"))
    });

    webview.stop();
    wait_for_page(&servo_test, &webview, &Url::parse("about:blank").unwrap());
    assert_eq!(webview.pending_load_url(), None);
    slow.answer("/a", "<!DOCTYPE html><img src='/from-a'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-a"), 0);

    let next = url.join("/c").unwrap();
    webview.load(next.clone());
    wait_for_page(&servo_test, &webview, &next);
    server.close();
}

/// A page that is there and still waits for a picture, or for a frame.
#[test]
fn test_stop_ends_the_load_of_the_page_shown() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let webview = web_view_loading(&servo_test, slow.url("/a"));
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer(
        "/a",
        "<!DOCTYPE html><body><script>onload = () => window.loadFired = true</script>\
         <img src='/picture'><iframe src='/frame'></iframe>",
    );
    slow.wait_for_requests(&servo_test, "/picture", 1);
    slow.wait_for_requests(&servo_test, "/frame", 1);
    spin_for(&servo_test, "the head", || {
        webview.load_status() == LoadStatus::HeadParsed
    });

    webview.stop();
    assert_eq!(webview.load_status(), LoadStatus::Stopped);
    spin_a_while(&servo_test);
    slow.answer("/frame", "<!DOCTYPE html><img src='/from-frame'>");
    slow.answer("/picture", "not a picture");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-frame"), 0);
    assert_eq!(webview.load_status(), LoadStatus::Stopped);
    let state = evaluate_javascript(
        &servo_test,
        webview,
        "document.readyState + ' ' + window.loadFired",
    );
    assert_eq!(state, Ok(JSValue::String("complete undefined".into())));
}

#[test]
fn test_stop_ends_a_reload() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let webview = web_view_loading(&servo_test, slow.url("/a"));
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));

    // Stopped before the page has asked for itself again.
    webview.reload();
    webview.stop();
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/a"), 1);
    assert_eq!(webview.pending_load_url(), None);
    assert_eq!(webview.load_status(), LoadStatus::Stopped);

    // A later one is not held back, and is stopped while the server is silent.
    webview.reload();
    slow.wait_for_requests(&servo_test, "/a", 2);
    webview.stop();
    spin_a_while(&servo_test);
    slow.answer("/a", "<!DOCTYPE html><img src='/from-the-reload'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-the-reload"), 0);
    assert_eq!(webview.load_status(), LoadStatus::Stopped);
}

/// Stop ends the requests of what it stops: the server sees each connection close.
#[test]
fn test_stop_closes_the_connection_of_a_pending_page() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();

    let webview = web_view_showing(&servo_test, &url.join("/a").unwrap());
    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);
    webview.stop();
    slow.wait_for_close(&servo_test, "/b");

    // And of a tab whose first page has not come.
    let first = web_view_loading(&servo_test, slow.url("/first"));
    slow.wait_for_requests(&servo_test, "/first", 1);
    first.stop();
    slow.wait_for_close(&servo_test, "/first");
    server.close();
}

#[test]
fn test_stop_closes_the_connections_of_frames_and_pictures() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let other = HeldServer::new();
    let webview = web_view_loading(&servo_test, slow.url("/a"));
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer(
        "/a",
        &format!(
            "<!DOCTYPE html><style>body {{ background: url(/background) }}</style>\
             <body><img src='/picture'><iframe src='/frame'></iframe>\
             <iframe src='{}'></iframe>",
            other.url("/outer")
        ),
    );
    for path in ["/picture", "/background", "/frame"] {
        slow.wait_for_requests(&servo_test, path, 1);
    }
    other.wait_for_requests(&servo_test, "/outer", 1);
    other.answer(
        "/outer",
        "<!DOCTYPE html><body><img src='/picture'><iframe src='/inner'></iframe>",
    );
    for path in ["/picture", "/inner"] {
        other.wait_for_requests(&servo_test, path, 1);
    }

    webview.stop();
    for path in ["/picture", "/background", "/frame"] {
        slow.wait_for_close(&servo_test, path);
    }
    for path in ["/picture", "/inner"] {
        other.wait_for_close(&servo_test, path);
    }
}

/// A page's own `history.back()` that waits behind the load is stopped with it.
#[test]
fn test_stop_drops_a_traversal_that_waits_behind_the_load() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let second = url.join("/c").unwrap();
    let webview = web_view_loading(&servo_test, slow.url("/a"));
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);
    let mut fragment = second.clone();
    fragment.set_fragment(Some("x"));
    run_script(&servo_test, &webview, "location.hash = 'x'");
    wait_for_page(&servo_test, &webview, &fragment);

    // The first loads `/a` again, and the second waits for it.
    run_script(&servo_test, &webview, "history.go(-2); history.back()");
    slow.wait_for_requests(&servo_test, "/a", 2);
    spin_a_while(&servo_test);
    webview.stop();
    spin_for(&servo_test, "the history to return", || {
        webview.url().as_ref() == Some(&fragment) && !webview.can_go_forward()
    });

    // The next one the page asks for is the only one: one step, and nothing is loaded.
    run_script(&servo_test, &webview, "history.back()");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/a"), 2);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/c".into(), 3.0)
    );
    assert_eq!(webview.url(), Some(second));
    server.close();
}

/// A `history.back()` that the page calls when Stop is already on its way to it is stopped too.
#[test]
fn test_stop_drops_a_traversal_asked_for_as_it_arrives() {
    let servo_test = ServoTest::new();
    let signal = HeldServer::new();
    let (server, url, _) = page_server();
    let page = url.join("/c").unwrap();
    let webview = web_view_showing(&servo_test, &page);
    let mut fragment = page.clone();
    fragment.set_fragment(Some("x"));
    run_script(&servo_test, &webview, "location.hash = 'x'");
    wait_for_page(&servo_test, &webview, &fragment);

    run_script(
        &servo_test,
        &webview,
        &format!(
            "setTimeout(() => {{ fetch('{}', {{ mode: 'no-cors' }}); \
             const end = Date.now() + 2000; while (Date.now() < end) {{}} history.back(); }})",
            signal.url("/busy")
        ),
    );
    signal.wait_for_requests(&servo_test, "/busy", 1);
    webview.stop();
    let start = Instant::now();
    servo_test.spin(move || start.elapsed() < Duration::from_secs(4));
    assert_eq!(webview.url(), Some(fragment));
    server.close();
}

/// The next page has taken the tab and none of its body has come when Stop is pressed. Stopping
/// it ends its parser, which puts a body in. That is not reported.
#[test]
fn test_stop_as_the_headers_arrive_leaves_no_load_going() {
    let servo_test = ServoTest::new();
    let server = HeldServer::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(server.url("/a"))
        .build();
    answer_page(&servo_test, &server, "/a", 1);
    wait_for_page(&servo_test, &webview, &server.url("/a"));

    let next = server.url("/next");
    delegate.load_statuses.borrow_mut().clear();
    webview.load(next.clone());
    server.wait_for_requests(&servo_test, "/next", 1);
    server.answer_headers("/next", 100_000);
    spin_for(&servo_test, "the next page to take the tab", || {
        webview.url().as_ref() == Some(&next)
    });
    let statuses = delegate.load_statuses.take();
    assert!(
        !statuses.contains(&LoadStatus::HeadParsed),
        "a body before Stop: {statuses:?}"
    );
    webview.stop();
    delegate.load_statuses.borrow_mut().clear();

    spin_a_while(&servo_test);
    // No start of a load and no body, not even for a short time.
    let statuses = delegate.load_statuses.borrow();
    assert!(
        !statuses.contains(&LoadStatus::Started) && !statuses.contains(&LoadStatus::HeadParsed),
        "reported after Stop: {statuses:?}"
    );
    assert_eq!(webview.url(), Some(next));
}

/// The page that follows a stopped one is reported as started, although the stopped one never got
/// further than that.
#[test]
fn test_a_page_loaded_after_a_stop_is_reported_as_started() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let body = "<!DOCTYPE html><title>a page</title>";
    let webview = web_view_loading(&servo_test, slow.url("/a"));
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer_headers("/a", body.len());
    spin_for(&servo_test, "the first address", || {
        webview.url() == Some(slow.url("/a"))
    });

    webview.stop();
    webview.load(slow.url("/b"));
    assert_eq!(webview.load_status(), LoadStatus::Stopped);
    slow.wait_for_requests(&servo_test, "/b", 1);
    slow.answer_headers("/b", body.len());
    spin_for(&servo_test, "the second address", || {
        webview.url() == Some(slow.url("/b"))
    });
    assert_eq!(webview.load_status(), LoadStatus::Started);

    slow.send_body("/b", body);
    wait_for_page(&servo_test, &webview, &slow.url("/b"));
}

/// The same for a page that does not answer: its script waits for the server, so it cannot say
/// that its load has ended. The next page is of another site, whose thread is free.
#[test]
fn test_a_page_loaded_after_a_stop_that_is_not_answered_is_reported_as_started() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let next = HeldServer::new();
    let body = "<!DOCTYPE html><title>a page</title>";
    let mut busy = slow.url("/a");
    busy.set_host(Some("localhost")).unwrap();
    let webview = web_view_loading(&servo_test, busy.clone());
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer(
        "/a",
        "<!DOCTYPE html><script>const held = new XMLHttpRequest();\
         held.open('GET', '/held', false); held.send(); fetch('/answers-again')</script>",
    );
    slow.wait_for_requests(&servo_test, "/held", 1);
    spin_for(&servo_test, "the page that does not answer", || {
        webview.url().as_ref() == Some(&busy) && webview.load_status() == LoadStatus::Started
    });

    webview.stop();
    webview.load(next.url("/b"));
    assert_eq!(webview.load_status(), LoadStatus::Stopped);
    next.wait_for_requests(&servo_test, "/b", 1);
    next.answer_headers("/b", body.len());
    spin_for(&servo_test, "the second page, as started", || {
        webview.url() == Some(next.url("/b")) && webview.load_status() == LoadStatus::Started
    });
    assert_eq!(slow.requests_for("/answers-again"), 0);

    // The first page hears of the stop only now, and that changes nothing in the tab.
    slow.answer("/held", "");
    spin_a_while(&servo_test);
    assert_eq!(webview.load_status(), LoadStatus::Started);
    next.send_body("/b", body);
    wait_for_page(&servo_test, &webview, &next.url("/b"));
}

/// Holds each navigation for the test to answer.
#[derive(Default)]
struct NavigationHeld(RefCell<Vec<NavigationRequest>>);

impl WebViewDelegate for NavigationHeld {
    fn request_navigation(&self, _webview: WebView, request: NavigationRequest) {
        self.0.borrow_mut().push(request);
    }
}

#[test]
fn test_stop_drops_a_navigation_that_waits_for_its_answer() {
    let servo_test = ServoTest::new();
    let (server, url, requests) = page_server();
    let first = url.join("/a").unwrap();
    let delegate = Rc::new(NavigationHeld::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(first.clone())
        .build();
    wait_for_page(&servo_test, &webview, &first);
    run_script(&servo_test, &webview, "location.href = '/d'");
    spin_for(&servo_test, "the navigation", || {
        !delegate.0.borrow().is_empty()
    });

    webview.stop();
    spin_a_while(&servo_test);
    for request in delegate.0.take() {
        request.allow();
    }
    spin_a_while(&servo_test);
    assert!(!requests.lock().unwrap().iter().any(|path| path == "/d"));
    server.close();
}

/// Stop, while the answer for the next page already waits for a busy script thread. That page
/// may then say that it loads before it is told to exit, and the page shown has to say again
/// that it has loaded (issue #1245). Which of the two the thread takes first is random, so
/// this is tried several times.
#[test]
fn test_stop_as_the_answer_arrives_leaves_the_page_shown_complete() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let first = slow.url("/a");
    let webview = web_view_loading(&servo_test, first.clone());
    answer_page(&servo_test, &slow, "/a", 1);
    wait_for_page(&servo_test, &webview, &first);

    let spin_for_time = |time: Duration| {
        let start = Instant::now();
        servo_test.spin(move || start.elapsed() < time);
    };
    for round in 0..6 {
        let path = format!("/b{round}");
        webview.load(slow.url(&path));
        slow.wait_for_requests(&servo_test, &path, 1);
        // Whether the script has ended, and if so whether it ran without an error.
        let done = Rc::new(Cell::new(None));
        let set_done = done.clone();
        // In a block: the window is the same in every round, and a `const` would be global.
        webview.evaluate_javascript(
            "{ const end = Date.now() + 1000; while (Date.now() < end) {} }",
            move |result| set_done.set(Some(result.is_ok())),
        );
        spin_for_time(Duration::from_millis(300));
        slow.answer(&path, "<!DOCTYPE html><title>b</title>");
        spin_for_time(Duration::from_millis(300));
        assert_eq!(done.get(), None, "the page was to be busy still");
        webview.stop();

        spin_for(&servo_test, "the busy script", || done.get().is_some());
        assert_eq!(done.get(), Some(true), "round {round}");
        spin_for_time(Duration::from_millis(500));
        assert_eq!(webview.load_status(), LoadStatus::Complete, "round {round}");
        assert_eq!(webview.url(), Some(first.clone()), "round {round}");
    }
}

/// Back that has to load its document again: the history returns to the page that is shown.
#[test]
fn test_stop_ends_a_pending_traversal() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let second = url.join("/c").unwrap();
    let webview = web_view_loading(&servo_test, slow.url("/a"));
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);

    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a", 2);
    // The history has moved to the first entry, while the second page is still shown.
    spin_for(&servo_test, "the history to move back", || {
        !webview.can_go_back()
    });
    webview.stop();
    spin_for(&servo_test, "the history to return", || {
        webview.can_go_back()
    });
    assert_eq!(webview.url(), Some(second.clone()));
    assert!(!webview.can_go_forward());
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/c".into(), 2.0)
    );
    server.close();
}

/// A frame of another origin is out of the page's reach, and stops as well.
#[test]
fn test_stop_ends_the_load_of_a_frame_of_another_origin() {
    let servo_test = ServoTest::new();
    let page = HeldServer::new();
    let other = HeldServer::new();
    let webview = web_view_loading(&servo_test, page.url("/a"));
    page.wait_for_requests(&servo_test, "/a", 1);
    page.answer(
        "/a",
        &format!(
            "<!DOCTYPE html><iframe src='{}'></iframe>",
            other.url("/frame")
        ),
    );
    other.wait_for_requests(&servo_test, "/frame", 1);
    other.answer(
        "/frame",
        "<!DOCTYPE html><body><script>onload = () => fetch('/loaded')</script>\
         <img src='/picture'>",
    );
    other.wait_for_requests(&servo_test, "/picture", 1);

    webview.stop();
    spin_a_while(&servo_test);
    other.answer("/picture", "not a picture");
    spin_a_while(&servo_test);
    assert_eq!(other.requests_for("/loaded"), 0);
}

/// Presses Escape and answers what the page did with it, after `events_before` other events.
fn press_escape(
    servo_test: &ServoTest,
    webview: &WebView,
    delegate: &Rc<WebViewDelegateImpl>,
    events_before: usize,
) -> InputEventResult {
    webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
        KeyState::Down,
        Key::Named(NamedKey::Escape),
    )));
    spin_for(servo_test, "the answer to Escape", || {
        delegate.input_events_handled.get() > events_before
    });
    delegate
        .input_event_result
        .borrow()
        .expect("An event was handled")
}

/// An Escape that closes a dialog is used, so the window does not stop the load with it.
#[test]
fn test_escape_is_consumed_when_it_closes_a_dialog() {
    let servo_test = ServoTest::new();
    for (script, used) in [
        ("document.querySelector('dialog').showModal()", true),
        ("", false),
    ] {
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse("data:text/html,<dialog>a dialog</dialog>").unwrap())
            .build();
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        run_script(&servo_test, &webview, script);

        let result = press_escape(&servo_test, &webview, &delegate, 0);
        assert_eq!(
            result.contains(InputEventResult::Consumed),
            used,
            "{script:?}"
        );
        assert!(!result.contains(InputEventResult::DefaultPrevented));
    }
}

#[test]
fn test_escape_is_consumed_when_it_leaves_fullscreen() {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(
            Url::parse("data:text/html,<button onclick='this.requestFullscreen()'>click</button>")
                .unwrap(),
        )
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    click_at_point(&webview, Point2D::new(10., 10.), MouseButton::Primary);
    // The click is three events: all are answered before Escape is pressed.
    spin_for(&servo_test, "fullscreen", || {
        delegate.fullscreen.get() && delegate.input_events_handled.get() == 3
    });

    let result = press_escape(&servo_test, &webview, &delegate, 3);
    assert!(result.contains(InputEventResult::Consumed));
    spin_for(&servo_test, "the end of fullscreen", || {
        !delegate.fullscreen.get()
    });
}

#[test]
fn test_load_of_a_page_does_not_replace_a_pending_page() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, requests) = page_server();
    let first = url.join("/a").unwrap();

    let delegate = Rc::new(NavigationAsked(RefCell::default()));
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(first.clone())
        .build();
    wait_for_page(&servo_test, &webview, &first);

    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);
    let _ = evaluate_javascript(&servo_test, webview.clone(), "location.href = '/d'");
    spin_for(&servo_test, "the page's navigation", || {
        delegate.0.borrow().iter().any(|path| path == "/d")
    });
    spin_a_while(&servo_test);

    slow.answer("/b", "<!DOCTYPE html><title>b</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/b"));
    assert!(!requests.lock().unwrap().iter().any(|path| path == "/d"));
    server.close();
}

/// Whether a script thread has a document with this address. Script threads report their memory
/// under `url(<the addresses of their documents>)`.
fn has_document(servo_test: &ServoTest, url: &Url) -> bool {
    let report: Arc<Mutex<Option<MemoryReportResult>>> = Arc::default();
    let report_from_callback = report.clone();
    let callback = GenericCallback::new(move |result| {
        if let Ok(result) = result {
            *report_from_callback.lock().unwrap() = Some(result);
        }
    })
    .expect("Should be able to create a memory report callback");
    servo_test.servo().create_memory_report(callback);

    let waiting = report.clone();
    servo_test.spin(move || waiting.lock().unwrap().is_none());

    let result = report.lock().unwrap().take().expect("a memory report");
    result
        .results
        .iter()
        .flat_map(|process| process.reports.iter())
        .filter_map(|report| report.path.first())
        .any(|name| name.starts_with("url(") && name.contains(url.as_str()))
}

/// A traversal that has to load a document again moves the history before the document is there.
/// An address typed meanwhile ends it, and follows the page that is shown.
#[test]
fn test_typed_load_replaces_a_traversal_that_never_answers() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let second = url.join("/c").unwrap();
    let typed = url.join("/e").unwrap();

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(slow.url("/a"))
        .build();
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);

    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a", 2);
    webview.load(slow.url("/d"));
    slow.wait_for_requests(&servo_test, "/d", 1);
    // The traversal is over, and the history is back on the page that is shown.
    spin_for(&servo_test, "the history to move back", || {
        !webview.can_go_forward() && webview.can_go_back()
    });
    webview.load(typed.clone());
    wait_for_page(&servo_test, &webview, &typed);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/e".into(), 3.0)
    );

    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &second);
    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a", 3);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    assert!(!webview.can_go_back());
    server.close();
}

#[test]
fn test_screenshot_asked_for_while_a_page_is_pending_shows_the_typed_page() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let red = Url::parse("data:text/html,<body style='background: rgb(255, 0, 0)'>").unwrap();
    let green = Url::parse("data:text/html,<body style='background: rgb(0, 255, 0)'>").unwrap();

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(red.clone())
        .build();
    wait_for_page(&servo_test, &webview, &red);
    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);

    let screenshot = Rc::new(RefCell::new(None));
    let result = screenshot.clone();
    webview.take_screenshot(None, move |image| *result.borrow_mut() = Some(image));
    spin_a_while(&servo_test);
    assert!(screenshot.borrow().is_none());

    webview.load(green);
    spin_for(&servo_test, "the screenshot", || {
        screenshot.borrow().is_some()
    });
    let image = screenshot.take().unwrap().expect("No screenshot");
    assert_eq!(image.get_pixel(10, 10).0, [0, 255, 0, 255]);
}

/// Read a request up to the end of its headers, and give the first line.
fn read_head(stream: &TcpStream) -> String {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    let _ = reader.read_line(&mut first);
    let mut header = String::new();
    while reader.read_line(&mut header).is_ok_and(|read| read > 2) {
        header.clear();
    }
    first
}

/// A server that takes one request and never answers it. It tells of the request, and of the
/// end of its connection.
fn server_that_never_answers() -> (String, Receiver<()>, Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let (asked, was_asked) = channel();
    let (ended, has_ended) = channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        read_head(&stream);
        let _ = asked.send(());
        let mut bytes = [0; 4096];
        while matches!(stream.read(&mut bytes), Ok(read) if read > 0) {}
        let _ = ended.send(());
    });
    (url, was_asked, has_ended)
}

fn wait_for_signal(servo_test: &ServoTest, signal: &Receiver<()>, what: &str) {
    spin_for(servo_test, what, || signal.try_recv().is_ok());
}

/// Open a page which `page` makes from the address of a server that never answers, and wait for
/// its request. A `keepalive` request has `limit_ms` once its page is gone. Gives the signal of
/// the end of the request's connection.
fn open_on_a_silent_server(
    page: impl FnOnce(&str) -> String,
    limit_ms: u64,
) -> (ServoTest, WebView, Receiver<()>) {
    let (url, was_asked, has_ended) = server_that_never_answers();
    let servo_test = ServoTest::new();
    servo_test.servo().set_preference(
        "network_keepalive_time_after_page_ms",
        PrefValue::UInt(limit_ms),
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(Url::parse(&page(&url)).unwrap())
        .build();
    wait_for_signal(&servo_test, &was_asked, "the request");
    (servo_test, webview, has_ended)
}

fn beacon_page(url: &str) -> String {
    format!("data:text/html,<script>navigator.sendBeacon('{url}')</script>")
}

#[test]
fn test_a_beacon_to_a_silent_server_is_ended_some_time_after_its_tab_is_closed() {
    let (servo_test, webview, has_ended) = open_on_a_silent_server(beacon_page, 500);
    // Longer than the limit, which does not start while the page is there.
    spin_a_while(&servo_test);
    assert!(has_ended.try_recv().is_err(), "ended under an open page");
    drop(webview);
    wait_for_signal(&servo_test, &has_ended, "the end of the beacon");
}

#[test]
fn test_a_beacon_of_a_removed_frame_is_ended() {
    let page = |url: &str| {
        format!(
            "data:text/html,<iframe srcdoc=\"<script>navigator.sendBeacon('{url}')</script>\">\
             </iframe>"
        )
    };
    let (servo_test, webview, has_ended) = open_on_a_silent_server(page, 500);
    let removed = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "document.querySelector('iframe').remove()",
    );
    assert!(removed.is_ok(), "{removed:?}");
    wait_for_signal(&servo_test, &has_ended, "the end of the beacon");
}

#[test]
fn test_a_fetch_without_keepalive_still_ends_with_its_tab() {
    let page =
        |url: &str| format!("data:text/html,<script>fetch('{url}', {{mode: 'no-cors'}})</script>");
    let (servo_test, webview, has_ended) = open_on_a_silent_server(page, 600_000);
    drop(webview);
    wait_for_signal(&servo_test, &has_ended, "the end of the fetch");
}

#[test]
fn test_a_keepalive_fetch_of_a_worker_is_ended_after_its_tab_is_closed() {
    let page = |url: &str| {
        format!(
            "data:text/html,<script>new Worker(`data:text/javascript,\
             fetch('{url}', {{mode: 'no-cors', keepalive: true}})`)</script>"
        )
    };
    let (servo_test, webview, has_ended) = open_on_a_silent_server(page, 500);
    drop(webview);
    wait_for_signal(&servo_test, &has_ended, "the end of the fetch");
}

/// The preflight is answered only when the tab is gone, so the request itself is not out yet
/// when its page ends.
#[test]
fn test_a_keepalive_fetch_arrives_after_its_tab_is_closed() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let (preflight, was_preflighted) = channel();
    let (answer, may_answer) = channel::<()>();
    let (arrived, has_arrived) = channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        assert!(read_head(&stream).starts_with("OPTIONS "));
        let _ = preflight.send(());
        let _ = may_answer.recv();
        let _ = stream.write_all(
            b"HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\n\
              Access-Control-Allow-Headers: x-a\r\nConnection: close\r\n\r\n",
        );
        drop(stream);
        let (stream, _) = listener.accept().unwrap();
        if read_head(&stream).starts_with("GET ") {
            let _ = arrived.send(());
        }
    });

    let servo_test = ServoTest::new();
    let page = format!(
        "data:text/html,<script>fetch('{url}', {{keepalive: true, headers: {{'x-a': '1'}}}})\
         </script>"
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(Url::parse(&page).unwrap())
        .build();
    wait_for_signal(&servo_test, &was_preflighted, "the preflight");
    drop(webview);
    spin_a_while(&servo_test);
    answer.send(()).unwrap();
    wait_for_signal(&servo_test, &has_arrived, "the request");
}

#[derive(Default)]
struct DownloadKeeper(RefCell<Option<net::download::Download>>);

impl WebViewDelegate for DownloadKeeper {
    fn request_download(&self, _: WebView, download: net::download::Download) {
        *self.0.borrow_mut() = Some(download);
    }
}

/// A server of a file without a `Content-Length`: it sends `first`, and sends the rest and
/// closes when told to.
fn server_of_a_held_file() -> (Url, Sender<()>, Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let (go_on, may_go_on) = channel::<()>();
    let (gone, was_stopped) = channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        read_head(&stream);
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Disposition: attachment\r\n\
              Connection: close\r\n\r\nfirst",
        );
        if may_go_on.recv().is_err() {
            // Silent for good: only the browser's close ends this read.
            stream
                .set_read_timeout(Some(Duration::from_secs(30)))
                .unwrap();
            match stream.read(&mut [0]) {
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {},
                _ => {
                    let _ = gone.send(());
                },
            }
            return;
        }
        let _ = stream.write_all(b" rest");
        // A browser that has stopped the transfer closes; one that has not, takes more.
        stream
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let mut byte = [0];
        for _ in 0..20 {
            if matches!(stream.read(&mut byte), Ok(0)) || stream.write_all(b".").is_err() {
                let _ = gone.send(());
                return;
            }
        }
    });
    (url, go_on, was_stopped)
}

fn start_a_download(servo_test: &ServoTest, url: Url) -> (WebView, net::download::Download) {
    let keeper = Rc::new(DownloadKeeper::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(keeper.clone())
        .url(url)
        .build();
    spin_for(servo_test, "the download", || keeper.0.borrow().is_some());
    let download = keeper.0.borrow_mut().take().unwrap();
    // The page has been told that there is nothing to show, and has cancelled its load.
    spin_a_while(servo_test);
    (webview, download)
}

/// The page's cancel, and the end of the page, leave a download alone (#743).
#[test]
fn test_a_download_goes_on_after_its_tab_is_closed() {
    let (url, go_on, _was_stopped) = server_of_a_held_file();
    let servo_test = ServoTest::new();
    let (webview, download) = start_a_download(&servo_test, url);
    drop(webview);
    spin_a_while(&servo_test);
    go_on.send(()).unwrap();

    let file = RefCell::new(Vec::new());
    let end = RefCell::new(None);
    spin_for(&servo_test, "the end of the file", || {
        for event in download.events.try_iter() {
            match event {
                net::download::DownloadEvent::Chunk(chunk) => {
                    file.borrow_mut().extend_from_slice(&chunk)
                },
                other => *end.borrow_mut() = Some(format!("{other:?}")),
            }
        }
        end.borrow().is_some()
    });
    assert_eq!(end.into_inner().as_deref(), Some("Done"));
    assert!(file.into_inner().starts_with(b"first rest"));
}

#[test]
fn test_a_download_that_the_person_stops_is_ended() {
    let (url, go_on, was_stopped) = server_of_a_held_file();
    let servo_test = ServoTest::new();
    let (_webview, download) = start_a_download(&servo_test, url);
    drop(download);
    // The server says nothing more.
    drop(go_on);
    wait_for_signal(&servo_test, &was_stopped, "the end of the transfer");
}

/// A download that the embedder asked for itself ends when it is dropped, also when the server
/// says nothing more (#743).
#[test]
fn test_a_download_that_was_asked_for_again_is_ended_when_dropped() {
    let (url, go_on, was_stopped) = server_of_a_held_file();
    let servo_test = ServoTest::new();
    let file = servo_test
        .servo()
        .network_manager()
        .fetch_download(servo::DownloadFetch {
            url,
            private_session: None,
            referrer: None,
            from_byte: None,
            validator: None,
        })
        .unwrap();
    spin_for(&servo_test, "the start of the file", || {
        file.events
            .try_iter()
            .any(|event| matches!(event, net::download::DownloadEvent::Chunk(_)))
    });
    drop(file);
    drop(go_on);
    wait_for_signal(&servo_test, &was_stopped, "the end of the transfer");
}

/// hyper gives a 205 a body, which a server may never end. Closing the tab ends it (#743).
#[test]
fn test_closing_a_webview_ends_a_frame_load_answered_205() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let (asked, was_asked) = channel();
    let (ended, has_ended) = channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        read_head(&stream);
        let _ =
            stream.write_all(b"HTTP/1.1 205 Reset Content\r\nTransfer-Encoding: chunked\r\n\r\n");
        let _ = asked.send(());
        let mut bytes = [0; 4096];
        while matches!(stream.read(&mut bytes), Ok(read) if read > 0) {}
        let _ = ended.send(());
    });

    let servo_test = ServoTest::new();
    let page = format!("data:text/html,<iframe src='{url}'></iframe>");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(Url::parse(&page).unwrap())
        .build();
    wait_for_signal(&servo_test, &was_asked, "the request of the frame");
    // Time for the 205 to reach the frame.
    spin_a_while(&servo_test);

    drop(webview);
    wait_for_signal(&servo_test, &has_ended, "the end of the frame's connection");
}

/// A frame that still waits for its server has no document. Closing its tab ends the wait, and
/// with it the connection that it holds (#743).
#[test]
fn test_closing_a_webview_ends_the_load_of_a_silent_frame() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let (asked, was_asked) = channel();
    let (ended, has_ended) = channel();
    std::thread::spawn(move || {
        // Read the request and never answer; then wait for the browser to close.
        let (mut stream, _) = listener.accept().unwrap();
        let mut bytes = [0; 4096];
        while matches!(stream.read(&mut bytes), Ok(read) if read > 0) {
            let _ = asked.send(());
        }
        let _ = ended.send(());
    });

    let servo_test = ServoTest::new();
    let page = format!("data:text/html,<iframe src='{url}'></iframe>");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(Url::parse(&page).unwrap())
        .build();
    let deadline = Instant::now() + Duration::from_secs(30);
    servo_test.spin(|| was_asked.try_recv().is_err() && Instant::now() < deadline);
    assert!(Instant::now() < deadline, "the frame was not asked for");

    drop(webview);
    let deadline = Instant::now() + Duration::from_secs(30);
    servo_test.spin(|| has_ended.try_recv().is_err() && Instant::now() < deadline);
    assert!(
        Instant::now() < deadline,
        "the connection of the frame was kept"
    );
}

/// No document of the history is kept, so that going back or forward loads it again.
fn servo_test_without_kept_documents() -> ServoTest {
    servo_test_keeping_documents(0)
}

/// Only the document next to the current entry of the history is kept, on each side.
fn servo_test_keeping_one_document() -> ServoTest {
    servo_test_keeping_documents(1)
}

fn servo_test_keeping_documents(length: i64) -> ServoTest {
    ServoTest::new_with_builder(move |builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_length = length;
        builder.preferences(preferences)
    })
}

/// The bytes that Boa's heaps hold, over all script threads. The engine tests are built with Boa.
fn script_heap_bytes(servo_test: &ServoTest) -> usize {
    let report: Arc<Mutex<Option<MemoryReportResult>>> = Arc::default();
    let report_from_callback = report.clone();
    let callback = GenericCallback::new(move |result| {
        if let Ok(result) = result {
            *report_from_callback.lock().unwrap() = Some(result);
        }
    })
    .expect("Should be able to create a memory report callback");
    servo_test.servo().create_memory_report(callback);

    let waiting = report.clone();
    servo_test.spin(move || waiting.lock().unwrap().is_none());

    let result = report.lock().unwrap().take().unwrap();
    result
        .results
        .iter()
        .flat_map(|process| process.reports.iter())
        .filter(|report| {
            let path: Vec<&str> = report.path.iter().map(String::as_str).collect();
            matches!(path[..], [.., "js", "boa-heap"])
        })
        .map(|report| report.size)
        .sum()
}

/// What a discarded page of a hidden tab held is collected soon, also while the page after it
/// does nothing (issue #2638).
#[test]
fn test_a_discarded_page_of_a_hidden_tab_is_collected() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_kept_pages = 0;
        builder.preferences(preferences)
    });
    let (server, url, _) = page_server();
    let webview = web_view_showing(&servo_test, &url.join("/a").unwrap());
    let empty = script_heap_bytes(&servo_test);
    run_script(
        &servo_test,
        &webview,
        "window.kept = Array.from({length: 200000}, (_, i) => ({i}))",
    );
    let full = script_heap_bytes(&servo_test);

    webview.hide();
    let next = url.join("/b").unwrap();
    webview.load(next.clone());
    wait_for_page(&servo_test, &webview, &next);
    spin_for(&servo_test, "the discarded page's garbage to go", || {
        script_heap_bytes(&servo_test) < empty + (full - empty) / 2
    });
    server.close();
}

/// Spins until `done` while the pointer moves over the page all the time.
fn spin_with_the_pointer_moving(
    servo_test: &ServoTest,
    webview: &WebView,
    what: &str,
    done: impl Fn() -> bool,
) {
    let last = Cell::new(Instant::now());
    spin_for(servo_test, what, || {
        if last.get().elapsed() >= Duration::from_millis(100) {
            last.set(Instant::now());
            webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
                DevicePoint::new(10., 10.).into(),
            )));
        }
        done()
    });
}

/// A page with much in its heap, shown by a tab that keeps no page it has left.
fn large_page_in_a_tab_that_keeps_none() -> (ServoTest, Server, Url, WebView, usize, usize) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_kept_pages = 0;
        builder.preferences(preferences)
    });
    // The server comes second: it would start the network's runtime before the engine does.
    let (server, url, _) = page_server();
    let page = url.join("/a").unwrap();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(page.clone())
        .build();
    wait_for_page(&servo_test, &webview, &page);
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let empty = script_heap_bytes(&servo_test);
    run_script(
        &servo_test,
        &webview,
        "window.kept = Array.from({length: 200000}, (_, i) => ({i}))",
    );
    let full = script_heap_bytes(&servo_test);
    (servo_test, server, url, webview, empty, full)
}

/// The collection stops the pages, so a page on view is left alone until it has been at rest
/// for a long while, or until its tab is hidden (issue #2638).
#[test]
fn test_a_page_on_view_is_not_collected_soon() {
    let (servo_test, server, url, webview, empty, full) = large_page_in_a_tab_that_keeps_none();

    let next = url.join("/b").unwrap();
    webview.load(next.clone());
    wait_for_page(&servo_test, &webview, &next);
    let loaded = Instant::now();
    spin_for(&servo_test, "five seconds", || {
        loaded.elapsed() >= Duration::from_secs(5)
    });
    assert!(script_heap_bytes(&servo_test) > empty + (full - empty) / 2);

    webview.hide();
    spin_for(&servo_test, "the discarded page's garbage to go", || {
        script_heap_bytes(&servo_test) < empty + (full - empty) / 2
    });
    server.close();
}

/// Objects that nothing holds when the script has ended.
fn leave_garbage(servo_test: &ServoTest, webview: &WebView, objects: usize) {
    run_script(
        servo_test,
        webview,
        &format!("void Array.from({{length: {objects}}}, (_, i) => ({{i}}))"),
    );
}

/// A page that only lies there leaves garbage too. A hidden tab is collected once it has been
/// hidden a while, and again only when its heap has grown by much since (issue #2638).
#[test]
fn test_a_hidden_tab_is_collected_again_only_when_its_heap_has_grown() {
    const GROWTH: usize = 16 * 1024 * 1024;

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.js_mem_gc_hidden_delay_ms = 500;
        builder.preferences(preferences)
    });
    let (server, url, _) = page_server();
    let page = url.join("/a").unwrap();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(page.clone())
        .build();
    wait_for_page(&servo_test, &webview, &page);
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let empty = script_heap_bytes(&servo_test);

    // On view it is left alone.
    leave_garbage(&servo_test, &webview, 200_000);
    spin_a_while(&servo_test);
    let large = script_heap_bytes(&servo_test) - empty;
    assert!(large > GROWTH, "the garbage is only {large} bytes");

    webview.hide();
    spin_for(&servo_test, "the hidden tab to be collected", || {
        script_heap_bytes(&servo_test) < empty + large / 2
    });
    let collected = script_heap_bytes(&servo_test);

    // A little more is not worth a collection.
    leave_garbage(&servo_test, &webview, 20_000);
    spin_a_while(&servo_test);
    let little = script_heap_bytes(&servo_test).saturating_sub(collected);
    assert!(
        (1024 * 1024..GROWTH).contains(&little),
        "{little} bytes are left of the little garbage"
    );

    leave_garbage(&servo_test, &webview, 200_000);
    spin_for(&servo_test, "the grown heap to be collected", || {
        script_heap_bytes(&servo_test) < collected + large / 2
    });
    server.close();
}

/// A collection stops the thread, which a hidden page that makes sound would let hear
/// (issue #2638).
#[test]
fn test_a_hidden_tab_that_makes_sound_is_not_collected() {
    const GROWTH: usize = 16 * 1024 * 1024;

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.js_mem_gc_hidden_delay_ms = 500;
        builder.preferences(preferences)
    });
    let (server, url, _) = page_server();
    let page = url.join("/a").unwrap();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(page.clone())
        .build();
    wait_for_page(&servo_test, &webview, &page);
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let empty = script_heap_bytes(&servo_test);

    run_script(
        &servo_test,
        &webview,
        "window.sound = new AudioContext(); 0",
    );
    spin_for(&servo_test, "the audio context to run", || {
        evaluate_javascript(&servo_test, webview.clone(), "window.sound.state") ==
            Ok(JSValue::String("running".into()))
    });
    leave_garbage(&servo_test, &webview, 200_000);
    let large = script_heap_bytes(&servo_test) - empty;
    assert!(large > GROWTH, "the garbage is only {large} bytes");

    webview.hide();
    spin_a_while(&servo_test);
    assert!(script_heap_bytes(&servo_test) > empty + large / 2);

    run_script(&servo_test, &webview, "window.sound.suspend(); 0");
    spin_for(&servo_test, "the silent tab to be collected", || {
        script_heap_bytes(&servo_test) < empty + large / 2
    });
    server.close();
}

/// A script thread that holds nothing but kept pages shows nothing, also in a tab on view
/// (issue #2638).
#[test]
fn test_a_thread_of_kept_pages_only_is_collected() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_kept_pages = 1;
        builder.preferences(preferences)
    });
    let (server, url, _) = page_server();
    // The same server under another name is another site, with a script thread of its own.
    let mut other_site = url.join("/other").unwrap();
    other_site.set_host(Some("127.0.0.1")).unwrap();

    let webview = web_view_showing(&servo_test, &url.join("/a").unwrap());
    let empty = script_heap_bytes(&servo_test);
    run_script(
        &servo_test,
        &webview,
        "window.kept = Array.from({length: 200000}, (_, i) => ({i}))",
    );
    let full = script_heap_bytes(&servo_test);

    // /a is kept, and then discarded when /b is left for the other site and takes its place.
    for next in [url.join("/b").unwrap(), other_site] {
        webview.load(next.clone());
        wait_for_page(&servo_test, &webview, &next);
    }
    spin_for(&servo_test, "the discarded page's garbage to go", || {
        script_heap_bytes(&servo_test) < empty + (full - empty) / 2
    });
    server.close();
}

/// Leaves the large page and nine after it while the pointer moves.
fn leave_ten_pages_with_the_pointer_moving(servo_test: &ServoTest, webview: &WebView, url: &Url) {
    for n in 0..10 {
        let next = url.join(&format!("/{n}")).unwrap();
        webview.load(next.clone());
        spin_with_the_pointer_moving(servo_test, webview, next.as_str(), || {
            webview.url().as_ref() == Some(&next) && webview.load_status() == LoadStatus::Complete
        });
    }
}

/// Also with so many pages waiting that they are collected under a page in use, the collection
/// waits for a moment without input, not to begin in the middle of a scroll (issue #2638).
#[test]
fn test_many_discarded_pages_wait_for_a_pause_in_the_input() {
    let (servo_test, server, url, webview, empty, full) = large_page_in_a_tab_that_keeps_none();

    leave_ten_pages_with_the_pointer_moving(&servo_test, &webview, &url);
    let left = Instant::now();
    spin_with_the_pointer_moving(&servo_test, &webview, "three seconds", || {
        left.elapsed() >= Duration::from_secs(3)
    });
    assert!(script_heap_bytes(&servo_test) > empty + (full - empty) / 2);

    spin_for(&servo_test, "the discarded page's garbage to go", || {
        script_heap_bytes(&servo_test) < empty + (full - empty) / 2
    });
    server.close();
}

/// Input without an end does not keep the discarded pages for ever (issue #2638).
#[test]
fn test_many_discarded_pages_are_collected_while_a_page_is_in_use() {
    let (servo_test, server, url, webview, empty, full) = large_page_in_a_tab_that_keeps_none();

    leave_ten_pages_with_the_pointer_moving(&servo_test, &webview, &url);
    spin_with_the_pointer_moving(&servo_test, &webview, "the garbage to go", || {
        script_heap_bytes(&servo_test) < empty + (full - empty) / 2
    });
    server.close();
}

fn servo_test_with_entries(entries: i64) -> ServoTest {
    ServoTest::new_with_builder(move |builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.session_history_max_entries = entries;
        builder.preferences(preferences)
    })
}

/// Beyond the bound the oldest entry is forgotten, and its document is closed (issue #2638).
#[test]
fn test_the_oldest_entry_is_forgotten_with_its_document() {
    let servo_test = servo_test_with_entries(3);
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(slow.url("/a"))
        .build();
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer("/a", "<!DOCTYPE html><script>fetch('/held')</script>");
    slow.wait_for_requests(&servo_test, "/held", 1);

    for path in ["/b", "/c", "/d"] {
        let page = url.join(path).unwrap();
        webview.load(page.clone());
        wait_for_page(&servo_test, &webview, &page);
    }
    slow.wait_for_close(&servo_test, "/held");
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/d".into(), 3.0)
    );

    for path in ["/c", "/b"] {
        webview.go_back(1);
        wait_for_page(&servo_test, &webview, &url.join(path).unwrap());
    }
    assert!(!webview.can_go_back());
    server.close();
}

/// A page's own entries count too: 50 are held unless the preference says otherwise.
#[test]
fn test_a_page_that_pushes_states_keeps_fifty_entries() {
    let servo_test = ServoTest::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let webview = web_view_showing(&servo_test, &first);
    run_script(
        &servo_test,
        &webview,
        "for (let i = 1; i <= 60; i++) history.pushState(i, '', '/s' + i)",
    );
    spin_for(&servo_test, "the last state", || {
        webview.url().is_some_and(|url| url.path() == "/s60")
    });
    spin_a_while(&servo_test);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/s60".into(), 50.0)
    );

    // The oldest entry that is left is that of the eleventh state.
    webview.go_back(49);
    spin_for(&servo_test, "the oldest entry", || {
        webview.url().is_some_and(|url| url.path() == "/s11")
    });
    assert!(!webview.can_go_back());
    server.close();
}

fn web_view_showing(servo_test: &ServoTest, url: &Url) -> WebView {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(url.clone())
        .build();
    wait_for_page(servo_test, &webview, url);
    webview
}

fn run_script(servo_test: &ServoTest, webview: &WebView, script: &str) {
    let _ = evaluate_javascript(servo_test, webview.clone(), script);
}

/// Ask for `url` again and again, as a page that wants to keep the person does.
fn ask_in_a_loop(servo_test: &ServoTest, webview: &WebView, slow: &HeldServer) {
    let script = format!(
        "setInterval(() => {{ location.href = '{}' }}, 100)",
        slow.url("/loop")
    );
    run_script(servo_test, webview, &script);
    // Asked for more than once: each load replaces the page's own one before.
    slow.wait_for_requests(servo_test, "/loop", 3);
}

/// A second link takes the place of the first one, whose server does not answer.
#[test]
fn test_a_page_replaces_its_own_pending_page() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let second = url.join("/d").unwrap();
    let webview = web_view_showing(&servo_test, &first);
    let script = format!(
        "document.body.innerHTML = '<a id=one href=\"{}\">one</a><a id=two href=\"{second}\">two</a>';\
         document.getElementById('one').click()",
        slow.url("/b")
    );
    run_script(&servo_test, &webview, &script);
    slow.wait_for_requests(&servo_test, "/b", 1);
    run_script(
        &servo_test,
        &webview,
        "document.getElementById('two').click()",
    );
    wait_for_page(&servo_test, &webview, &second);

    slow.answer("/b", "<!DOCTYPE html><img src='/from-b'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-b"), 0);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/d".into(), 2.0)
    );
    server.close();
}

#[test]
fn test_reload_ends_a_pending_page() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, requests) = page_server();
    let first = url.join("/a").unwrap();
    let webview = web_view_showing(&servo_test, &first);
    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);

    webview.reload();
    spin_for(&servo_test, "the reload", || {
        requests
            .lock()
            .unwrap()
            .iter()
            .filter(|path| *path == "/a")
            .count() ==
            2
    });
    wait_for_page(&servo_test, &webview, &first);
    slow.answer("/b", "<!DOCTYPE html><img src='/from-b'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-b"), 0);
    assert_eq!(webview.load_status(), LoadStatus::Complete);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/a".into(), 1.0)
    );
    server.close();
}

/// Back and Forward end a pending page: it does not come, and the history is as it was.
#[test]
fn test_back_and_forward_end_a_pending_page() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let second = url.join("/c").unwrap();
    let webview = web_view_showing(&servo_test, &first);
    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);

    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);
    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &first);
    slow.answer("/b", "<!DOCTYPE html><img src='/from-b'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-b"), 0);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/a".into(), 2.0)
    );
    assert!(webview.can_go_forward());

    webview.load(slow.url("/e"));
    slow.wait_for_requests(&servo_test, "/e", 1);
    webview.go_forward(1);
    wait_for_page(&servo_test, &webview, &second);
    slow.answer("/e", "<!DOCTYPE html><img src='/from-e'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-e"), 0);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/c".into(), 2.0)
    );
    assert!(!webview.can_go_forward());
    server.close();
}

/// Notes the traversals that are reported as complete.
#[derive(Default)]
struct Traversals(RefCell<Vec<TraversalId>>);

impl WebViewDelegate for Traversals {
    fn notify_traversal_complete(&self, _webview: WebView, traversal_id: TraversalId) {
        self.0.borrow_mut().push(traversal_id);
    }
}

/// Forward, while going back still waits for its page: the page that is shown stays, and was
/// never left. What the page asked of the history meanwhile does not get in the way.
#[test]
fn test_forward_ends_a_pending_traversal() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let second = url.join("/c").unwrap();
    let delegate = Rc::new(Traversals::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(slow.url("/a"))
        .build();
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);
    run_script(
        &servo_test,
        &webview,
        "window.onpagehide = () => window.left = true",
    );

    let back = webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a", 2);
    run_script(&servo_test, &webview, "history.forward()");
    let forward = webview.go_forward(1);
    spin_for(&servo_test, "both traversals", || {
        let completed = delegate.0.borrow();
        completed.contains(&back) && completed.contains(&forward)
    });
    wait_for_page(&servo_test, &webview, &second);

    slow.answer("/a", "<!DOCTYPE html><img src='/from-a'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-a"), 0);
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), "String(window.left)"),
        Ok(JSValue::String("undefined".into()))
    );
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/c".into(), 2.0)
    );
    assert!(webview.can_go_back());
    assert!(!webview.can_go_forward());
    server.close();
}

#[test]
fn test_back_twice_does_not_wait_for_the_page_between() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let webview = web_view_showing(&servo_test, &url.join("/a").unwrap());
    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);
    slow.answer("/b", "<!DOCTYPE html><title>b</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/b"));
    let third = url.join("/c").unwrap();
    webview.load(third.clone());
    wait_for_page(&servo_test, &webview, &third);

    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/b", 2);
    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &url.join("/a").unwrap());
    slow.answer("/b", "<!DOCTYPE html><img src='/from-b'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-b"), 0);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/a".into(), 3.0)
    );
    assert!(!webview.can_go_back());
    server.close();
}

/// Reload, while going back still waits for its page: the page that is shown is loaded again,
/// and the history is back on its entry.
#[test]
fn test_reload_ends_a_pending_traversal() {
    reload_after_going_back(false);
}

/// The same, when a typed address that does not answer has replaced going back.
#[test]
fn test_reload_ends_a_typed_page_that_replaced_a_traversal() {
    reload_after_going_back(true);
}

fn reload_after_going_back(typed_meanwhile: bool) {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, requests) = page_server();
    let second = url.join("/c").unwrap();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(slow.url("/a"))
        .build();
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);

    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a", 2);
    if typed_meanwhile {
        webview.load(slow.url("/d"));
        slow.wait_for_requests(&servo_test, "/d", 1);
    }
    webview.reload();
    spin_for(&servo_test, "the reload", || {
        requests
            .lock()
            .unwrap()
            .iter()
            .filter(|path| *path == "/c")
            .count() ==
            2
    });
    wait_for_page(&servo_test, &webview, &second);
    slow.answer("/a", "<!DOCTYPE html><img src='/from-a'>");
    slow.answer("/d", "<!DOCTYPE html><img src='/from-a'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-a"), 0);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/c".into(), 2.0)
    );
    assert!(webview.can_go_back());
    assert!(!webview.can_go_forward());
    server.close();
}

/// Going back to an entry that is still to be loaded, then typing: the history is back on the
/// page that is shown, so there is nothing to go forward to, and the typed page still comes.
#[test]
fn test_forward_after_a_typed_load_replaced_a_traversal() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let second = url.join("/c").unwrap();
    let delegate = Rc::new(Traversals::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(slow.url("/a"))
        .build();
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);

    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a", 2);
    webview.load(slow.url("/d"));
    slow.wait_for_requests(&servo_test, "/d", 1);
    webview.go_forward(1);
    spin_a_while(&servo_test);
    slow.answer("/d", "<!DOCTYPE html><title>d</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/d"));
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/d".into(), 3.0)
    );
    assert!(!webview.can_go_forward());

    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &second);
    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a", 3);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    assert!(!webview.can_go_back());
    server.close();
}

/// Where frame `index` of the page is, and whether it has loaded.
fn frame_state(index: usize) -> String {
    format!(
        "(() => {{ const frame = document.querySelectorAll('iframe')[{index}].contentWindow; \
         return frame.location.pathname + ' ' + frame.document.readyState }})()"
    )
}

fn wait_for_frame(servo_test: &ServoTest, webview: &WebView, index: usize, path: &str) {
    let script = frame_state(index);
    let wanted = Ok(JSValue::String(format!("{path} complete")));
    let start = Instant::now();
    while evaluate_javascript(servo_test, webview.clone(), script.as_str()) != wanted {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "gave up waiting for frame {index} to show {path}"
        );
    }
}

fn answer_page(servo_test: &ServoTest, slow: &HeldServer, path: &str, request: usize) {
    slow.wait_for_requests(servo_test, path, request);
    slow.answer(path, "<!DOCTYPE html><title>frame</title>");
}

fn navigate_frame(
    servo_test: &ServoTest,
    webview: &WebView,
    slow: &HeldServer,
    index: usize,
    path: &str,
) {
    let script = format!("document.querySelectorAll('iframe')[{index}].src = '{path}'");
    run_script(servo_test, webview, &script);
    answer_page(servo_test, slow, path, 1);
    wait_for_frame(servo_test, webview, index, path);
    // The constellation hears a moment later that the load is complete.
    spin_a_while(servo_test);
}

/// A tab with three frames. The first two go on, and then back so far that both first pages are
/// being loaded again, which the server does not answer yet.
fn two_frames_being_loaded_again(servo_test: &ServoTest, slow: &HeldServer) -> WebView {
    let top = slow.url("/top");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(top.clone())
        .build();
    slow.wait_for_requests(servo_test, "/top", 1);
    slow.answer(
        "/top",
        "<!DOCTYPE html><iframe src=/a1></iframe><iframe src=/b1></iframe>\
         <iframe src=/x></iframe>",
    );
    for path in ["/a1", "/b1", "/x"] {
        answer_page(servo_test, slow, path, 1);
    }
    wait_for_page(servo_test, &webview, &top);
    navigate_frame(servo_test, &webview, slow, 0, "/a2");
    navigate_frame(servo_test, &webview, slow, 1, "/b2");
    navigate_frame(servo_test, &webview, slow, 0, "/a3");

    webview.go_back(3);
    slow.wait_for_requests(servo_test, "/a1", 2);
    slow.wait_for_requests(servo_test, "/b1", 2);
    webview
}

/// A new address for one of two frames that history is loading again ends the loads of both, and
/// follows the pages that are shown.
#[test]
fn test_a_new_frame_address_ends_a_traversal_of_two_frames() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let webview = two_frames_being_loaded_again(&servo_test, &slow);

    navigate_frame(&servo_test, &webview, &slow, 0, "/c");
    slow.answer("/a1", "<!DOCTYPE html><img src='/from-history'>");
    slow.answer("/b1", "<!DOCTYPE html><img src='/from-history'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-history"), 0);
    wait_for_frame(&servo_test, &webview, 1, "/b2");
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/top".into(), 5.0)
    );

    webview.go_back(1);
    answer_page(&servo_test, &slow, "/a3", 2);
    wait_for_frame(&servo_test, &webview, 0, "/a3");
    webview.go_back(1);
    answer_page(&servo_test, &slow, "/a2", 2);
    wait_for_frame(&servo_test, &webview, 0, "/a2");
    wait_for_frame(&servo_test, &webview, 1, "/b2");
}

/// A third frame gets a new address while history loads the two others again: what they show is
/// not closed until the pages from history take its place.
#[test]
fn test_a_new_address_elsewhere_leaves_the_frames_being_loaded_again_open() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let webview = two_frames_being_loaded_again(&servo_test, &slow);

    navigate_frame(&servo_test, &webview, &slow, 2, "/y");
    wait_for_frame(&servo_test, &webview, 0, "/a3");
    wait_for_frame(&servo_test, &webview, 1, "/b2");
    assert!(has_document(&servo_test, &slow.url("/b2")));

    slow.answer("/a1", "<!DOCTYPE html><title>a1</title>");
    slow.answer("/b1", "<!DOCTYPE html><title>b1</title>");
    wait_for_frame(&servo_test, &webview, 0, "/a1");
    wait_for_frame(&servo_test, &webview, 1, "/b1");
    // Closing is asynchronous.
    let start = Instant::now();
    while has_document(&servo_test, &slow.url("/a3")) || has_document(&servo_test, &slow.url("/b2"))
    {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "a page that no entry of the history holds was not closed"
        );
    }
}

/// Frame A has arrived from history when frame B, which is still loading, gets a new address:
/// one place in the history covers both, so A goes back to the page it showed before.
#[test]
fn test_a_new_frame_address_takes_back_a_frame_that_has_arrived_from_history() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let webview = two_frames_being_loaded_again(&servo_test, &slow);
    slow.answer("/a1", "<!DOCTYPE html><title>a1</title>");
    wait_for_frame(&servo_test, &webview, 0, "/a1");
    // The constellation hears a moment later that the load is complete.
    spin_a_while(&servo_test);

    navigate_frame(&servo_test, &webview, &slow, 1, "/c");
    // The page that A left is not kept, so it is loaded again.
    answer_page(&servo_test, &slow, "/a3", 2);
    wait_for_frame(&servo_test, &webview, 0, "/a3");
    wait_for_frame(&servo_test, &webview, 1, "/c");
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/top".into(), 5.0)
    );

    webview.go_back(1);
    answer_page(&servo_test, &slow, "/b2", 2);
    wait_for_frame(&servo_test, &webview, 1, "/b2");
    wait_for_frame(&servo_test, &webview, 0, "/a3");
}

/// A tab that shows `/p` and then `/top`, with one frame on `/a1`.
fn page_with_a_frame_after_another_page(servo_test: &ServoTest, slow: &HeldServer) -> WebView {
    let first = slow.url("/p");
    let top = slow.url("/top");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(first.clone())
        .build();
    answer_page(servo_test, slow, "/p", 1);
    wait_for_page(servo_test, &webview, &first);
    webview.load(top.clone());
    slow.wait_for_requests(servo_test, "/top", 1);
    slow.answer("/top", "<!DOCTYPE html><iframe src=/a1></iframe>");
    answer_page(servo_test, slow, "/a1", 1);
    wait_for_page(servo_test, &webview, &top);
    webview
}

/// `/top` with a frame that went from `/a1` to `/a2`, after `/o` and `/p`. All pages are kept.
fn frame_that_moved_after_two_pages(
    servo_test: &ServoTest,
    slow: &HeldServer,
    delegate: Rc<Traversals>,
) -> WebView {
    let first = slow.url("/o");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate)
        .url(first.clone())
        .build();
    answer_page(servo_test, slow, "/o", 1);
    wait_for_page(servo_test, &webview, &first);
    webview.load(slow.url("/p"));
    answer_page(servo_test, slow, "/p", 1);
    wait_for_page(servo_test, &webview, &slow.url("/p"));
    webview.load(slow.url("/top"));
    slow.wait_for_requests(servo_test, "/top", 1);
    slow.answer("/top", "<!DOCTYPE html><iframe src=/a1></iframe>");
    answer_page(servo_test, slow, "/a1", 1);
    wait_for_page(servo_test, &webview, &slow.url("/top"));
    navigate_frame(servo_test, &webview, slow, 0, "/a2");
    webview
}

fn wait_for_traversal(servo_test: &ServoTest, delegate: &Traversals, id: &TraversalId) {
    spin_for(servo_test, "a traversal to be reported", || {
        delegate.0.borrow().contains(id)
    });
}

/// Back is not held up by a frame that does not answer: the second one leaves the page.
#[test]
fn test_back_twice_does_not_wait_for_a_frame() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let delegate = Rc::new(Traversals::default());
    let webview = frame_that_moved_after_two_pages(&servo_test, &slow, delegate.clone());

    let first = webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a1", 2);
    let second = webview.go_back(1);
    wait_for_page(&servo_test, &webview, &slow.url("/p"));
    wait_for_traversal(&servo_test, &delegate, &first);
    wait_for_traversal(&servo_test, &delegate, &second);
    let third = webview.go_back(1);
    wait_for_page(&servo_test, &webview, &slow.url("/o"));
    wait_for_traversal(&servo_test, &delegate, &third);
}

/// A page that is left by going back over its frame's entries is not waited for, and what was
/// being loaded into its frame does not take the place of the document of a later entry.
#[test]
fn test_back_past_a_page_does_not_wait_for_its_frame() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let delegate = Rc::new(Traversals::default());
    let webview = frame_that_moved_after_two_pages(&servo_test, &slow, delegate.clone());

    let back = webview.go_back(2);
    wait_for_page(&servo_test, &webview, &slow.url("/p"));
    slow.wait_for_requests(&servo_test, "/a1", 2);
    wait_for_traversal(&servo_test, &delegate, &back);

    let forward = webview.go_forward(2);
    wait_for_page(&servo_test, &webview, &slow.url("/top"));
    wait_for_traversal(&servo_test, &delegate, &forward);
    slow.answer("/a1", "<!DOCTYPE html><img src='/from-history'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-history"), 0);
    wait_for_frame(&servo_test, &webview, 0, "/a2");
}

/// Stop is about the page that is shown: what history loads into a frame of a page that was
/// left still arrives, so that the frame is on its entry when the person comes back.
#[test]
fn test_stop_leaves_the_frame_of_a_page_that_is_not_shown_loading() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let delegate = Rc::new(Traversals::default());
    let webview = frame_that_moved_after_two_pages(&servo_test, &slow, delegate.clone());

    let back = webview.go_back(2);
    wait_for_page(&servo_test, &webview, &slow.url("/p"));
    slow.wait_for_requests(&servo_test, "/a1", 2);
    wait_for_traversal(&servo_test, &delegate, &back);

    webview.stop();
    spin_a_while(&servo_test);
    slow.answer("/a1", "<!DOCTYPE html><title>a1</title>");
    spin_a_while(&servo_test);

    // One step, to the entry where the frame is on `/a1`.
    let forward = webview.go_forward(1);
    wait_for_page(&servo_test, &webview, &slow.url("/top"));
    wait_for_traversal(&servo_test, &delegate, &forward);
    wait_for_frame(&servo_test, &webview, 0, "/a1");
}

/// Forward, while going back waits for a frame: the frame stays as it is. What the page asked
/// of the history meanwhile does not get in the way.
#[test]
fn test_forward_ends_a_pending_traversal_of_a_frame() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let delegate = Rc::new(Traversals::default());
    let webview = frame_that_moved_after_two_pages(&servo_test, &slow, delegate.clone());

    let back = webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a1", 2);
    run_script(&servo_test, &webview, "history.back()");
    let forward = webview.go_forward(1);
    wait_for_traversal(&servo_test, &delegate, &back);
    wait_for_traversal(&servo_test, &delegate, &forward);
    slow.answer("/a1", "<!DOCTYPE html><img src='/from-history'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-history"), 0);
    wait_for_frame(&servo_test, &webview, 0, "/a2");
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/top".into(), 4.0)
    );
    assert!(!webview.can_go_forward());
}

/// Back twice, for two frames, while the first does not answer: both traversals are reported.
#[test]
fn test_back_twice_over_two_frames_reports_both_traversals() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let delegate = Rc::new(Traversals::default());
    let top = slow.url("/top");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(top.clone())
        .build();
    slow.wait_for_requests(&servo_test, "/top", 1);
    slow.answer(
        "/top",
        "<!DOCTYPE html><iframe src=/a1></iframe><iframe src=/b1></iframe>",
    );
    answer_page(&servo_test, &slow, "/a1", 1);
    answer_page(&servo_test, &slow, "/b1", 1);
    wait_for_page(&servo_test, &webview, &top);
    navigate_frame(&servo_test, &webview, &slow, 1, "/b2");
    navigate_frame(&servo_test, &webview, &slow, 0, "/a2");

    let first = webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a1", 2);
    let second = webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/b1", 2);
    wait_for_traversal(&servo_test, &delegate, &first);
    // The load of `/a1` that the second one goes on with is the last that was asked for.
    spin_a_while(&servo_test);
    slow.answer("/a1", "<!DOCTYPE html><title>a1</title>");
    slow.answer("/b1", "<!DOCTYPE html><title>b1</title>");
    wait_for_traversal(&servo_test, &delegate, &second);
    wait_for_frame(&servo_test, &webview, 0, "/a1");
    wait_for_frame(&servo_test, &webview, 1, "/b1");
}

/// A sandboxed frame that history loads again is sandboxed as before: it has no origin.
#[test]
fn test_back_in_a_sandboxed_frame_keeps_its_sandbox() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let top = slow.url("/top");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(top.clone())
        .build();
    slow.wait_for_requests(&servo_test, "/top", 1);
    slow.answer(
        "/top",
        "<!DOCTYPE html><script>var said = []; onmessage = e => said.push(e.data)</script>\
         <iframe sandbox=allow-scripts src=/a1></iframe>",
    );
    let says = |path: &str, request: usize| {
        slow.wait_for_requests(&servo_test, path, request);
        slow.answer(
            path,
            "<!DOCTYPE html><script>\
             parent.postMessage(location.pathname + ' ' + self.origin, '*')</script>",
        );
    };
    let wait_for_said = |wanted: &str| {
        let wanted = Ok(JSValue::String(wanted.into()));
        let start = Instant::now();
        loop {
            let said = evaluate_javascript(&servo_test, webview.clone(), "said.join()");
            if said == wanted {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(15), "said {said:?}");
        }
    };
    says("/a1", 1);
    wait_for_page(&servo_test, &webview, &top);
    wait_for_said("/a1 null");
    run_script(
        &servo_test,
        &webview,
        "document.querySelector('iframe').src = '/a2'",
    );
    says("/a2", 1);
    wait_for_said("/a1 null,/a2 null");
    // The constellation hears a moment later that the load is complete.
    spin_a_while(&servo_test);

    webview.go_back(1);
    says("/a1", 2);
    wait_for_said("/a1 null,/a2 null,/a1 null");
}

/// A page cannot cancel the person's way back by giving one of its frames a new address.
#[test]
fn test_a_new_frame_address_does_not_end_a_traversal_of_the_tab() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let webview = page_with_a_frame_after_another_page(&servo_test, &slow);
    navigate_frame(&servo_test, &webview, &slow, 0, "/a2");

    webview.go_back(2);
    slow.wait_for_requests(&servo_test, "/p", 2);
    slow.wait_for_requests(&servo_test, "/a1", 2);
    run_script(
        &servo_test,
        &webview,
        "document.querySelector('iframe').src = '/c'",
    );
    slow.wait_for_requests(&servo_test, "/c", 1);
    spin_a_while(&servo_test);
    slow.answer("/p", "<!DOCTYPE html><title>p</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/p"));
}

/// The new page of a frame comes while the tab's page from history does not: the page that the
/// frame showed until then is in the past of the history, and Back loads it again.
#[test]
fn test_a_frame_address_that_comes_before_the_tab_keeps_the_entry_it_replaces() {
    let servo_test = servo_test_keeping_one_document();
    let slow = HeldServer::new();
    let webview = page_with_a_frame_after_another_page(&servo_test, &slow);
    navigate_frame(&servo_test, &webview, &slow, 0, "/a2");
    navigate_frame(&servo_test, &webview, &slow, 0, "/a3");

    webview.go_back(3);
    slow.wait_for_requests(&servo_test, "/p", 2);
    slow.wait_for_requests(&servo_test, "/a1", 2);
    navigate_frame(&servo_test, &webview, &slow, 0, "/c");

    // A typed address ends the way back, so that Back leads from the page that is shown.
    webview.load(slow.url("/typed"));
    slow.wait_for_requests(&servo_test, "/typed", 1);
    webview.go_back(1);
    // A document that a frame has left is closed, so it is asked for again.
    answer_page(&servo_test, &slow, "/a3", 2);
    wait_for_frame(&servo_test, &webview, 0, "/a3");
}

/// The page removes a frame whose entry lies on the way back: that way is one entry shorter,
/// and a new address for the other frame still finds it.
#[test]
fn test_a_new_frame_address_after_a_frame_of_the_way_back_is_removed() {
    let servo_test = servo_test_keeping_one_document();
    let slow = HeldServer::new();
    let webview = two_frames_being_loaded_again(&servo_test, &slow);
    run_script(
        &servo_test,
        &webview,
        "document.querySelectorAll('iframe')[1].remove()",
    );
    spin_a_while(&servo_test);

    navigate_frame(&servo_test, &webview, &slow, 0, "/c");
    // a1, a2, a3 and c.
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/top".into(), 4.0)
    );
    webview.go_back(1);
    answer_page(&servo_test, &slow, "/a3", 2);
    wait_for_frame(&servo_test, &webview, 0, "/a3");
}

/// The page pushes an entry while Forward waits for the page of a frame: the history is then on
/// that entry, and a new address for the frame does not move it back.
#[test]
fn test_a_new_frame_address_keeps_an_entry_pushed_while_forward_is_pending() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let top = slow.url("/top");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(top.clone())
        .build();
    slow.wait_for_requests(&servo_test, "/top", 1);
    slow.answer("/top", "<!DOCTYPE html><iframe src=/a1></iframe>");
    answer_page(&servo_test, &slow, "/a1", 1);
    wait_for_page(&servo_test, &webview, &top);
    navigate_frame(&servo_test, &webview, &slow, 0, "/a2");

    webview.go_back(1);
    answer_page(&servo_test, &slow, "/a1", 2);
    wait_for_frame(&servo_test, &webview, 0, "/a1");
    webview.go_forward(1);
    slow.wait_for_requests(&servo_test, "/a2", 2);
    run_script(&servo_test, &webview, "history.pushState(1, '', '/pushed')");
    spin_a_while(&servo_test);

    navigate_frame(&servo_test, &webview, &slow, 0, "/c");
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/pushed".into(), 4.0)
    );
}

/// The path and fragment of the address shown.
fn address_shown(webview: &WebView) -> String {
    webview
        .url()
        .map_or_else(String::new, |url| url[url::Position::BeforePath..].into())
}

/// Go one entry back or forward, and answer the server until `address` is shown.
fn traverse_to(
    servo_test: &ServoTest,
    webview: &WebView,
    slow: &HeldServer,
    forward: bool,
    address: &str,
) {
    if forward {
        webview.go_forward(1);
    } else {
        webview.go_back(1);
    }
    let path = address.split('#').next().unwrap();
    spin_for(servo_test, address, || {
        slow.answer(path, "<!DOCTYPE html><title>page</title>");
        address_shown(webview) == address && webview.load_status() == LoadStatus::Complete
    });
}

/// A tab on `/c`, after `/a` and `/m`, where Back over two entries waits for `/a`, and the page
/// that is shown has run `scripts` meanwhile, each of which adds an entry.
fn entries_added_while_back_is_pending(
    servo_test: &ServoTest,
    slow: &HeldServer,
    scripts: [&str; 2],
) -> WebView {
    let first = slow.url("/a");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(first.clone())
        .build();
    answer_page(servo_test, slow, "/a", 1);
    wait_for_page(servo_test, &webview, &first);
    for path in ["/m", "/c"] {
        webview.load(slow.url(path));
        answer_page(servo_test, slow, path, 1);
        wait_for_page(servo_test, &webview, &slow.url(path));
    }

    webview.go_back(2);
    slow.wait_for_requests(servo_test, "/a", 2);
    for script in scripts {
        run_script(servo_test, &webview, script);
        spin_a_while(servo_test);
    }
    webview
}

/// Entries that the shown page adds while Back waits for an earlier page follow that page's own,
/// and the person still arrives where Back goes.
fn back_arrives_after_entries_were_added(scripts: [&str; 2], added: [&str; 2]) {
    let servo_test = servo_test_keeping_one_document();
    let slow = HeldServer::new();
    let webview = entries_added_while_back_is_pending(&servo_test, &slow, scripts);

    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/a".into(), 5.0)
    );
    assert!(!webview.can_go_back());

    for address in ["/m", "/c", added[0], added[1]] {
        traverse_to(&servo_test, &webview, &slow, true, address);
    }
    assert!(!webview.can_go_forward());
    for address in [added[0], "/c", "/m"] {
        traverse_to(&servo_test, &webview, &slow, false, address);
    }
}

#[test]
fn test_states_pushed_while_back_is_pending_keep_the_entries_ahead() {
    back_arrives_after_entries_were_added(
        [
            "history.pushState(1, '', '/pushed')",
            "history.pushState(2, '', '/again')",
        ],
        ["/pushed", "/again"],
    );
}

#[test]
fn test_fragments_followed_while_back_is_pending_keep_the_entries_ahead() {
    back_arrives_after_entries_were_added(
        ["location.hash = 'one'", "location.hash = 'two'"],
        ["/c#one", "/c#two"],
    );
}

/// A Reload ends the way back: the history is then on the last entry that the page added.
#[test]
fn test_reload_after_states_pushed_while_back_is_pending() {
    let servo_test = servo_test_keeping_one_document();
    let slow = HeldServer::new();
    let webview = entries_added_while_back_is_pending(
        &servo_test,
        &slow,
        [
            "history.pushState(1, '', '/pushed')",
            "history.pushState(2, '', '/again')",
        ],
    );

    webview.reload();
    spin_for(&servo_test, "the reload", || {
        slow.answer("/again", "<!DOCTYPE html><title>again</title>");
        webview.page_title().as_deref() == Some("again") &&
            webview.load_status() == LoadStatus::Complete
    });
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/again".into(), 5.0)
    );
    assert!(!webview.can_go_forward());
}

/// A page that adds an entry whenever it hears of the history is not put back, and so not
/// heard again, while Back waits.
fn entries_do_not_multiply_while_back_is_pending(scripts: [&str; 2], length: f64) {
    let servo_test = servo_test_keeping_one_document();
    let slow = HeldServer::new();
    let webview = entries_added_while_back_is_pending(&servo_test, &slow, scripts);

    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), "history.length"),
        Ok(JSValue::Number(length))
    );
}

#[test]
fn test_a_page_that_pushes_on_popstate_adds_one_entry_while_back_is_pending() {
    entries_do_not_multiply_while_back_is_pending(
        [
            "onpopstate = () => history.pushState(2, '', '/trap')",
            "history.pushState(1, '', '/pushed')",
        ],
        4.0,
    );
}

#[test]
fn test_a_page_that_pushes_on_hashchange_adds_one_entry_while_back_is_pending() {
    entries_do_not_multiply_while_back_is_pending(
        [
            "onhashchange = () => history.pushState(1, '', '#trap')",
            "location.hash = 'one'",
        ],
        5.0,
    );
}

/// A page that added an entry while Back waited, and is still kept when Forward comes to it
/// again, is put at the state of that entry then. Documents are dropped when another one is
/// shown, so the tab goes a page further and comes back, to have only the one Back goes to gone.
#[test]
fn test_a_kept_page_is_put_back_when_forward_comes_to_it_again() {
    let servo_test = servo_test_keeping_one_document();
    let slow = HeldServer::new();
    let first = slow.url("/a");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(first.clone())
        .build();
    answer_page(&servo_test, &slow, "/a", 1);
    wait_for_page(&servo_test, &webview, &first);
    webview.load(slow.url("/c"));
    answer_page(&servo_test, &slow, "/c", 1);
    wait_for_page(&servo_test, &webview, &slow.url("/c"));
    webview.load(slow.url("/d"));
    answer_page(&servo_test, &slow, "/d", 1);
    wait_for_page(&servo_test, &webview, &slow.url("/d"));
    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &slow.url("/c"));
    run_script(&servo_test, &webview, "history.pushState(1, '', '/one')");
    spin_a_while(&servo_test);

    webview.go_back(2);
    slow.wait_for_requests(&servo_test, "/a", 2);
    run_script(&servo_test, &webview, "history.pushState(2, '', '/pushed')");
    spin_a_while(&servo_test);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &first);

    webview.go_forward(1);
    spin_for(&servo_test, "/c", || address_shown(&webview) == "/c");
    spin_a_while(&servo_test);
    assert_eq!(
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "`${location.pathname} ${history.state}`"
        ),
        Ok(JSValue::String("/c null".into()))
    );
    assert_eq!(slow.requests_for("/c"), 1);
}

/// A tab on `/top` whose frame went through `frames`, with no document kept.
fn page_whose_frame_went_through(
    servo_test: &ServoTest,
    slow: &HeldServer,
    frames: [&str; 2],
) -> WebView {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    page_whose_frame_went_through_with(servo_test, slow, frames, delegate)
}

fn page_whose_frame_went_through_with(
    servo_test: &ServoTest,
    slow: &HeldServer,
    frames: [&str; 2],
    delegate: Rc<dyn WebViewDelegate>,
) -> WebView {
    let top = slow.url("/top");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate)
        .url(top.clone())
        .build();
    slow.wait_for_requests(servo_test, "/top", 1);
    slow.answer("/top", "<!DOCTYPE html><iframe src=/a1></iframe>");
    answer_page(servo_test, slow, "/a1", 1);
    wait_for_page(servo_test, &webview, &top);
    for path in frames {
        navigate_frame(servo_test, &webview, slow, 0, path);
    }
    webview
}

/// The page that ends the loading of a frame by adding an entry keeps the state it has just
/// set, although the history passes one of its own earlier entries on the way.
#[test]
fn test_a_page_keeps_the_state_that_ends_the_loading_of_a_frame() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let webview = page_whose_frame_went_through(&servo_test, &slow, ["/a2", "/a3"]);
    run_script(&servo_test, &webview, "history.pushState('x', '', '/x')");
    spin_a_while(&servo_test);

    webview.go_back(2);
    slow.wait_for_requests(&servo_test, "/a2", 2);
    run_script(&servo_test, &webview, "history.pushState('y', '', '/y')");
    spin_a_while(&servo_test);
    assert_eq!(
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "`${location.pathname} ${history.state}`"
        ),
        Ok(JSValue::String("/y y".into()))
    );
}

/// A second Back that waits behind the one a new entry ends is applied from that entry. Both are
/// asked for by the page: only a call of the page waits, and only behind a call of the page.
#[test]
fn test_a_back_that_waits_is_applied_after_a_state_ends_the_loading_of_a_frame() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let webview = page_whose_frame_went_through(&servo_test, &slow, ["/a2", "/a3"]);

    run_script(&servo_test, &webview, "history.back()");
    slow.wait_for_requests(&servo_test, "/a2", 2);
    run_script(&servo_test, &webview, "history.back()");
    spin_a_while(&servo_test);
    run_script(&servo_test, &webview, "history.pushState(1, '', '/pushed')");
    spin_for(&servo_test, "the Back that waited", || {
        address_shown(&webview) == "/top" && webview.can_go_forward()
    });
    wait_for_frame(&servo_test, &webview, 0, "/a3");
}

/// The page's path and `history.state` are `wanted`.
fn wait_for_state(servo_test: &ServoTest, webview: &WebView, wanted: &str) {
    let wanted_value = Ok(JSValue::String(wanted.into()));
    let start = Instant::now();
    while evaluate_javascript(
        servo_test,
        webview.clone(),
        "`${location.pathname} ${history.state}`",
    ) != wanted_value
    {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "gave up waiting for {wanted}"
        );
    }
}

/// The page runs `scripts` while Back waits for an earlier page, two entries back from the one
/// it pushed. Forward then comes to the entries in `wanted`, and the page is kept all along.
fn replace_state_while_back_is_pending(scripts: &[&str], wanted: &[&str]) {
    let servo_test = servo_test_keeping_one_document();
    let slow = HeldServer::new();
    let first = slow.url("/a");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(first.clone())
        .build();
    answer_page(&servo_test, &slow, "/a", 1);
    wait_for_page(&servo_test, &webview, &first);
    for path in ["/c", "/d"] {
        webview.load(slow.url(path));
        answer_page(&servo_test, &slow, path, 1);
        wait_for_page(&servo_test, &webview, &slow.url(path));
    }
    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &slow.url("/c"));
    run_script(&servo_test, &webview, "history.pushState(1, '', '/one')");
    spin_a_while(&servo_test);

    webview.go_back(2);
    slow.wait_for_requests(&servo_test, "/a", 2);
    for script in scripts {
        run_script(&servo_test, &webview, script);
    }
    spin_a_while(&servo_test);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &first);

    for state in wanted {
        webview.go_forward(1);
        wait_for_state(&servo_test, &webview, state);
    }
    assert!(!webview.can_go_forward());
    assert_eq!(slow.requests_for("/c"), 1);
}

/// A page that pushes an entry and replaces it while Back waits for an earlier page changes the
/// pushed entry, not the one before it. The page is kept, and is put at the state of its own
/// entry when Forward comes to it again.
#[test]
fn test_replace_state_of_an_entry_pushed_while_back_is_pending() {
    replace_state_while_back_is_pending(
        &[
            "history.pushState(2, '', '/pushed')",
            "history.replaceState(3, '', '/replaced')",
        ],
        &["/c null", "/one 1", "/replaced 3"],
    );
}

/// A page that added no entry meanwhile was put on the first of its entries that Back passes,
/// and replaces that one.
#[test]
fn test_replace_state_without_a_push_while_back_is_pending() {
    replace_state_while_back_is_pending(
        &["history.replaceState(3, '', '/replaced')"],
        &["/replaced 3", "/one 1"],
    );
}

/// A second Back puts a page that had pushed an entry on an earlier one of its own, which is
/// then the one that it replaces.
#[test]
fn test_replace_state_after_a_second_back_passes_a_pushed_entry() {
    let servo_test = servo_test_keeping_one_document();
    let slow = HeldServer::new();
    let first = slow.url("/z");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(first.clone())
        .build();
    answer_page(&servo_test, &slow, "/z", 1);
    wait_for_page(&servo_test, &webview, &first);
    for path in ["/a", "/c", "/d"] {
        webview.load(slow.url(path));
        answer_page(&servo_test, &slow, path, 1);
        wait_for_page(&servo_test, &webview, &slow.url(path));
    }
    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &slow.url("/c"));
    run_script(&servo_test, &webview, "history.pushState(1, '', '/one')");
    spin_a_while(&servo_test);

    webview.go_back(2);
    slow.wait_for_requests(&servo_test, "/a", 2);
    run_script(&servo_test, &webview, "history.pushState(2, '', '/pushed')");
    spin_a_while(&servo_test);
    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/z", 2);
    spin_a_while(&servo_test);
    run_script(
        &servo_test,
        &webview,
        "history.replaceState(3, '', '/replaced')",
    );
    spin_a_while(&servo_test);

    // Stop returns to the entries of the page shown.
    webview.stop();
    wait_for_state(&servo_test, &webview, "/pushed 2");
    for wanted in ["/one 1", "/replaced 3"] {
        webview.go_back(1);
        wait_for_state(&servo_test, &webview, wanted);
    }
}

/// A second Back that waits behind the one a new frame address ends is applied once the frame
/// has its new page. Both are asked for by the page: a person's Back does not wait.
#[test]
fn test_a_back_that_waits_is_applied_after_a_new_frame_address() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let webview = page_whose_frame_went_through(&servo_test, &slow, ["/a2", "/a3"]);

    run_script(&servo_test, &webview, "history.back()");
    slow.wait_for_requests(&servo_test, "/a2", 2);
    run_script(&servo_test, &webview, "history.back()");
    spin_a_while(&servo_test);
    navigate_frame(&servo_test, &webview, &slow, 0, "/c");

    frame_comes_to(&servo_test, &webview, &slow, "/a3");
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/top".into(), 4.0)
    );
    assert!(webview.can_go_forward());
}

/// The person asks for something newer while a second Back waits for a frame's new page: that
/// Back is not applied. The page asks for both, as a person's Back does not wait.
fn newer_wish_while_a_back_waits(
    wish: impl FnOnce(&ServoTest, &WebView, &HeldServer),
) -> (ServoTest, HeldServer, WebView) {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let webview = page_whose_frame_went_through(&servo_test, &slow, ["/a2", "/a3"]);

    run_script(&servo_test, &webview, "history.back()");
    slow.wait_for_requests(&servo_test, "/a2", 2);
    run_script(&servo_test, &webview, "history.back()");
    spin_a_while(&servo_test);
    run_script(
        &servo_test,
        &webview,
        "document.querySelector('iframe').src = '/c'",
    );
    slow.wait_for_requests(&servo_test, "/c", 1);

    wish(&servo_test, &webview, &slow);
    (servo_test, slow, webview)
}

#[test]
fn test_a_typed_address_drops_a_back_that_waits() {
    let (servo_test, slow, webview) = newer_wish_while_a_back_waits(|servo_test, webview, slow| {
        webview.load(slow.url("/typed"));
        slow.wait_for_requests(servo_test, "/typed", 1);
        slow.answer("/c", "<!DOCTYPE html><title>frame</title>");
        spin_a_while(servo_test);
    });
    slow.answer("/typed", "<!DOCTYPE html><title>typed</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/typed"));
    assert_eq!(slow.requests_for("/a2"), 2);
}

#[test]
fn test_reload_drops_a_back_that_waits() {
    let (servo_test, slow, webview) = newer_wish_while_a_back_waits(|servo_test, webview, slow| {
        webview.reload();
        slow.wait_for_requests(servo_test, "/top", 2);
        slow.answer("/c", "<!DOCTYPE html><title>frame</title>");
        spin_a_while(servo_test);
    });
    slow.answer("/top", "<!DOCTYPE html><title>again</title>");
    spin_for(&servo_test, "the reloaded page", || {
        webview.page_title().as_deref() == Some("again")
    });
    assert_eq!(slow.requests_for("/a2"), 2);
}

#[test]
fn test_stop_drops_a_back_that_waits() {
    let (servo_test, slow, webview) = newer_wish_while_a_back_waits(|_, webview, _| webview.stop());
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/a2"), 2);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/top".into(), 3.0)
    );
    assert!(webview.can_go_back());
    assert!(!webview.can_go_forward());
}

/// Answer the server until the frame shows `path`.
fn frame_comes_to(servo_test: &ServoTest, webview: &WebView, slow: &HeldServer, path: &str) {
    let script = frame_state(0);
    let wanted = Ok(JSValue::String(format!("{path} complete")));
    let start = Instant::now();
    while evaluate_javascript(servo_test, webview.clone(), script.as_str()) != wanted {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "gave up waiting for the frame to show {path}"
        );
        slow.answer(path, "<!DOCTYPE html><title>frame</title>");
    }
    // The constellation hears a moment later that the load is complete.
    spin_a_while(servo_test);
}

/// Back over the whole tab is loading, and a new address in a frame of the shown page arrives
/// first: the page that is being loaded stays in the history, and so does what the frame showed.
#[test]
fn test_a_frame_address_that_comes_before_the_tab_keeps_the_page_being_loaded() {
    let servo_test = servo_test_keeping_one_document();
    let slow = HeldServer::new();
    let webview = page_with_a_frame_after_another_page(&servo_test, &slow);
    navigate_frame(&servo_test, &webview, &slow, 0, "/a2");
    navigate_frame(&servo_test, &webview, &slow, 0, "/a3");

    webview.go_back(3);
    slow.wait_for_requests(&servo_test, "/p", 2);
    slow.wait_for_requests(&servo_test, "/a1", 2);
    navigate_frame(&servo_test, &webview, &slow, 0, "/c");

    slow.answer("/p", "<!DOCTYPE html><title>p</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/p"));
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/p".into(), 5.0)
    );
    assert!(!webview.can_go_back());

    webview.go_forward(1);
    wait_for_page(&servo_test, &webview, &slow.url("/top"));
    frame_comes_to(&servo_test, &webview, &slow, "/a1");
    for path in ["/a2", "/a3", "/c"] {
        webview.go_forward(1);
        frame_comes_to(&servo_test, &webview, &slow, path);
    }
    assert!(!webview.can_go_forward());
}

/// An entry that the page adds while history loads only a frame again ends that load, as a new
/// address for the frame does: the entry follows what is shown.
#[test]
fn test_a_state_pushed_while_back_loads_a_frame_keeps_what_the_frame_showed() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let top = slow.url("/top");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(top.clone())
        .build();
    slow.wait_for_requests(&servo_test, "/top", 1);
    slow.answer("/top", "<!DOCTYPE html><iframe src=/a1></iframe>");
    answer_page(&servo_test, &slow, "/a1", 1);
    wait_for_page(&servo_test, &webview, &top);
    navigate_frame(&servo_test, &webview, &slow, 0, "/a2");

    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a1", 2);
    run_script(&servo_test, &webview, "history.pushState(1, '', '/pushed')");
    spin_a_while(&servo_test);
    slow.answer("/a1", "<!DOCTYPE html><img src='/from-history'>");
    spin_a_while(&servo_test);
    assert_eq!(slow.requests_for("/from-history"), 0);
    wait_for_frame(&servo_test, &webview, 0, "/a2");
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/pushed".into(), 3.0)
    );

    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &top);
    wait_for_frame(&servo_test, &webview, 0, "/a2");
    webview.go_back(1);
    frame_comes_to(&servo_test, &webview, &slow, "/a1");
    assert!(!webview.can_go_back());
}

/// The address of a new page is reported when its headers have come. The load status must
/// not then still be the "complete" of the page before (issue #1112).
#[test]
fn test_a_new_address_is_not_reported_as_completely_loaded() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let webview = web_view_showing(&servo_test, &url.join("/a").unwrap());
    let next = slow.url("/b");
    let body = "<!DOCTYPE html><title>b</title>";

    webview.load(next.clone());
    slow.wait_for_requests(&servo_test, "/b", 1);
    slow.answer_headers("/b", body.len());
    spin_for(&servo_test, "the new address", || {
        webview.url().as_ref() == Some(&next)
    });
    assert_eq!(webview.load_status(), LoadStatus::Started);

    slow.send_body("/b", body);
    wait_for_page(&servo_test, &webview, &next);
    server.close();
}

/// The first part of a page, long enough for the engine to make its document and its body.
fn first_part() -> String {
    format!(
        "<!DOCTYPE html><title>b</title><body><p>{}</p>",
        "part ".repeat(1000)
    )
}

/// What is sent of the body of the page after [`first_part`].
const LAST_PART: &str = "<p>the end</p>";

/// A tab that shows the loaded page `/a` and then `/b` of `slow`, of whose body only the first
/// part has come.
fn web_view_with_a_body_held_back(
    servo_test: &ServoTest,
    slow: &HeldServer,
    first: &Url,
) -> WebView {
    let webview = web_view_showing(servo_test, first);
    webview.load(slow.url("/b"));
    slow.wait_for_requests(servo_test, "/b", 1);
    slow.answer_headers("/b", first_part().len() + LAST_PART.len());
    slow.send_part("/b", &first_part());
    spin_for(servo_test, "the head of the held page", || {
        webview.url() == Some(slow.url("/b")) && webview.load_status() == LoadStatus::HeadParsed
    });
    webview
}

/// Back, and at once the tab says what is true of the page that it shows again.
fn go_back_to(servo_test: &ServoTest, webview: &WebView, url: &Url) {
    webview.go_back(1);
    spin_for(servo_test, "the page before, loaded", || {
        webview.url().as_ref() == Some(url) && webview.load_status() == LoadStatus::Complete
    });
}

/// Back while the body of the next page is held back, and Forward to that page, which is
/// still loading (issue #1245).
#[test]
fn test_a_kept_page_says_its_own_load_status_when_it_is_shown_again() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let webview = web_view_with_a_body_held_back(&servo_test, &slow, &first);

    go_back_to(&servo_test, &webview, &first);

    webview.go_forward(1);
    spin_for(&servo_test, "the page that still loads", || {
        webview.url() == Some(slow.url("/b")) && webview.load_status() == LoadStatus::HeadParsed
    });
    go_back_to(&servo_test, &webview, &first);

    // What comes for the page that was left does not change what the tab says.
    slow.send_body("/b", LAST_PART);
    spin_a_while(&servo_test);
    assert_eq!(webview.load_status(), LoadStatus::Complete);

    webview.go_forward(1);
    wait_for_page(&servo_test, &webview, &slow.url("/b"));
    server.close();
}

/// Keeps each load status that the embedder is told.
#[derive(Default)]
struct LoadStatusesSaid(RefCell<Vec<LoadStatus>>);

impl WebViewDelegate for LoadStatusesSaid {
    fn notify_load_status_changed(&self, _webview: WebView, status: LoadStatus) {
        self.0.borrow_mut().push(status);
    }
}

/// A reload right after Forward: what is said of the load of the kept page arrives after the
/// reload was asked for, and must not end it (issues #1245 and #1404). Forward is from a page
/// that still loads, or the kept page would have nothing new to say.
#[test]
fn test_a_reload_right_after_forward_is_not_ended_by_the_kept_page() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let kept = slow.url("/c");
    let said = Rc::new(LoadStatusesSaid::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(said.clone())
        .url(first.clone())
        .build();
    wait_for_page(&servo_test, &webview, &first);
    webview.load(kept.clone());
    answer_page(&servo_test, &slow, "/c", 1);
    wait_for_page(&servo_test, &webview, &kept);
    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &first);
    // An address that takes the place of the page before, so that Forward stays.
    run_script(
        &servo_test,
        &webview,
        &format!("location.replace('{}')", slow.url("/b")),
    );
    slow.wait_for_requests(&servo_test, "/b", 1);
    slow.answer_headers("/b", first_part().len() + LAST_PART.len());
    slow.send_part("/b", &first_part());
    spin_for(&servo_test, "the head of the held page", || {
        webview.url() == Some(slow.url("/b")) && webview.load_status() == LoadStatus::HeadParsed
    });

    // Both are asked for before the engine can answer the first.
    said.0.borrow_mut().clear();
    webview.go_forward(1);
    webview.reload();
    slow.wait_for_requests(&servo_test, "/c", 2);
    spin_a_while(&servo_test);
    assert_eq!(*said.0.borrow(), []);
    assert_eq!(webview.load_status(), LoadStatus::Started);
    answer_page(&servo_test, &slow, "/c", 2);
    wait_for_page(&servo_test, &webview, &kept);
    server.close();
}

/// The body of a page comes when the page has been left: it says nothing of the tab (issue
/// #1404).
#[test]
fn test_a_page_that_was_left_says_nothing_of_its_load() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let webview = web_view_showing(&servo_test, &first);
    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);
    slow.answer_headers("/b", first_part().len() + LAST_PART.len());
    spin_for(&servo_test, "the address of the held page", || {
        webview.url() == Some(slow.url("/b"))
    });
    go_back_to(&servo_test, &webview, &first);

    slow.send_part("/b", &first_part());
    spin_a_while(&servo_test);
    assert_eq!(webview.load_status(), LoadStatus::Complete);

    // The body had come: the page says so when it is shown again.
    webview.go_forward(1);
    spin_for(&servo_test, "the page that still loads", || {
        webview.url() == Some(slow.url("/b")) && webview.load_status() == LoadStatus::HeadParsed
    });
    server.close();
}

/// The tab's page finishes loading while Back in one of its frames waits for the server: the tab
/// is complete, not stopped (issue #1404).
#[test]
fn test_a_page_that_loads_during_back_in_a_frame_is_complete() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let webview = web_view_loading(&servo_test, slow.url("/top"));
    slow.wait_for_requests(&servo_test, "/top", 1);
    slow.answer(
        "/top",
        "<!DOCTYPE html><body><script>onload = () => document.title = 'loaded'</script>\
         <iframe src='/f1'></iframe><img src='/picture'>",
    );
    answer_page(&servo_test, &slow, "/f1", 1);
    slow.wait_for_requests(&servo_test, "/picture", 1);
    spin_a_while(&servo_test);
    run_script_while_loading(&webview, "document.querySelector('iframe').src = '/f2'");
    answer_page(&servo_test, &slow, "/f2", 1);
    spin_for(&servo_test, "the frame's entry", || webview.can_go_back());
    spin_a_while(&servo_test);

    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/f1", 2);
    slow.answer("/picture", "not a picture");
    spin_for(&servo_test, "the load event", || {
        webview.page_title().as_deref() == Some("loaded")
    });
    spin_a_while(&servo_test);
    assert_eq!(webview.load_status(), LoadStatus::HeadParsed);

    answer_page(&servo_test, &slow, "/f1", 2);
    spin_for(&servo_test, "the end of the load", || {
        webview.load_status() != LoadStatus::HeadParsed
    });
    assert_eq!(webview.load_status(), LoadStatus::Complete);
}

/// Forward to a page that was stopped, and at once Reload: what the kept page says of its load
/// comes after the reload was asked for, and the window is not told. It would take the reload
/// for ended, and then hear of a new document when the constellation says "started" for it.
#[test]
fn test_forward_and_then_reload_do_not_tell_of_the_kept_page() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let told = Rc::new(LoadStatusesSaid::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(told.clone())
        .url(first.clone())
        .build();
    wait_for_page(&servo_test, &webview, &first);
    load_a_page_with_a_frame_held_back(&servo_test, &webview, &slow);
    webview.stop();
    spin_a_while(&servo_test);
    go_back_to(&servo_test, &webview, &first);
    spin_a_while(&servo_test);
    told.0.borrow_mut().clear();

    webview.go_forward(1);
    webview.reload();
    slow.wait_for_requests(&servo_test, "/top", 2);
    spin_a_while(&servo_test);
    assert_eq!(*told.0.borrow(), [], "before the answer");

    slow.answer("/top", "<!DOCTYPE html><title>again</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/top"));
    let told = told.0.take();
    let started = told.iter().filter(|status| **status == LoadStatus::Started);
    assert!(started.count() <= 1, "{told:?}");
    assert!(!told.contains(&LoadStatus::Stopped), "{told:?}");
    server.close();
}

/// Forward, to a page that had loaded, while the page that is shown still loads.
#[test]
fn test_forward_from_a_page_that_loads_says_complete() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let second = url.join("/c").unwrap();
    let webview = web_view_showing(&servo_test, &url.join("/a").unwrap());
    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);
    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &url.join("/a").unwrap());

    // An address that takes the place of the page before, so that Forward stays.
    run_script(
        &servo_test,
        &webview,
        &format!("location.replace('{}')", slow.url("/b")),
    );
    slow.wait_for_requests(&servo_test, "/b", 1);
    slow.answer_headers("/b", first_part().len() + LAST_PART.len());
    slow.send_part("/b", &first_part());
    spin_for(&servo_test, "the head of the held page", || {
        webview.url() == Some(slow.url("/b")) && webview.load_status() == LoadStatus::HeadParsed
    });
    assert!(webview.can_go_forward());

    webview.go_forward(1);
    wait_for_page(&servo_test, &webview, &second);
    server.close();
}

/// A tab that shows the loaded page `/a` and then `/top` of `slow`, which has been parsed and
/// waits for its frame, whose server does not answer. Ending this load cancels no fetch of the
/// page and no parser, so the page is kept in the history. A page whose body is still coming
/// is not: it is discarded when its load is ended, and Back loads it anew.
fn web_view_with_a_frame_held_back(
    servo_test: &ServoTest,
    slow: &HeldServer,
    first: &Url,
) -> WebView {
    let webview = web_view_showing(servo_test, first);
    load_a_page_with_a_frame_held_back(servo_test, &webview, slow);
    webview
}

fn load_a_page_with_a_frame_held_back(
    servo_test: &ServoTest,
    webview: &WebView,
    slow: &HeldServer,
) {
    webview.load(slow.url("/top"));
    slow.wait_for_requests(servo_test, "/top", 1);
    slow.answer("/top", "<!DOCTYPE html><iframe src='/f'></iframe>");
    slow.wait_for_requests(servo_test, "/f", 1);
    spin_for(servo_test, "the page that waits for its frame", || {
        webview.url() == Some(slow.url("/top")) && webview.load_status() == LoadStatus::HeadParsed
    });
}

/// [`run_script`] waits for the load to end first, which it does not for a held page.
fn run_script_while_loading(webview: &WebView, script: &str) {
    webview.evaluate_javascript(script, |_| {});
}

#[test]
fn test_a_stopped_page_does_not_say_that_it_loads_when_it_is_shown_again() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let webview = web_view_with_a_frame_held_back(&servo_test, &slow, &first);

    run_script_while_loading(&webview, "window.stop()");
    spin_for(&servo_test, "the stopped load", || {
        webview.load_status() == LoadStatus::Stopped
    });
    go_back_to(&servo_test, &webview, &first);
    webview.go_forward(1);
    spin_for(&servo_test, "the stopped page", || {
        webview.url() == Some(slow.url("/top")) && webview.load_status() == LoadStatus::Stopped
    });
    // It is the page that was kept: it has not been asked for again.
    assert_eq!(slow.requests_for("/top"), 1);
    server.close();
}

/// A link that is followed while the page loads ends its load.
#[test]
fn test_back_to_a_page_left_by_a_link_before_it_had_loaded() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let next = url.join("/c").unwrap();
    let webview = web_view_with_a_frame_held_back(&servo_test, &slow, &first);

    // A link, not `location`, which would take the place of a page that has not loaded.
    run_script_while_loading(
        &webview,
        &format!(
            "const a = document.createElement('a'); a.href = '{next}'; \
             document.body.appendChild(a); a.click()"
        ),
    );
    wait_for_page(&servo_test, &webview, &next);
    webview.go_back(1);
    spin_for(&servo_test, "the page that was left", || {
        webview.url() == Some(slow.url("/top")) && webview.load_status() == LoadStatus::Stopped
    });
    assert_eq!(slow.requests_for("/top"), 1);
    server.close();
}

/// A link that is followed while the page loads, and whose navigation the embedder refuses: the
/// page says that its load has ended only once the embedder has answered.
#[test]
fn test_a_refused_link_ends_the_load_when_the_embedder_answers() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let top = slow.url("/top");
    let delegate = Rc::new(HeldNavigation {
        path: "/c",
        held: Default::default(),
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(top.clone())
        .build();
    slow.wait_for_requests(&servo_test, "/top", 1);
    slow.answer("/top", "<!DOCTYPE html><iframe src='/f'></iframe>");
    slow.wait_for_requests(&servo_test, "/f", 1);
    spin_for(&servo_test, "the page that waits for its frame", || {
        webview.load_status() == LoadStatus::HeadParsed
    });

    run_script_while_loading(
        &webview,
        "const a = document.createElement('a'); a.href = '/c'; \
         document.body.appendChild(a); a.click()",
    );
    spin_for(&servo_test, "the question to the embedder", || {
        !delegate.held.borrow().is_empty()
    });
    spin_a_while(&servo_test);
    assert_eq!(webview.load_status(), LoadStatus::HeadParsed);

    delegate.held.take().remove(0).deny();
    spin_for(&servo_test, "the end of the load", || {
        webview.load_status() == LoadStatus::Stopped
    });
    assert_eq!(webview.url(), Some(top));
}

/// Back in a frame, while the body of the frame's next page is held back.
#[test]
fn test_back_over_a_frame_that_loads_keeps_the_tab_complete() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let top = slow.url("/top");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(top.clone())
        .build();
    slow.wait_for_requests(&servo_test, "/top", 1);
    slow.answer("/top", "<!DOCTYPE html><iframe src='/f1'></iframe>");
    answer_page(&servo_test, &slow, "/f1", 1);
    wait_for_page(&servo_test, &webview, &top);

    run_script(
        &servo_test,
        &webview,
        "document.querySelector('iframe').src = '/f2'",
    );
    slow.wait_for_requests(&servo_test, "/f2", 1);
    slow.answer_headers("/f2", first_part().len() + LAST_PART.len());
    slow.send_part("/f2", &first_part());
    spin_for(&servo_test, "the frame's next page", || {
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "document.querySelector('iframe').contentWindow.location.pathname",
        ) == Ok(JSValue::String("/f2".into()))
    });
    webview.go_back(1);
    answer_page(&servo_test, &slow, "/f1", 2);
    wait_for_frame(&servo_test, &webview, 0, "/f1");
    assert_eq!(webview.load_status(), LoadStatus::Complete);

    slow.send_body("/f2", LAST_PART);
    spin_a_while(&servo_test);
    assert_eq!(webview.load_status(), LoadStatus::Complete);
}

#[test]
fn test_a_body_put_in_after_the_load_does_not_start_a_load() {
    let servo_test = ServoTest::new();
    let (server, url, _) = page_server();
    let webview = web_view_showing(&servo_test, &url.join("/a").unwrap());
    run_script(
        &servo_test,
        &webview,
        "document.body = document.createElement('body')",
    );
    spin_a_while(&servo_test);
    assert_eq!(webview.load_status(), LoadStatus::Complete);
    server.close();
}

/// A page that asks for loads in a loop neither cancels what the person types nor what the
/// person goes back to, and does not keep the person on itself.
#[test]
fn test_a_loop_of_loads_does_not_keep_the_person() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let second = url.join("/c").unwrap();
    let webview = web_view_showing(&servo_test, &first);
    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);

    ask_in_a_loop(&servo_test, &webview, &slow);
    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &first);

    ask_in_a_loop(&servo_test, &webview, &slow);
    webview.load(slow.url("/typed"));
    slow.wait_for_requests(&servo_test, "/typed", 1);
    // Nor does the page's way through the history move it from under the typed address.
    run_script(&servo_test, &webview, "history.forward()");
    spin_a_while(&servo_test);
    slow.answer("/typed", "<!DOCTYPE html><title>typed</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/typed"));
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/typed".into(), 2.0)
    );
    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &first);
    server.close();
}

#[test]
fn test_a_loop_of_loads_does_not_cancel_a_reload() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let page = slow.url("/page");
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(page.clone())
        .build();
    slow.wait_for_requests(&servo_test, "/page", 1);
    slow.answer("/page", "<!DOCTYPE html><title>looping</title>");
    wait_for_page(&servo_test, &webview, &page);
    ask_in_a_loop(&servo_test, &webview, &slow);

    webview.reload();
    slow.wait_for_requests(&servo_test, "/page", 2);
    // The page that asks in a loop is still shown: give it the time to ask again.
    spin_a_while(&servo_test);
    slow.answer("/page", "<!DOCTYPE html><title>reloaded</title>");
    spin_for(&servo_test, "the reloaded page", || {
        webview.page_title().as_deref() == Some("reloaded") &&
            webview.load_status() == LoadStatus::Complete
    });
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        ("/page".into(), 1.0)
    );
}

/// Holds back the embedder's answer to the navigations of one path.
struct HeldNavigation {
    path: &'static str,
    held: RefCell<Vec<NavigationRequest>>,
}

impl WebViewDelegate for HeldNavigation {
    fn request_navigation(&self, _webview: WebView, request: NavigationRequest) {
        if request.url.path() == self.path {
            self.held.borrow_mut().push(request);
        } else {
            request.allow();
        }
    }
}

/// A navigation of the page that the embedder has not answered yet does not swallow a reload.
#[test]
fn test_reload_while_a_navigation_of_the_page_waits_for_the_embedder() {
    let servo_test = ServoTest::new();
    let (server, url, requests) = page_server();
    let first = url.join("/a").unwrap();
    let delegate = Rc::new(HeldNavigation {
        path: "/d",
        held: RefCell::default(),
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(first.clone())
        .build();
    wait_for_page(&servo_test, &webview, &first);
    run_script(&servo_test, &webview, "location.href = '/d'");
    spin_for(&servo_test, "the page's navigation", || {
        !delegate.held.borrow().is_empty()
    });

    webview.reload();
    // Back has nowhere to go: the reload stays the person's.
    webview.go_back(1);
    spin_for(&servo_test, "the reload", || {
        requests
            .lock()
            .unwrap()
            .iter()
            .filter(|path| *path == "/a")
            .count() ==
            2
    });
    wait_for_page(&servo_test, &webview, &first);
    server.close();
}

/// Reload, and at once an address typed: the address is the newer wish.
#[test]
fn test_typed_load_right_after_a_reload() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let webview = web_view_showing(&servo_test, &url.join("/a").unwrap());

    webview.reload();
    webview.load(slow.url("/typed"));
    spin_a_while(&servo_test);
    slow.answer("/typed", "<!DOCTYPE html><title>typed</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/typed"));
    server.close();
}

/// Reload, and at once Back to an entry that has to be loaded again.
#[test]
fn test_back_right_after_a_reload() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let second = url.join("/c").unwrap();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(slow.url("/a"))
        .build();
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);

    webview.reload();
    webview.go_back(1);
    spin_a_while(&servo_test);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    assert!(!webview.can_go_back());
    server.close();
}

/// Builds a tab on `url` whose embedder holds back the navigations to its path, after having
/// allowed the first one.
fn web_view_with_held_navigations(
    servo_test: &ServoTest,
    url: &Url,
    path: &'static str,
) -> (WebView, Rc<HeldNavigation>) {
    let delegate = Rc::new(HeldNavigation {
        path,
        held: RefCell::default(),
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url.clone())
        .build();
    spin_for(servo_test, "the first page", || {
        for request in delegate.held.borrow_mut().drain(..) {
            request.allow();
        }
        webview.url().as_ref() == Some(url) && webview.load_status() == LoadStatus::Complete
    });
    (webview, delegate)
}

/// An address typed while the embedder has not answered the reload yet stays the newer wish.
#[test]
fn test_typed_load_while_a_reload_waits_for_the_embedder() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let (webview, delegate) = web_view_with_held_navigations(&servo_test, &first, "/a");

    webview.reload();
    spin_for(&servo_test, "the reload", || {
        !delegate.held.borrow().is_empty()
    });
    webview.load(slow.url("/typed"));
    slow.wait_for_requests(&servo_test, "/typed", 1);
    for request in delegate.held.borrow_mut().drain(..) {
        request.allow();
    }
    spin_a_while(&servo_test);
    slow.answer("/typed", "<!DOCTYPE html><title>typed</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/typed"));
    server.close();
}

/// The page's own way through the history does not take the person's reload away.
#[test]
fn test_a_traversal_of_the_page_does_not_weaken_a_reload() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, requests) = page_server();
    let second = url.join("/c").unwrap();
    // Not `web_view_with_held_navigations`: the first page here waits for this test to answer.
    let delegate = Rc::new(HeldNavigation {
        path: "/c",
        held: RefCell::default(),
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(slow.url("/a"))
        .build();
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    webview.load(second.clone());
    spin_for(&servo_test, "the second page", || {
        for request in delegate.held.borrow_mut().drain(..) {
            request.allow();
        }
        webview.url().as_ref() == Some(&second) && webview.load_status() == LoadStatus::Complete
    });

    webview.reload();
    spin_for(&servo_test, "the reload", || {
        !delegate.held.borrow().is_empty()
    });
    // Not `run_script`: it waits for the load to end, and the reload is held.
    webview.evaluate_javascript("history.back()", |_| {});
    slow.wait_for_requests(&servo_test, "/a", 2);
    for request in delegate.held.borrow_mut().drain(..) {
        request.allow();
    }
    spin_for(&servo_test, "the reload's request", || {
        requests
            .lock()
            .unwrap()
            .iter()
            .filter(|path| *path == "/c")
            .count() ==
            2
    });
    server.close();
}

/// A tab showing `/a` while Forward waits for the page of `/c`.
fn web_view_with_a_pending_forward(
    servo_test: &ServoTest,
    slow: &HeldServer,
    first: &Url,
) -> WebView {
    let webview = web_view_showing(servo_test, first);
    leave_forward_pending(servo_test, slow, &webview, first);
    webview
}

/// From the tab showing `first`: go to `/c`, back, and forward to a `/c` that does not come.
fn leave_forward_pending(
    servo_test: &ServoTest,
    slow: &HeldServer,
    webview: &WebView,
    first: &Url,
) {
    webview.load(slow.url("/c"));
    slow.wait_for_requests(servo_test, "/c", 1);
    slow.answer("/c", "<!DOCTYPE html><title>c</title>");
    wait_for_page(servo_test, webview, &slow.url("/c"));
    webview.go_back(1);
    wait_for_page(servo_test, webview, first);
    webview.go_forward(1);
    slow.wait_for_requests(servo_test, "/c", 2);
}

/// The page that is shown adds an entry while Forward waits for its page: a reload keeps it.
fn reload_after_an_entry_added_while_forward_is_pending(
    add_entry: impl Fn(&ServoTest, &WebView),
    shown: &str,
) {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let webview = web_view_with_a_pending_forward(&servo_test, &slow, &first);
    add_entry(&servo_test, &webview);
    spin_a_while(&servo_test);

    webview.reload();
    spin_a_while(&servo_test);
    assert_eq!(
        shown_and_history_length(&servo_test, &webview),
        (shown.into(), 3.0)
    );
    assert!(!webview.can_go_forward());
    server.close();
}

fn push_a_state(servo_test: &ServoTest, webview: &WebView) {
    run_script(servo_test, webview, "history.pushState(1, '', '/pushed')");
}

fn follow_a_fragment(servo_test: &ServoTest, webview: &WebView) {
    run_script(servo_test, webview, "location.hash = 'pushed'");
}

fn navigate_a_frame(servo_test: &ServoTest, webview: &WebView) {
    run_script(
        servo_test,
        webview,
        "const frame = document.createElement('iframe'); frame.src = '/f1'; \
         document.body.append(frame)",
    );
    spin_a_while(servo_test);
    run_script(
        servo_test,
        webview,
        "document.querySelector('iframe').contentWindow.location.href = '/f2'",
    );
}

#[test]
fn test_reload_keeps_an_entry_pushed_while_forward_is_pending() {
    reload_after_an_entry_added_while_forward_is_pending(push_a_state, "/pushed");
}

#[test]
fn test_reload_keeps_a_fragment_followed_while_forward_is_pending() {
    reload_after_an_entry_added_while_forward_is_pending(follow_a_fragment, "/a");
}

/// A reload drops the frames of the page with their entries, so this looks while the embedder
/// has not answered the reload yet: the frame's entry is still behind the tab, not ahead of it.
#[test]
fn test_reload_keeps_a_frame_navigation_made_while_forward_is_pending() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let (webview, delegate) = web_view_with_held_navigations(&servo_test, &first, "/a");
    leave_forward_pending(&servo_test, &slow, &webview, &first);
    navigate_a_frame(&servo_test, &webview);
    spin_a_while(&servo_test);

    webview.reload();
    spin_for(&servo_test, "the reload", || {
        !delegate.held.borrow().is_empty()
    });
    assert!(!webview.can_go_forward());
    assert!(webview.can_go_back());
    server.close();
}

/// Back after the shown page added an entry, while Forward waits, goes back by one entry only.
fn back_after_an_entry_added_while_forward_is_pending(add_entry: impl Fn(&ServoTest, &WebView)) {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let webview = web_view_with_a_pending_forward(&servo_test, &slow, &first);
    add_entry(&servo_test, &webview);
    spin_a_while(&servo_test);

    webview.go_back(1);
    spin_a_while(&servo_test);
    assert!(webview.can_go_forward());
    assert!(webview.can_go_back());
    server.close();
}

#[test]
fn test_back_after_a_state_pushed_while_forward_is_pending() {
    back_after_an_entry_added_while_forward_is_pending(push_a_state);
}

#[test]
fn test_back_after_a_fragment_followed_while_forward_is_pending() {
    back_after_an_entry_added_while_forward_is_pending(follow_a_fragment);
}

#[test]
fn test_back_after_a_frame_navigated_while_forward_is_pending() {
    back_after_an_entry_added_while_forward_is_pending(navigate_a_frame);
}

/// An address typed after the shown page pushed an entry, while Forward waited, has that entry
/// behind it, not the one of the page that never came.
fn typed_load_after_a_push_while_forward_is_pending(typed_before_the_push: bool) {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let webview = web_view_with_a_pending_forward(&servo_test, &slow, &first);
    let typed = slow.url("/typed");
    if typed_before_the_push {
        webview.load(typed.clone());
        slow.wait_for_requests(&servo_test, "/typed", 1);
    }
    run_script(&servo_test, &webview, "history.pushState(1, '', '/pushed')");
    spin_a_while(&servo_test);
    if !typed_before_the_push {
        webview.load(typed.clone());
        slow.wait_for_requests(&servo_test, "/typed", 1);
    }
    slow.answer("/typed", "<!DOCTYPE html><title>typed</title>");
    wait_for_page(&servo_test, &webview, &typed);

    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &url.join("/pushed").unwrap());
    assert_eq!(slow.requests_for("/c"), 2);
    server.close();
}

#[test]
fn test_typed_load_after_a_push_while_forward_is_pending() {
    typed_load_after_a_push_while_forward_is_pending(false);
}

#[test]
fn test_push_after_a_typed_load_replaced_a_pending_forward() {
    typed_load_after_a_push_while_forward_is_pending(true);
}

/// A page asks to navigate, and the person asks for a Reload before the embedder has answered.
/// The answer to the first request is not one to the Reload.
fn late_answer_to_a_replaced_navigation_request(allow_the_first: bool) {
    let servo_test = ServoTest::new();
    let (server, url, requests) = page_server();
    let first = url.join("/a").unwrap();
    let (webview, delegate) = web_view_with_held_navigations(&servo_test, &first, "/a");
    let loads = || {
        requests
            .lock()
            .unwrap()
            .iter()
            .filter(|path| *path == "/a")
            .count()
    };

    run_script(&servo_test, &webview, "location.href = '/a?page'");
    spin_for(&servo_test, "the page's navigation", || {
        delegate.held.borrow().len() == 1
    });
    webview.reload();
    spin_for(&servo_test, "the reload", || {
        delegate.held.borrow().len() == 2
    });

    let pages = delegate.held.borrow_mut().remove(0);
    if allow_the_first {
        pages.allow();
    } else {
        pages.deny();
    }
    spin_a_while(&servo_test);
    assert_eq!(loads(), 1);

    delegate.held.borrow_mut().remove(0).allow();
    spin_for(&servo_test, "the reload's request", || loads() == 2);
    wait_for_page(&servo_test, &webview, &first);
    server.close();
}

#[test]
fn test_a_late_allow_of_a_replaced_navigation_does_not_start_the_reload() {
    late_answer_to_a_replaced_navigation_request(true);
}

#[test]
fn test_a_late_deny_of_a_replaced_navigation_does_not_refuse_the_reload() {
    late_answer_to_a_replaced_navigation_request(false);
}

/// The page that is shown while the person's Back waits does not take it back.
#[test]
fn test_history_forward_of_the_page_does_not_undo_a_pending_back() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let second = url.join("/c").unwrap();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(slow.url("/a"))
        .build();
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);

    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/a", 2);
    run_script(&servo_test, &webview, "history.forward()");
    spin_a_while(&servo_test);
    slow.answer("/a", "<!DOCTYPE html><title>a</title>");
    spin_a_while(&servo_test);
    wait_for_page(&servo_test, &webview, &slow.url("/a"));
    assert!(webview.can_go_forward());
    server.close();
}

/// The same for Forward.
#[test]
fn test_history_back_of_the_page_does_not_undo_a_pending_forward() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let webview = web_view_with_a_pending_forward(&servo_test, &slow, &first);

    run_script(&servo_test, &webview, "history.back()");
    spin_a_while(&servo_test);
    slow.answer("/c", "<!DOCTYPE html><title>c</title>");
    spin_a_while(&servo_test);
    wait_for_page(&servo_test, &webview, &slow.url("/c"));
    assert!(!webview.can_go_forward());
    server.close();
}

/// A tab on `/c`, after `/a` and `/b`, with a frame that has been to two addresses. The page has
/// called `history.back()`, and the server of the frame's first address does not answer: the
/// traversal of the frame waits, while the page of the tab stays.
fn web_view_with_a_pending_frame_traversal(
    servo_test: &ServoTest,
    slow: &HeldServer,
    url: &Url,
    requests: &Arc<Mutex<Vec<String>>>,
) -> WebView {
    let webview = web_view_showing(servo_test, &url.join("/a").unwrap());
    for path in ["/b", "/c"] {
        let next = url.join(path).unwrap();
        webview.load(next.clone());
        wait_for_page(servo_test, &webview, &next);
    }
    add_a_pending_frame_traversal(servo_test, &webview, slow, url, requests);
    webview
}

/// The part of [`web_view_with_a_pending_frame_traversal`] that happens on the page that is shown.
fn add_a_pending_frame_traversal(
    servo_test: &ServoTest,
    webview: &WebView,
    slow: &HeldServer,
    url: &Url,
    requests: &Arc<Mutex<Vec<String>>>,
) {
    run_script(
        servo_test,
        webview,
        &format!(
            "const frame = document.createElement('iframe'); frame.src = '{}'; \
             document.body.append(frame)",
            slow.url("/f1")
        ),
    );
    slow.wait_for_requests(servo_test, "/f1", 1);
    // The frame is of another origin than the tab's page, so it goes on by itself. After its
    // load, or the second page would replace the first in the history.
    slow.answer(
        "/f1",
        &format!(
            "<!DOCTYPE html><title>f1</title>\
             <script>onload = () => setTimeout(() => location.href = '{}', 200)</script>",
            url.join("/f2").unwrap()
        ),
    );
    spin_for(servo_test, "the frame's second page", || {
        requests.lock().unwrap().iter().any(|path| path == "/f2")
    });
    spin_a_while(servo_test);
    run_script(servo_test, webview, "history.back()");
    slow.wait_for_requests(servo_test, "/f1", 2);
}

/// The person's Back ends the traversal of a frame. A call of the page that waits behind that
/// traversal is not carried out as well.
#[test]
fn test_back_of_the_person_drops_a_waiting_call_of_the_page() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, requests) = page_server();
    let webview = web_view_with_a_pending_frame_traversal(&servo_test, &slow, &url, &requests);

    run_script(&servo_test, &webview, "history.back()");
    spin_a_while(&servo_test);
    webview.go_back(1);
    spin_a_while(&servo_test);
    slow.answer("/f1", "<!DOCTYPE html><title>f1</title>");
    spin_a_while(&servo_test);
    wait_for_page(&servo_test, &webview, &url.join("/b").unwrap());
    server.close();
}

/// Nor is one that the page makes while the person's Back, which has ended the traversal of the
/// frame, waits for its page.
#[test]
fn test_call_of_the_page_is_dropped_while_the_back_of_the_person_is_pending() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, requests) = page_server();
    let webview = web_view_showing(&servo_test, &url.join("/a").unwrap());
    webview.load(slow.url("/b"));
    answer_page(&servo_test, &slow, "/b", 1);
    wait_for_page(&servo_test, &webview, &slow.url("/b"));
    let third = url.join("/c").unwrap();
    webview.load(third.clone());
    wait_for_page(&servo_test, &webview, &third);
    add_a_pending_frame_traversal(&servo_test, &webview, &slow, &url, &requests);

    webview.go_back(1);
    slow.wait_for_requests(&servo_test, "/b", 2);
    run_script(&servo_test, &webview, "history.back()");
    spin_a_while(&servo_test);
    answer_page(&servo_test, &slow, "/b", 2);
    spin_a_while(&servo_test);
    wait_for_page(&servo_test, &webview, &slow.url("/b"));
    server.close();
}

/// A second `history.back()` of a page waits behind the traversal of a frame. The person types an
/// address: the waiting call goes with the page that made it, and is not carried out on the typed
/// page once that has arrived.
#[test]
fn test_typed_load_drops_a_waiting_call_of_the_page() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, requests) = page_server();
    let typed = url.join("/d").unwrap();
    let webview = web_view_with_a_pending_frame_traversal(&servo_test, &slow, &url, &requests);

    run_script(&servo_test, &webview, "history.back()");
    spin_a_while(&servo_test);
    webview.load(typed.clone());
    wait_for_page(&servo_test, &webview, &typed);
    slow.answer("/f1", "<!DOCTYPE html><title>f1</title>");
    spin_a_while(&servo_test);
    wait_for_page(&servo_test, &webview, &typed);
    server.close();
}

/// A typed address waits for its server while a traversal of a frame waits too. A call of the
/// page that is left is not carried out after the typed page has arrived.
#[test]
fn test_call_of_the_page_is_dropped_while_a_typed_load_is_pending() {
    let servo_test = servo_test_without_kept_documents();
    let slow = HeldServer::new();
    let (server, url, requests) = page_server();
    let webview = web_view_with_a_pending_frame_traversal(&servo_test, &slow, &url, &requests);
    let typed = slow.url("/typed");

    webview.load(typed.clone());
    slow.wait_for_requests(&servo_test, "/typed", 1);
    run_script(&servo_test, &webview, "history.back()");
    spin_a_while(&servo_test);
    slow.answer("/typed", "<!DOCTYPE html><title>typed</title>");
    spin_a_while(&servo_test);
    wait_for_page(&servo_test, &webview, &typed);
    server.close();
}

/// A server that takes one request, sends `answer` and then nothing. It tells of the request,
/// and of the end of its connection.
fn server_that_stops_after(answer: String) -> (String, Receiver<()>, Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let (asked, was_asked) = channel();
    let (ended, has_ended) = channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        read_head(&stream);
        let _ = stream.write_all(answer.as_bytes());
        let _ = asked.send(());
        let mut bytes = [0; 4096];
        while matches!(stream.read(&mut bytes), Ok(read) if read > 0) {}
        let _ = ended.send(());
    });
    (url, was_asked, has_ended)
}

/// Open `page`, wait for the request to a server that stops, close the tab, and wait for the
/// end of that connection.
fn close_a_tab_and_wait_for_the_end(page: &str, was_asked: Receiver<()>, has_ended: Receiver<()>) {
    let servo_test = ServoTest::new();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(Url::parse(page).unwrap())
        .build();
    wait_for_signal(&servo_test, &was_asked, "the request");
    // Time for what was answered to reach the page.
    spin_a_while(&servo_test);
    assert!(has_ended.try_recv().is_err(), "ended under an open page");
    drop(webview);
    wait_for_signal(&servo_test, &has_ended, "the end of the connection");
}

/// The frame has its document, and the rest of the page never comes (#743).
#[test]
fn test_closing_a_webview_ends_a_frame_whose_page_never_ends() {
    let (url, was_asked, has_ended) = server_that_stops_after(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 1000\r\n\r\n<p>start"
            .to_owned(),
    );
    close_a_tab_and_wait_for_the_end(
        &format!("data:text/html,<iframe src='{url}'></iframe>"),
        was_asked,
        has_ended,
    );
}

/// The page is held by a script that never comes, so only what the parser reads ahead asks for
/// the image (#743).
#[test]
fn test_closing_a_webview_ends_what_the_parser_read_ahead() {
    let (script, _script_asked, _script_ended) = server_that_stops_after(String::new());
    let (image, was_asked, has_ended) = server_that_stops_after(String::new());
    let body = format!("<script src='{script}'></script><img src='{image}'>");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let page = format!("http://{}/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        read_head(&stream);
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        );
    });
    close_a_tab_and_wait_for_the_end(&page, was_asked, has_ended);
}

/// Nothing in the page's scripts can cancel the load of a web font (#743).
#[test]
fn test_closing_a_webview_ends_the_load_of_a_web_font() {
    let (font, was_asked, has_ended) = server_that_stops_after(String::new());
    close_a_tab_and_wait_for_the_end(
        &format!(
            "data:text/html,<style>@font-face{{font-family:x;src:url('{font}')}}</style>\
             <p style='font-family:x'>text</p>"
        ),
        was_asked,
        has_ended,
    );
}

/// A navigation follows a redirect with a new request. The first one is ended, also under an
/// open tab: its body may never come. The new one still has the body of the `POST` (#743).
#[test]
fn test_a_followed_redirect_of_a_navigation_is_ended() {
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    let location = format!("http://{}/", target.local_addr().unwrap());
    let (arrived, has_arrived) = channel();
    std::thread::spawn(move || {
        let (stream, _) = target.accept().unwrap();
        let mut reader = BufReader::new(&stream);
        let (mut head, mut length) = (String::new(), 0);
        loop {
            let mut line = String::new();
            if !reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            head.push_str(&line);
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let _ = (&stream).write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 5\r\n\r\n<p>ok",
        );
        let _ = arrived.send((head, body));
    });
    let (url, _was_asked, has_ended) = server_that_stops_after(format!(
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 100\r\n\r\n"
    ));

    let servo_test = ServoTest::new();
    let page = format!(
        "data:text/html,<form method=post action='{url}'><input name=a value=b></form>\
         <script>document.forms[0].submit()</script>"
    );
    let _webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(Url::parse(&page).unwrap())
        .build();
    let request = RefCell::new(None);
    spin_for(&servo_test, "the redirect to be followed", || {
        if let Ok(arrived) = has_arrived.try_recv() {
            *request.borrow_mut() = Some(arrived);
        }
        request.borrow().is_some()
    });
    let (head, body) = request.into_inner().unwrap();
    assert!(head.starts_with("POST "), "{head}");
    assert_eq!(body, b"a=b");
    wait_for_signal(&servo_test, &has_ended, "the end of the 307's connection");
}

/// A redirect that cannot be followed ends the load, and its connection is ended too, also
/// under an open tab: its body may never come (#1335).
#[test]
fn test_a_redirect_of_a_navigation_that_cannot_be_followed_is_ended() {
    let (url, was_asked, has_ended) = server_that_stops_after(
        "HTTP/1.1 302 Found\r\nLocation: ftp://example.test/\r\nContent-Length: 100\r\n\r\n"
            .to_owned(),
    );
    let servo_test = ServoTest::new();
    let _webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(Url::parse(&url).unwrap())
        .build();
    wait_for_signal(&servo_test, &was_asked, "the request");
    wait_for_signal(
        &servo_test,
        &has_ended,
        "the end of the redirect's connection",
    );
}

/// A dedicated worker that a shared worker started lives on for the other pages of the shared
/// worker, so its web fonts are not ended with the page that the shared worker came from (#743).
#[test]
fn test_a_web_font_of_a_shared_workers_worker_outlives_the_first_page() {
    let fonts = TcpListener::bind("127.0.0.1:0").unwrap();
    let font = format!("http://{}/", fonts.local_addr().unwrap());
    let (asked, was_asked) = channel();
    let (answer, may_answer) = channel::<()>();
    let (ended, has_ended) = channel();
    std::thread::spawn(move || {
        let (mut stream, _) = fonts.accept().unwrap();
        read_head(&stream);
        let _ = asked.send(());
        let mut reader = stream.try_clone().unwrap();
        std::thread::spawn(move || {
            let mut bytes = [0; 4096];
            while matches!(reader.read(&mut bytes), Ok(read) if read > 0) {}
            let _ = ended.send(());
        });
        let _ = may_answer.recv();
        let font = include_bytes!("../../../tests/wpt/tests/fonts/Ahem.ttf");
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: font/ttf\r\nAccess-Control-Allow-Origin: *\r\n\
             Content-Length: {}\r\n\r\n",
            font.len()
        );
        let _ = stream.write_all(font);
    });

    // Built before the server, which would otherwise start the network runtime first and leave
    // none for Servo to start.
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_fontface_enabled = true;
        builder.preferences(preferences)
    });
    let (loaded, has_loaded) = channel();
    let loaded = Mutex::new(loaded);
    let (_server, url) = make_server(move |request, response| {
        let (content_type, body) = match request.uri().path() {
            "/shared.js" => (
                "text/javascript",
                "new Worker('/dedicated.js'); onconnect = e => e.ports[0].postMessage('here');"
                    .to_owned(),
            ),
            "/dedicated.js" => (
                "text/javascript",
                format!(
                    "new FontFace('x', 'url({font})').load()\
                     .then(() => fetch('/loaded'), () => fetch('/failed'));"
                ),
            ),
            path @ ("/loaded" | "/failed") => {
                let _ = loaded.lock().unwrap().send(path.to_owned());
                ("text/plain", String::new())
            },
            _ => (
                "text/html",
                "<!DOCTYPE html><script>new SharedWorker('/shared.js').port.onmessage = \
                 e => document.title = e.data;</script>"
                    .to_owned(),
            ),
        };
        response.headers_mut().insert(
            http::header::CONTENT_TYPE,
            HeaderValue::from_static(content_type),
        );
        *response.body_mut() = make_body(body.into_bytes());
    });
    let url = url.url().into_url();

    let open = || {
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .url(url.clone())
            .build()
    };
    let first = open();
    wait_for_signal(&servo_test, &was_asked, "the font request");
    let second = open();
    spin_for(&servo_test, "the second page at the shared worker", || {
        second.page_title().as_deref() == Some("here")
    });
    drop(first);
    spin_a_while(&servo_test);
    assert!(has_ended.try_recv().is_err(), "ended with the first page");

    answer.send(()).unwrap();
    let path = RefCell::new(None);
    spin_for(&servo_test, "the load of the font", || {
        if let Ok(loaded) = has_loaded.try_recv() {
            *path.borrow_mut() = Some(loaded);
        }
        path.borrow().is_some()
    });
    assert_eq!(path.into_inner().as_deref(), Some("/loaded"));
}

/// The web fonts of a shared worker, and of its workers, belong to no page. Their loads end
/// with the shared worker, which gives their connections back (#1141).
#[test]
fn test_the_web_font_loads_of_a_shared_worker_end_with_it() {
    let (own_font, own_asked, own_ended) = server_that_stops_after(String::new());
    let (its_workers_font, its_workers_asked, its_workers_ended) =
        server_that_stops_after(String::new());

    // Built before the server, which would otherwise start the network runtime first and leave
    // none for Servo to start.
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_fontface_enabled = true;
        builder.preferences(preferences)
    });
    let (_server, url) = make_server(move |request, response| {
        let (content_type, body) = match request.uri().path() {
            "/shared.js" => (
                "text/javascript",
                format!(
                    "new Worker('/dedicated.js'); new FontFace('x', 'url({own_font})').load();"
                ),
            ),
            "/dedicated.js" => (
                "text/javascript",
                format!("new FontFace('y', 'url({its_workers_font})').load();"),
            ),
            _ => (
                "text/html",
                "<!DOCTYPE html><script>new SharedWorker('/shared.js')</script>".to_owned(),
            ),
        };
        response.headers_mut().insert(
            http::header::CONTENT_TYPE,
            HeaderValue::from_static(content_type),
        );
        *response.body_mut() = make_body(body.into_bytes());
    });

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(url.url().into_url())
        .build();
    wait_for_signal(&servo_test, &own_asked, "the shared worker's font request");
    wait_for_signal(
        &servo_test,
        &its_workers_asked,
        "the font request of the shared worker's worker",
    );
    // The shared worker ends a few seconds after its last page.
    drop(webview);
    wait_for_signal(
        &servo_test,
        &own_ended,
        "the end of the shared worker's font load",
    );
    wait_for_signal(
        &servo_test,
        &its_workers_ended,
        "the end of the font load of the shared worker's worker",
    );
}

#[test]
fn test_the_picture_follows_the_page_zoom() {
    crate::common::assert_the_picture_follows_the_page_zoom(&ServoTest::new());
}

/// A reload is a new document, though the load status need not say "started" for it, and so
/// is a page from the history that is shown again (issue #1306).
#[test]
fn test_a_reload_is_announced_as_one_new_document() {
    let servo_test = ServoTest::new();
    let (server, url, _) = page_server();
    let first = url.join("/a").unwrap();
    let second = url.join("/c").unwrap();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(first.clone())
        .build();
    wait_for_page(&servo_test, &webview, &first);
    spin_a_while(&servo_test);
    assert_eq!(delegate.new_documents.get(), 1);

    webview.reload();
    spin_for(&servo_test, "the reloaded page", || {
        delegate.new_documents.get() == 2
    });
    wait_for_page(&servo_test, &webview, &first);
    spin_a_while(&servo_test);
    assert_eq!(delegate.new_documents.get(), 2);

    webview.load(second.clone());
    wait_for_page(&servo_test, &webview, &second);
    webview.go_back(1);
    wait_for_page(&servo_test, &webview, &first);
    spin_a_while(&servo_test);
    assert_eq!(delegate.new_documents.get(), 4);
    server.close();
}

/// The tab goes on before the body of its page has come: the load status never left "started",
/// and there are two documents (issue #1306).
#[test]
fn test_two_documents_of_one_host_in_a_row_are_both_announced() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(slow.url("/a"))
        .build();
    let start = format!(
        "<!DOCTYPE html><html><head><title>held</title></head>{}",
        "<!-- held -->".repeat(200)
    );
    slow.wait_for_requests(&servo_test, "/a", 1);
    slow.answer_headers("/a", start.len() + 100);
    slow.send_part("/a", &start);
    spin_for(&servo_test, "the title of the held page", || {
        webview.page_title().as_deref() == Some("held")
    });
    // Not by a script of the page: its navigation ends the parser, which makes a body.
    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);
    spin_a_while(&servo_test);
    assert_eq!(delegate.new_documents.get(), 1);
    assert_eq!(webview.load_status(), LoadStatus::Started);

    answer_page(&servo_test, &slow, "/b", 1);
    wait_for_page(&servo_test, &webview, &slow.url("/b"));
    spin_a_while(&servo_test);
    assert_eq!(delegate.new_documents.get(), 2);
}

/// What the embedder is told, in the order that it is told it.
#[derive(Default)]
struct Told(RefCell<Vec<String>>, RefCell<Vec<Option<PipelineId>>>);

impl WebViewDelegate for Told {
    fn notify_new_document(&self, _webview: WebView, document: PipelineId) {
        self.0.borrow_mut().push("new document".to_owned());
        self.1.borrow_mut().push(Some(document));
    }

    fn load_web_resource(&self, _webview: WebView, load: servo::WebResourceLoad) {
        self.0
            .borrow_mut()
            .push(load.request().url.path().to_owned());
        self.1.borrow_mut().push(load.request().pipeline_id);
    }
}

/// A new document is announced before what it asks for, also when the embedder comes to hear of
/// both at once: else what is counted for it is thrown away as the old document's (issue #1306).
#[test]
fn test_a_new_document_is_announced_before_its_requests() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let told = Rc::new(Told::default());
    let _webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(told.clone())
        .url(slow.url("/a"))
        .build();
    let images: String = (0..8).map(|i| format!("<img src='/{i}'>")).collect();
    slow.wait_for_requests(&servo_test, "/a", 1);
    told.0.borrow_mut().clear();
    told.1.borrow_mut().clear();
    slow.answer("/a", &format!("<!DOCTYPE html>{images}"));
    // Nothing is heard meanwhile, so that all of it waits.
    std::thread::sleep(Duration::from_secs(3));
    spin_for(&servo_test, "a request of the page", || {
        told.0.borrow().iter().any(|what| what == "/0")
    });
    assert_eq!(
        told.0.borrow().first().map(String::as_str),
        Some("new document")
    );
    // The request names the document that was announced, which is how the embedder can tell
    // its requests from those of the document before.
    let named = told.1.borrow();
    assert!(named[0].is_some());
    assert!(
        named.iter().all(|document| *document == named[0]),
        "{named:?}"
    );
}

/// A page's script that puts a new body into its document.
const NEW_BODY: &str = "document.documentElement.appendChild(document.createElement('body'))";

/// A new body in a page that has loaded starts no load (issue #1306).
#[test]
fn test_a_new_body_does_not_make_a_loaded_page_load_again() {
    let servo_test = ServoTest::new();
    let (server, url, _) = page_server();
    let webview = web_view_showing(&servo_test, &url.join("/a").unwrap());

    run_script(&servo_test, &webview, NEW_BODY);
    spin_a_while(&servo_test);
    assert_eq!(webview.load_status(), LoadStatus::Complete);
    server.close();
}

/// Nor in a page that was stopped before its body came (issue #1306).
#[test]
fn test_a_new_body_does_not_make_a_stopped_page_load_again() {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();
    let webview = web_view_showing(&servo_test, &url.join("/a").unwrap());
    let start = format!(
        "<!DOCTYPE html><html><head><title>held</title></head>{}",
        "<!-- held -->".repeat(200)
    );
    webview.load(slow.url("/b"));
    slow.wait_for_requests(&servo_test, "/b", 1);
    slow.answer_headers("/b", start.len() + 100);
    slow.send_part("/b", &start);
    // The page says its title itself, so that may arrive before the engine has said that the
    // page has taken the place of the one shown (issue #2867). The new address comes after it.
    spin_for(&servo_test, "the held page", || {
        webview.url() == Some(slow.url("/b")) && webview.page_title().as_deref() == Some("held")
    });
    assert_eq!(webview.load_status(), LoadStatus::Started);

    webview.stop();
    // The engine has ended the load too, not only the tab.
    spin_a_while(&servo_test);
    assert_eq!(webview.load_status(), LoadStatus::Stopped);
    run_script(&servo_test, &webview, NEW_BODY);
    spin_a_while(&servo_test);
    assert_eq!(webview.load_status(), LoadStatus::Stopped);
    server.close();
}

/// When a window that waits for `/no-content` is sent to `/next` (issue #1944).
#[derive(Clone, Copy, PartialEq)]
enum SentOn {
    /// In the same script, while the embedder has not said whether `/no-content` may be loaded.
    BeforeTheEmbedderAnswers,
    /// While the server has not answered `/no-content`.
    BeforeTheNoContent,
    /// Once the 204 has arrived.
    AfterTheNoContent,
}

/// A delegate for a page that opens a window: it keeps the window, and can keep back the answer
/// about one address.
struct Opener {
    rendering_context: Rc<dyn RenderingContext>,
    window: RefCell<Option<WebView>>,
    /// The path of the address whose answer is kept back.
    hold: Option<&'static str>,
    held: RefCell<Option<NavigationRequest>>,
    /// The paths of the addresses that were asked about.
    asked: RefCell<Vec<String>>,
}

impl Opener {
    fn new(servo_test: &ServoTest, hold: Option<&'static str>) -> Rc<Self> {
        Rc::new(Self {
            rendering_context: servo_test.rendering_context.clone(),
            window: Default::default(),
            hold,
            held: Default::default(),
            asked: Default::default(),
        })
    }
}

impl WebViewDelegate for Opener {
    fn request_create_new(&self, parent_webview: WebView, request: CreateNewWebViewRequest) {
        let webview = request
            .builder(self.rendering_context.clone())
            .delegate(parent_webview.delegate())
            .build();
        self.window.borrow_mut().replace(webview);
    }

    fn request_navigation(&self, _webview: WebView, request: NavigationRequest) {
        self.asked.borrow_mut().push(request.url.path().into());
        if self.hold == Some(request.url.path()) {
            self.held.borrow_mut().replace(request);
        } else {
            request.allow();
        }
    }
}

/// A page opens a window whose address is answered with 204, so that the window stays on its
/// first empty document, and sends it to another address, which has to load there.
fn a_window_without_content_is_sent_on(when: SentOn) {
    let servo_test = ServoTest::new();
    let slow = HeldServer::new();
    let (server, url, _) = page_server();

    let delegate = Opener::new(
        &servo_test,
        (when == SentOn::BeforeTheEmbedderAnswers).then_some("/no-content"),
    );
    let first = url.join("/opener").unwrap();
    let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(first.clone())
        .build();
    wait_for_page(&servo_test, &opener, &first);

    let open = format!("window.w = window.open('{}')", slow.url("/no-content"));
    let send_on = format!("window.w.location.assign('{}')", slow.url("/next"));
    if when == SentOn::BeforeTheEmbedderAnswers {
        run_script(&servo_test, &opener, &format!("{open}; {send_on}"));
    } else {
        run_script(&servo_test, &opener, &open);
        slow.wait_for_requests(&servo_test, "/no-content", 1);
        if when == SentOn::AfterTheNoContent {
            slow.answer_no_content("/no-content");
            let window = delegate.window.borrow().clone().unwrap();
            spin_for(&servo_test, "the end of the load without content", || {
                window.pending_load_url().is_none()
            });
            spin_a_while(&servo_test);
        }
        run_script(&servo_test, &opener, &send_on);
    }

    slow.wait_for_requests(&servo_test, "/next", 1);
    // The answers for the address that was given up come late, and change nothing.
    delegate.held.borrow_mut().take();
    slow.answer_no_content("/no-content");
    slow.answer("/next", "<!DOCTYPE html><title>next</title>");

    let window = delegate.window.borrow().clone().unwrap();
    wait_for_page(&servo_test, &window, &slow.url("/next"));
    assert_eq!(
        shown_and_history_length(&servo_test, &window),
        ("/next".to_owned(), 1.0)
    );

    // Ensure that the window's WebView is released before the end of the test.
    delegate.window.borrow_mut().take();
    server.close();
}

#[test]
fn test_a_window_is_sent_on_before_the_embedder_has_answered() {
    a_window_without_content_is_sent_on(SentOn::BeforeTheEmbedderAnswers);
}

#[test]
fn test_a_window_is_sent_on_before_its_204_arrives() {
    a_window_without_content_is_sent_on(SentOn::BeforeTheNoContent);
}

#[test]
fn test_a_window_is_sent_on_after_its_204_has_arrived() {
    a_window_without_content_is_sent_on(SentOn::AfterTheNoContent);
}

/// What another page asked for stays: a window's own request does not take the place of one
/// that its opener made and the embedder has not answered (issue #1944).
#[test]
fn test_a_window_does_not_replace_what_its_opener_asked_for() {
    let servo_test = ServoTest::new();
    let (server, url, _) = page_server();

    let delegate = Opener::new(&servo_test, Some("/a"));
    let first = url.join("/opener").unwrap();
    let opener = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(first.clone())
        .build();
    wait_for_page(&servo_test, &opener, &first);
    run_script(&servo_test, &opener, "window.w = window.open('/window')");
    let window = delegate.window.borrow().clone().unwrap();
    wait_for_page(&servo_test, &window, &url.join("/window").unwrap());

    run_script(&servo_test, &opener, "window.w.location.assign('/a')");
    spin_for(&servo_test, "the question about /a", || {
        delegate.held.borrow().is_some()
    });
    run_script(&servo_test, &window, "location.assign('/b')");
    spin_a_while(&servo_test);
    assert!(!delegate.asked.borrow().iter().any(|path| path == "/b"));

    delegate.held.borrow_mut().take().unwrap().allow();
    wait_for_page(&servo_test, &window, &url.join("/a").unwrap());

    delegate.window.borrow_mut().take();
    server.close();
}
