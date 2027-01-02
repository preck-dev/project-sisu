/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#[allow(dead_code)] // Used by some test programs and not others
pub mod slow_upload;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use embedder_traits::EventLoopWaker;
use paint_api::rendering_context::{RenderingContext, SoftwareRenderingContext};
use servo::{
    ClipboardDelegate, ConsoleLogLevel, DeviceIntRect, EmbedderControl, InputEvent, InputEventId,
    InputEventResult, JSValue, JavaScriptEvaluationError, LoadStatus, MouseButton,
    MouseButtonAction, MouseButtonEvent, MouseMoveEvent, PipelineId, Preferences, Servo,
    ServoBuilder, SimpleDialog, StringRequest, WebView, WebViewBuilder, WebViewDelegate,
};
use webrender_api::units::DevicePoint;

pub struct ServoTest {
    pub servo: Servo,
    pub rendering_context: Rc<dyn RenderingContext>,
    /// When set, the waits of [`ServoTest::spin_for`] fail after this time and say what did not come.
    deadline: Cell<Option<Instant>>,
}

impl ServoTest {
    #[allow(dead_code)] // Used by some tests and not others
    pub(crate) fn new() -> Self {
        Self::new_with_builder(|builder| builder)
    }

    pub(crate) fn new_with_builder<F>(customize: F) -> Self
    where
        F: FnOnce(ServoBuilder) -> ServoBuilder,
    {
        let rendering_context = Rc::new(
            SoftwareRenderingContext::new(PhysicalSize {
                width: 500,
                height: 500,
            })
            .expect("Could not create SoftwareRenderingContext"),
        );
        assert!(rendering_context.make_current().is_ok());

        #[derive(Clone)]
        struct EventLoopWakerImpl(Arc<AtomicBool>);
        impl EventLoopWaker for EventLoopWakerImpl {
            fn clone_box(&self) -> Box<dyn EventLoopWaker> {
                Box::new(self.clone())
            }

            fn wake(&self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }

        let user_event_triggered = Arc::new(AtomicBool::new(false));
        // Set the proxy to null as the tests will all be on localhost, hence, proxy might interfere.
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();

        let builder = ServoBuilder::default()
            .preferences(preferences)
            .event_loop_waker(Box::new(EventLoopWakerImpl(user_event_triggered)));
        let builder = customize(builder);
        Self {
            servo: builder.build(),
            rendering_context,
            deadline: Cell::new(None),
        }
    }

    pub fn servo(&self) -> &Servo {
        &self.servo
    }

    /// Fail every wait of this test that is not over `after` from now. Without it, a wait for
    /// something that never comes ends only at the time limit of the test runner, which does not
    /// say what was waited for.
    #[allow(dead_code)] // Used by some tests and not others
    pub(crate) fn set_deadline(&self, after: Duration) {
        self.deadline.set(Some(Instant::now() + after));
    }

    /// Spin the Servo event loop until the provided callback returns `false`.
    #[allow(dead_code)] // Used by some tests and not others
    pub fn spin(&self, callback: impl Fn() -> bool) {
        self.spin_for(|| "a condition".to_owned(), callback);
    }

    /// Like [`ServoTest::spin`], but `what` names what is waited for if the deadline passes.
    pub fn spin_for(&self, what: impl Fn() -> String, callback: impl Fn() -> bool) {
        while callback() {
            if self
                .deadline
                .get()
                .is_some_and(|deadline| Instant::now() >= deadline)
            {
                panic!("The deadline passed while waiting for {}", what());
            }
            self.servo.spin_event_loop();
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[derive(Default)]
pub(crate) struct WebViewDelegateImpl {
    pub(crate) url_changed: Cell<bool>,
    /// Every page title reported, in order.
    pub(crate) titles: RefCell<Vec<Option<String>>>,
    /// How often a new icon was reported.
    pub(crate) favicon_changes: Cell<usize>,
    pub(crate) cursor_changed: Cell<bool>,
    pub(crate) new_frame_ready: Cell<bool>,
    pub(crate) new_frames: Cell<usize>,
    pub(crate) load_status_changed: Cell<bool>,
    /// Every load status reported, in order.
    pub(crate) load_statuses: RefCell<Vec<LoadStatus>>,
    pub(crate) controls_shown: RefCell<Vec<EmbedderControl>>,
    pub(crate) active_dialog: RefCell<Option<SimpleDialog>>,
    pub(crate) number_of_controls_shown: Cell<usize>,
    pub(crate) number_of_controls_hidden: Cell<usize>,
    pub(crate) last_accesskit_tree_updates: RefCell<Vec<accesskit::TreeUpdate>>,
    pub(crate) console_messages: RefCell<Vec<(ConsoleLogLevel, String)>>,
    pub(crate) fullscreen: Cell<bool>,
    pub(crate) crashes: Cell<usize>,
    pub(crate) new_documents: Cell<usize>,
    pub(crate) input_event_result: RefCell<Option<InputEventResult>>,
    pub(crate) input_events_handled: Cell<usize>,
    /// The addresses that a navigation was asked for.
    pub(crate) navigations: RefCell<Vec<url::Url>>,
    pub(crate) deny_navigations: Cell<bool>,
    pub(crate) middle_presses: Cell<usize>,
    /// The press that the last of those named.
    pub(crate) middle_press: Cell<Option<InputEventId>>,
    /// Each link with the address of the document that holds it.
    pub(crate) middle_links: RefCell<Vec<(url::Url, url::Url)>>,
}

#[allow(dead_code)] // Used by some tests and not others
impl WebViewDelegateImpl {
    pub(crate) fn reset(&self) {
        self.url_changed.set(false);
        self.titles.borrow_mut().clear();
        self.favicon_changes.set(0);
        self.cursor_changed.set(false);
        self.new_frame_ready.set(false);
        self.new_frames.set(0);
        self.load_status_changed.set(false);
        self.load_statuses.borrow_mut().clear();
        self.controls_shown.borrow_mut().clear();
        *self.active_dialog.borrow_mut() = None;
        self.number_of_controls_shown.set(0);
        self.number_of_controls_hidden.set(0);
        self.last_accesskit_tree_updates.borrow_mut().clear();
        self.console_messages.borrow_mut().clear();
        self.fullscreen.set(false);
        self.crashes.set(0);
        self.new_documents.set(0);
        *self.input_event_result.borrow_mut() = None;
        self.input_events_handled.set(0);
        self.navigations.borrow_mut().clear();
        self.deny_navigations.set(false);
        self.middle_presses.set(0);
        self.middle_press.set(None);
        self.middle_links.borrow_mut().clear();
    }

    pub fn last_embedder_control_rect(&self) -> DeviceIntRect {
        self.controls_shown
            .borrow()
            .last()
            .map(|control| match control {
                EmbedderControl::SelectElement(select_element) => select_element.position(),
                EmbedderControl::ColorPicker(color_picker) => color_picker.position(),
                EmbedderControl::FilePicker(..) => Default::default(),
                EmbedderControl::InputMethod(input_method_control) => {
                    input_method_control.position()
                },
                EmbedderControl::SimpleDialog(..) => Default::default(),
                EmbedderControl::ContextMenu(context_menu) => context_menu.position(),
                EmbedderControl::Tooltip(..) => Default::default(),
            })
            .unwrap_or_default()
    }
}

impl WebViewDelegate for WebViewDelegateImpl {
    fn request_navigation(&self, _webview: WebView, request: servo::NavigationRequest) {
        self.navigations.borrow_mut().push(request.url.clone());
        if self.deny_navigations.get() {
            request.deny();
        } else {
            request.allow();
        }
    }

    fn notify_unused_middle_press(&self, _webview: WebView, press: InputEventId) {
        self.middle_press.set(Some(press));
        self.middle_presses.set(self.middle_presses.get() + 1);
    }

    fn notify_middle_clicked_link(
        &self,
        _webview: WebView,
        url: url::Url,
        document_url: url::Url,
        _link: servo::LinkLoad,
    ) {
        self.middle_links.borrow_mut().push((url, document_url));
    }

    fn notify_url_changed(&self, _webview: servo::WebView, _url: url::Url) {
        self.url_changed.set(true);
    }

    fn notify_page_title_changed(&self, _webview: WebView, title: Option<String>) {
        self.titles.borrow_mut().push(title);
    }

    fn notify_favicon_changed(&self, _webview: WebView) {
        self.favicon_changes.set(self.favicon_changes.get() + 1);
    }

    fn notify_cursor_changed(&self, _webview: WebView, _: servo::Cursor) {
        self.cursor_changed.set(true);
    }

    fn notify_new_frame_ready(&self, webview: WebView) {
        self.new_frame_ready.set(true);
        self.new_frames.set(self.new_frames.get() + 1);
        webview.paint();
    }

    fn notify_new_document(&self, _webview: WebView, _document: PipelineId) {
        self.new_documents.set(self.new_documents.get() + 1);
    }

    fn notify_load_status_changed(&self, _webview: WebView, status: LoadStatus) {
        if matches!(status, LoadStatus::Complete | LoadStatus::Stopped) {
            self.load_status_changed.set(true);
        }
        self.load_statuses.borrow_mut().push(status);
    }

    fn show_embedder_control(&self, _: WebView, embedder_control: EmbedderControl) {
        if let EmbedderControl::SimpleDialog(simple_dialog) = embedder_control {
            let previous_dialog = self.active_dialog.borrow_mut().replace(simple_dialog);
            assert!(previous_dialog.is_none());
            return;
        }
        // Even if not used, controls must be stored so that they do not automatically reply
        // when dropped.
        self.controls_shown.borrow_mut().push(embedder_control);

        self.number_of_controls_shown
            .set(self.number_of_controls_shown.get() + 1);
    }

    fn hide_embedder_control(&self, _webview: WebView, _control_id: servo::EmbedderControlId) {
        self.number_of_controls_hidden
            .set(self.number_of_controls_hidden.get() + 1);
    }

    fn notify_accessibility_tree_update(
        &self,
        _webview: WebView,
        tree_update: accesskit::TreeUpdate,
    ) {
        self.last_accesskit_tree_updates
            .borrow_mut()
            .push(tree_update);
    }

    fn show_console_message(&self, _webview: WebView, level: ConsoleLogLevel, message: String) {
        self.console_messages.borrow_mut().push((level, message));
    }

    fn notify_fullscreen_state_changed(&self, _webview: WebView, fullscreen: bool) {
        self.fullscreen.set(fullscreen);
    }

    fn notify_crashed(&self, _webview: WebView, _reason: String, _backtrace: Option<String>) {
        self.crashes.set(self.crashes.get() + 1);
    }

    fn notify_input_event_handled(
        &self,
        _webview: WebView,
        _event_id: InputEventId,
        result: InputEventResult,
    ) {
        *self.input_event_result.borrow_mut() = Some(result);
        self.input_events_handled
            .set(self.input_events_handled.get() + 1);
    }
}

// Used by some unit tests only. Since they compile into different binaries,
// it will be flagged as unused for certain unit tests.
#[allow(dead_code)]
pub(crate) fn click_at_point(webview: &WebView, point: DevicePoint, button: MouseButton) {
    let point = point.into();
    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(point)));
    webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
        MouseButtonAction::Down,
        button,
        point,
    )));
    webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
        MouseButtonAction::Up,
        button,
        point,
    )));
}

