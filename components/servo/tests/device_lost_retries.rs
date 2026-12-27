// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A new graphics device that cannot be had at once (#1416): it is asked for again a limited
//! number of times, then the processor draws the pages, and the embedder is told that once.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use euclid::default::Size2D as UntypedSize2D;
use image::RgbaImage;
use paint_api::rendering_context::{RenderingContext, SoftwareRenderingContext};
use servo::{ServoDelegate, ServoError, WebView, WebViewBuilder};
use surfman::{Adapter, Connection, Error, Surface, SurfaceTexture};
use url::Url;
use webrender_api::units::DeviceIntRect;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

const WITHIN: Duration = Duration::from_secs(30);

/// A software context whose new devices can be refused, which counts what it is asked for.
struct Refusing {
    inner: SoftwareRenderingContext,
    /// How many of the next [`RenderingContext::renew`] fail.
    refuse: Cell<usize>,
    /// The next WebRender made on a new device panics.
    panic_once: Cell<bool>,
    /// How many WebRenders are made before that one.
    made_before_panic: Cell<usize>,
    /// The next new device is lost while WebRender is made on it.
    lose_once: Cell<bool>,
    renewed: Cell<usize>,
    /// When each [`RenderingContext::renew`] was asked for.
    renewed_at: RefCell<Vec<Instant>>,
    in_software: Cell<usize>,
}

impl RenderingContext for Refusing {
    fn renew(&self) -> Result<(), Error> {
        self.renewed.set(self.renewed.get() + 1);
        self.renewed_at.borrow_mut().push(Instant::now());
        if self.refuse.get() > 0 {
            self.refuse.set(self.refuse.get() - 1);
            return Err(Error::Failed);
        }
        self.inner.renew()
    }
    /// The test context draws on the processor already: a new device of the same kind stands
    /// in for the one that would.
    fn renew_in_software(&self) -> Result<(), Error> {
        self.in_software.set(self.in_software.get() + 1);
        self.inner.renew()
    }
    fn prepare_for_rendering(&self) {
        if !self.is_device_lost() && self.panic_once.get() {
            match self.made_before_panic.get() {
                0 => {
                    self.panic_once.set(false);
                    panic!("the device goes again while WebRender is made");
                },
                more => self.made_before_panic.set(more - 1),
            }
        }
        if !self.is_device_lost() && self.lose_once.take() {
            self.inner.lose_for_testing();
        }
        self.inner.prepare_for_rendering()
    }
    fn read_to_image(&self, source_rectangle: DeviceIntRect) -> Option<RgbaImage> {
        self.inner.read_to_image(source_rectangle)
    }
    fn size(&self) -> PhysicalSize<u32> {
        self.inner.size()
    }
    fn resize(&self, size: PhysicalSize<u32>) {
        self.inner.resize(size)
    }
    fn present(&self) {
        self.inner.present()
    }
    fn make_current(&self) -> Result<(), Error> {
        self.inner.make_current()
    }
    fn gleam_gl_api(&self) -> Rc<dyn gleam::gl::Gl> {
        self.inner.gleam_gl_api()
    }
    fn glow_gl_api(&self) -> Arc<glow::Context> {
        self.inner.glow_gl_api()
    }
    fn create_texture(
        &self,
        surface: Surface,
    ) -> Option<(SurfaceTexture, u32, UntypedSize2D<i32>)> {
        self.inner.create_texture(surface)
    }
    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        self.inner.destroy_texture(surface_texture)
    }
    fn connection(&self) -> Option<Connection> {
        self.inner.connection()
    }
    fn adapter(&self) -> Option<Adapter> {
        self.inner.adapter()
    }
    fn is_device_lost(&self) -> bool {
        self.inner.is_device_lost()
    }
    fn make_no_context_current(&self) -> Result<(), Error> {
        self.inner.make_no_context_current()
    }
}

fn refusing() -> Rc<Refusing> {
    Rc::new(Refusing {
        inner: SoftwareRenderingContext::new(PhysicalSize::new(200, 200))
            .expect("a rendering context"),
        refuse: Cell::default(),
        panic_once: Cell::default(),
        made_before_panic: Cell::default(),
        lose_once: Cell::default(),
        renewed: Cell::default(),
        renewed_at: RefCell::default(),
        in_software: Cell::default(),
    })
}

#[derive(Default)]
struct Told {
    stopped: Cell<usize>,
    by_processor: Cell<usize>,
}

impl ServoDelegate for Told {
    fn notify_error(&self, error: ServoError) {
        match error {
            ServoError::DrawingStopped => self.stopped.set(self.stopped.get() + 1),
            ServoError::PagesDrawnByProcessor => self.by_processor.set(self.by_processor.get() + 1),
            _ => {},
        }
    }
}

fn picture(servo_test: &ServoTest, webview: &WebView) -> RgbaImage {
    let result = Rc::new(RefCell::new(None));
    let callback_result = result.clone();
    webview.take_screenshot(None, move |screenshot| {
        *callback_result.borrow_mut() = Some(screenshot);
    });
    let asked = Instant::now();
    servo_test.spin(|| result.borrow().is_none() && asked.elapsed() < WITHIN);
    result
        .take()
        .expect("no answer to a screenshot")
        .expect("a picture")
}

#[test]
fn test_a_device_that_cannot_be_had_is_asked_for_again_then_the_processor_draws() {
    let servo_test = ServoTest::new();
    let told = Rc::new(Told::default());
    servo_test.servo().set_delegate(told.clone());
    let context = refusing();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), context.clone())
        .delegate(delegate.clone())
        .url(Url::parse("data:text/html,<body style='background:teal'>Text").unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    let before = picture(&servo_test, &webview);
    // Loses the device and returns the picture that the next one gives.
    let lose = || {
        context.inner.lose_for_testing();
        webview.paint();
        picture(&servo_test, &webview)
    };

    // Twice refused: the third device draws, after a pause each time.
    context.refuse.set(2);
    let lost = Instant::now();
    assert!(lose() == before, "the picture changed");
    assert!(lost.elapsed() >= Duration::from_secs(2), "no pause");
    assert_eq!((context.renewed.get(), context.in_software.get()), (3, 0));

    // A panic while WebRender is made is one failed attempt.
    context.panic_once.set(true);
    assert!(lose() == before, "the picture changed");
    assert_eq!((context.renewed.get(), context.in_software.get()), (5, 0));
    assert_eq!(told.by_processor.get(), 0);

    // So is a new device that is lost while WebRender is made on it.
    context.lose_once.set(true);
    assert!(lose() == before, "the picture changed");
    assert_eq!((context.renewed.get(), context.in_software.get()), (7, 0));
    assert_eq!((told.stopped.get(), told.by_processor.get()), (0, 0));

    // Refused for good: three attempts, then the processor, and that is said.
    context.refuse.set(usize::MAX);
    assert!(lose() == before, "the picture changed");
    assert_eq!((context.renewed.get(), context.in_software.get()), (10, 1));
    assert_eq!(told.by_processor.get(), 1);

    // Once.
    assert!(lose() == before, "the picture changed");
    assert_eq!(context.in_software.get(), 2);
    assert_eq!(told.by_processor.get(), 1);
    assert_eq!(told.stopped.get(), 0);
}

/// The pages of two windows in one context, as after a move (#602): one loss is one count of
/// attempts, one pause and one choice of the processor for both.
#[test]
fn test_a_context_of_two_painters_is_renewed_once() {
    let servo_test = ServoTest::new();
    let told = Rc::new(Told::default());
    servo_test.servo().set_delegate(told.clone());
    let context = refusing();
    let open = |context: Rc<dyn RenderingContext>, colour: &str| {
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let page = format!("data:text/html,<body style='background:{colour}'>Text");
        let webview = WebViewBuilder::new(servo_test.servo(), context)
            .delegate(delegate.clone())
            .url(Url::parse(&page).unwrap())
            .build();
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        // The helper above paints every page green: the two must differ.
        let script = format!("document.body.style.background = '{colour}'");
        evaluate_javascript(&servo_test, webview.clone(), script).expect("the script");
        webview
    };
    let own = open(context.clone(), "teal");
    let own_before = picture(&servo_test, &own);
    own.hide();
    // A page of another window brings its painter with it.
    let moved = open(refusing(), "yellow");
    let moved_before = picture(&servo_test, &moved);
    assert_eq!(own_before.get_pixel(150, 150).0, [0, 128, 128, 255], "own");
    assert_eq!(
        moved_before.get_pixel(150, 150).0,
        [255, 255, 0, 255],
        "moved"
    );
    moved.move_to_rendering_context(context.clone());
    assert!(
        picture(&servo_test, &moved) == moved_before,
        "the page as it was moved"
    );
    // Loses the device, noticed by one painter, and looks at both pages.
    let lose = || {
        context.inner.lose_for_testing();
        moved.paint();
        assert!(
            picture(&servo_test, &moved) == moved_before,
            "the moved page"
        );
        moved.hide();
        own.show();
        assert!(picture(&servo_test, &own) == own_before, "the own page");
        own.hide();
        moved.show();
    };

    context.refuse.set(2);
    lose();
    assert_eq!((context.renewed.get(), context.in_software.get()), (3, 0));

    // The second WebRender to be made fails: the attempt has failed for both.
    context.made_before_panic.set(1);
    context.panic_once.set(true);
    lose();
    assert!(!context.panic_once.get(), "no panic");
    assert_eq!((context.renewed.get(), context.in_software.get()), (5, 0));
    // A failed attempt is followed by a pause. Without one, the painter left over has only
    // noticed the loss again.
    let renewed_at = context.renewed_at.borrow().clone();
    assert!(
        renewed_at[4] - renewed_at[3] >= Duration::from_secs(1),
        "the failure of the second WebRender was not counted"
    );
    assert_eq!(told.by_processor.get(), 0);

    context.refuse.set(usize::MAX);
    lose();
    assert_eq!((context.renewed.get(), context.in_software.get()), (8, 1));
    assert_eq!((told.stopped.get(), told.by_processor.get()), (0, 1));
}