// Used by some unit tests only. Since they compile into different binaries,
// it will be flagged as unused for certain unit tests.
#[allow(dead_code)]
pub(crate) fn evaluate_javascript(
    servo_test: &ServoTest,
    webview: WebView,
    script: impl ToString,
) -> Result<JSValue, JavaScriptEvaluationError> {
    servo_test.spin_for(
        || "the page to finish loading, before a script".to_owned(),
        || {
            !matches!(
                webview.load_status(),
                LoadStatus::Complete | LoadStatus::Stopped,
            )
        },
    );

    let saved_result = Rc::new(RefCell::new(None));
    let callback_result = saved_result.clone();
    webview.evaluate_javascript(script, move |result| {
        *callback_result.borrow_mut() = Some(result)
    });

    servo_test.spin_for(
        || "the result of a script".to_owned(),
        || saved_result.borrow().is_none(),
    );

    (*saved_result.borrow())
        .clone()
        .expect("Should have waited until value available")
}

// Used by some unit tests only. Since they compile into different binaries,
// it will be flagged as unused for certain unit tests.
#[allow(dead_code)]
pub(crate) fn show_webview_and_wait_for_rendering_to_be_ready(
    servo_test: &ServoTest,
    webview: &WebView,
    delegate: &Rc<WebViewDelegateImpl>,
) {
    servo_test.spin_for(
        || "the page to finish loading".to_owned(),
        || {
            !matches!(
                webview.load_status(),
                LoadStatus::Complete | LoadStatus::Stopped,
            )
        },
    );

    delegate.reset();

    // Trigger a change to the display of the document, so that we get at least one
    // new frame after load is complete.
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "requestAnimationFrame(() => { \
           document.body.style.background = 'red'; \
           document.body.style.background = 'green'; \
        });",
    );

    // Wait for at least one frame after the load completes.
    servo_test.spin_for(
        || "a new frame after the load".to_owned(),
        || !delegate.new_frame_ready.get(),
    );
}

/// Wait for the WebRender scene to reflect the current state of the WebView
/// by triggering a screenshot, waiting for it to be ready, and then throwing
/// away the results.
// Used by some unit tests only. Since they compile into different binaries,
// it will be flagged as unused for certain unit tests.
#[allow(dead_code)]
pub fn wait_for_webview_scene_to_be_up_to_date(servo_test: &ServoTest, webview: &WebView) {
    let waiting = Rc::new(Cell::new(true));
    let callback_waiting = waiting.clone();
    webview.take_screenshot(None, move |result| {
        assert!(result.is_ok());
        callback_waiting.set(false);
    });
    servo_test.spin_for(
        || "the screen to show the current page".to_owned(),
        move || waiting.get(),
    );
}

#[allow(dead_code)] // Used by some tests and not others
#[derive(Default)]
pub(crate) struct SimpleClipboardDelegate {
    data: RefCell<String>,
}

impl SimpleClipboardDelegate {
    #[allow(dead_code)] // Used by some tests and not others
    pub(crate) fn data(&self) -> String {
        self.data.borrow().clone()
    }
}

impl ClipboardDelegate for SimpleClipboardDelegate {
    fn clear(&self, _webview: WebView) {
        *self.data.borrow_mut() = String::new();
    }

    fn get_text(&self, _webview: WebView, request: StringRequest) {
        request.success(self.data.borrow_mut().clone());
    }

    fn set_text(&self, _webview: WebView, new_contents: String) {
        *self.data.borrow_mut() = new_contents;
    }
}

/// A page with one green square of 50 CSS pixels on white.
#[allow(dead_code)] // Used by some tests and not others
const SQUARE_PAGE: &str = "data:text/html,<!DOCTYPE html><title>square</title>\
    <body style='margin:0;background:white'>\
    <div style='width:50px;height:50px;background:green'></div>";

/// The test of issue #1314, in one process and in several: the picture of a page follows its
/// zoom. Each picture is asked for right after the zoom is set and taken once, because a
/// screenshot waits until the page has drawn itself again.
///
/// A picture is of everything that the rendering context shows, so a test that has more than one
/// [`WebView`] has to hide the others, as a window with tabs does.
#[allow(dead_code)] // Used by some tests and not others
pub(crate) fn assert_the_picture_follows_the_page_zoom(servo_test: &ServoTest) {
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(url::Url::parse(SQUARE_PAGE).expect("A valid address"))
        .build();
    servo_test.spin_for(
        || "the page with the square".to_owned(),
        || webview.page_title().as_deref() != Some("square"),
    );

    let green_pixels = || {
        let picture = Rc::new(RefCell::new(None));
        let taken = picture.clone();
        webview.take_screenshot(None, move |result| *taken.borrow_mut() = Some(result));
        servo_test.spin_for(
            || "a picture of the page".to_owned(),
            || picture.borrow().is_none(),
        );
        picture
            .take()
            .expect("Waited for the picture")
            .expect("Should get a picture")
            .pixels()
            .filter(|pixel| pixel.0 == [0, 128, 0, 255])
            .count()
    };
    assert_eq!(green_pixels(), 50 * 50);
    webview.set_page_zoom(2.0);
    assert_eq!(green_pixels(), 100 * 100, "zoomed in");
    webview.set_page_zoom(1.0);
    assert_eq!(green_pixels(), 50 * 50, "zoomed back");
}
