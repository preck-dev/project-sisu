/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Tests for a page that moves to another rendering context, as to another window (issue #602).
mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use dpi::PhysicalSize;
use embedder_traits::RefreshDriver;
use euclid::default::Size2D;
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use image::RgbaImage;
use net::test_util::{make_body, make_server};
use paint_api::rendering_context::{RenderingContext, SoftwareRenderingContext};
use servo::{
    DeviceIntRect, DeviceIntSize, InputEvent, JSValue, Key, KeyState, KeyboardEvent, WebView,
    WebViewBuilder,
};
use surfman::{Adapter, Connection, Error, Surface, SurfaceTexture};

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

/// A canvas, a picture and a WebGL canvas in colour, a line of text and a field.
const PAGE: &str = "<!DOCTYPE html><meta charset=utf-8>\
<style>body { margin: 0; background: white; font: 40px serif }\
  canvas, img, div, input { position: absolute; left: 0 }\
  canvas { top: 0 } img { top: 0; left: 120px; width: 100px; height: 100px }\
  #gl { left: 240px } div { top: 120px } input { top: 240px; font: 20px serif }</style>\
<canvas width=100 height=100></canvas><img><canvas id=gl width=100 height=100></canvas>\
<div>Text that stays</div><input>\
<script>\
  window.kept = 'the same document';\
  const canvas = document.querySelector('canvas');\
  const context = canvas.getContext('2d');\
  context.fillStyle = 'rgb(0, 128, 0)';\
  context.fillRect(0, 0, 100, 100);\
  const source = document.createElement('canvas');\
  source.width = source.height = 8;\
  const other = source.getContext('2d');\
  other.fillStyle = 'rgb(200, 0, 0)';\
  other.fillRect(0, 0, 8, 8);\
  document.querySelector('img').src = source.toDataURL();\
  const gl = document.getElementById('gl').getContext('webgl');\
  gl.clearColor(0, 1, 1, 1);\
  gl.clear(gl.COLOR_BUFFER_BIT);\
</script>";

fn software_context(width: u32, height: u32) -> Rc<dyn RenderingContext> {
    let context = SoftwareRenderingContext::new(PhysicalSize::new(width, height))
        .expect("a rendering context");
    Rc::new(context)
}

fn run(test: &ServoTest, webview: &WebView, script: &str) -> JSValue {
    evaluate_javascript(test, webview.clone(), script).expect("the script to run")
}

fn text(value: &str) -> JSValue {
    JSValue::String(value.to_owned())
}

/// The picture of the page, once all that the page has asked for is in it.
fn picture(test: &ServoTest, webview: &WebView) -> RgbaImage {
    let taken = Rc::new(RefCell::new(None));
    let told = taken.clone();
    webview.take_screenshot(None, move |result| *told.borrow_mut() = Some(result));
    test.spin_for(
        || "the picture of the page".to_owned(),
        || taken.borrow().is_none(),
    );
    taken
        .take()
        .expect("a picture")
        .expect("the picture to be taken")
}

/// What is in the rendering context after the page has been painted.
fn painted(test: &ServoTest, webview: &WebView) -> RgbaImage {
    picture(test, webview);
    let context = webview.rendering_context();
    context.make_current().expect("the context to be current");
    webview.paint();
    let size = context.size();
    let image = context
        .read_to_image(DeviceIntRect::from_size(DeviceIntSize::new(
            size.width as i32,
            size.height as i32,
        )))
        .expect("pixels");
    context.present();
    image
}

/// How many pixels of the line of text are dark.
fn dark_in_the_text(image: &RgbaImage) -> usize {
    (120..200)
        .flat_map(|y| (0..300).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            image.get_pixel(x, y).0[..3]
                .iter()
                .all(|channel| *channel < 90)
        })
        .count()
}

fn colour_at(image: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
    image.get_pixel(x, y).0
}

fn type_into_the_field(test: &ServoTest, webview: &WebView, typed: &str, then_holds: &str) {
    run(test, webview, "document.querySelector('input').focus()");
    for character in typed.chars() {
        for state in [KeyState::Down, KeyState::Up] {
            webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
                state,
                Key::Character(character.to_string()),
            )));
        }
    }
    test.spin_for(
        || format!("the field to hold {then_holds:?}"),
        || run(test, webview, "document.querySelector('input').value") != text(then_holds),
    );
}

/// Writes a line of text in a size that no text had before, which takes new font keys.
fn new_text(test: &ServoTest, webview: &WebView, size: u32) -> RgbaImage {
    run(
        test,
        webview,
        &format!(
            "{{ const line = document.querySelector('div'); line.textContent = 'MMMM';\
             line.style.fontSize = '{size}px' }}"
        ),
    );
    painted(test, webview)
}

/// Writes text in more sizes than there are keys given out ahead of time (40), so that the
/// text written after this takes keys that are asked for now.
fn use_up_font_keys(test: &ServoTest, webview: &WebView) {
    run(
        test,
        webview,
        "{ const many = document.body.appendChild(document.createElement('p'));\
         many.id = 'many'; many.style.cssText = 'position: absolute; top: 300px';\
         for (let size = 101; size <= 145; size++) {\
             const letter = many.appendChild(document.createElement('span'));\
             letter.textContent = 'M'; letter.style.fontSize = size + 'px' } }",
    );
    painted(test, webview);
    run(test, webview, "document.getElementById('many').remove()");
}

/// A page moves between rendering contexts: it keeps what was typed into it, it is asked of its
/// server once, and it is drawn as before, with what changes afterwards.
#[test]
fn test_a_page_moves_to_another_rendering_context_without_loading_again() {
    let test = ServoTest::new();
    test.set_deadline(Duration::from_secs(90));
    let first_context = test.rendering_context.clone();

    let requests = Arc::new(AtomicUsize::new(0));
    let counted = requests.clone();
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            if request.uri().path() == "/" {
                counted.fetch_add(1, Ordering::SeqCst);
                response.headers_mut().insert(
                    hyper::header::CONTENT_TYPE,
                    "text/html".parse().expect("a header"),
                );
                *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
            }
        },
    );

    let new_webview = || {
        let webview = WebViewBuilder::new(test.servo(), first_context.clone())
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .url(url.url().into_url())
            .build();
        webview.set_focused(true);
        webview
    };
    // A tab that stays, and the one that moves.
    let stays = new_webview();
    picture(&test, &stays);
    stays.hide();
    let moves = new_webview();
    moves.show();
    type_into_the_field(&test, &moves, "kept", "kept");
    run(&test, &moves, "document.querySelector('input').blur()");
    let before = painted(&test, &moves);
    assert_eq!(colour_at(&before, 50, 50), [0, 128, 0, 255]);
    assert_eq!(colour_at(&before, 170, 50), [200, 0, 0, 255]);
    assert_eq!(colour_at(&before, 290, 50), [0, 255, 255, 255]);
    assert!(dark_in_the_text(&before) > 100);
    assert_eq!(requests.load(Ordering::SeqCst), 2);

    // Not to a window whose graphics device is lost and not yet replaced.
    let lost = Rc::new(
        SoftwareRenderingContext::new(PhysicalSize::new(500, 500)).expect("a rendering context"),
    );
    lost.lose_for_testing();
    let first_context = moves.rendering_context();
    assert!(!moves.move_to_rendering_context(lost));
    assert!(Rc::ptr_eq(&moves.rendering_context(), &first_context));
    assert!(before == painted(&test, &moves), "the page that stayed");

    // To a second window of the same size.
    let second_context = software_context(500, 500);
    assert!(moves.move_to_rendering_context(second_context.clone()));
    assert!(Rc::ptr_eq(&moves.rendering_context(), &second_context));
    let after = painted(&test, &moves);
    assert!(
        before == after,
        "the moved page is not drawn as it was before"
    );
    assert_eq!(
        run(&test, &moves, "document.querySelector('input').value"),
        text("kept")
    );
    assert_eq!(run(&test, &moves, "window.kept"), text("the same document"));
    type_into_the_field(&test, &moves, "!", "kept!");

    // What changes is drawn: a canvas, and text with fonts that are asked for now.
    run(
        &test,
        &moves,
        "context.fillStyle = 'rgb(0, 0, 255)'; context.fillRect(0, 0, 100, 100)",
    );
    assert_eq!(colour_at(&painted(&test, &moves), 50, 50), [0, 0, 255, 255]);
    use_up_font_keys(&test, &moves);
    assert!(dark_in_the_text(&new_text(&test, &moves, 50)) > 100);

    // The page takes the size of the window that it is in.
    moves.resize(PhysicalSize::new(400, 450));
    test.spin_for(
        || "the page to be 400 pixels wide".to_owned(),
        || run(&test, &moves, "innerWidth") != JSValue::Number(400.0),
    );
    assert_eq!(painted(&test, &moves).dimensions(), (400, 450));

    // The tab that stayed is drawn in the first window as ever.
    stays.show();
    let stayed = painted(&test, &stays);
    assert_eq!(stayed.dimensions(), (500, 500));
    assert_eq!(colour_at(&stayed, 50, 50), [0, 128, 0, 255]);
    // What changes in it still reaches the first window.
    run(
        &test,
        &stays,
        "context.fillStyle = 'rgb(255, 255, 0)'; context.fillRect(0, 0, 100, 100)",
    );
    assert_eq!(
        colour_at(&painted(&test, &stays), 50, 50),
        [255, 255, 0, 255]
    );

    // The first window closes. The moved page still gets fonts, and draws with WebGL.
    drop(stays);
    assert!(dark_in_the_text(&new_text(&test, &moves, 55)) > 100);
    run(
        &test,
        &moves,
        "gl.clearColor(1, 0, 1, 1); gl.clear(gl.COLOR_BUFFER_BIT)",
    );
    assert_eq!(
        colour_at(&painted(&test, &moves), 290, 50),
        [255, 0, 255, 255]
    );
    assert_eq!(
        run(
            &test,
            &moves,
            "!!document.createElement('canvas').getContext('webgl')"
        ),
        JSValue::Boolean(true)
    );

    // To a third window, and animation frames are still asked for there.
    let third_context = software_context(500, 500);
    moves.move_to_rendering_context(third_context);
    assert_eq!(run(&test, &moves, "innerWidth"), JSValue::Number(500.0));
    let moved_again = painted(&test, &moves);
    assert_eq!(colour_at(&moved_again, 50, 50), [0, 0, 255, 255]);
    assert_eq!(colour_at(&moved_again, 170, 50), [200, 0, 0, 255]);
    assert_eq!(colour_at(&moved_again, 290, 50), [255, 0, 255, 255]);
    assert!(dark_in_the_text(&new_text(&test, &moves, 60)) > 100);
    run(
        &test,
        &moves,
        "window.frames_seen = 0; requestAnimationFrame(() => frames_seen++)",
    );
    test.spin_for(
        || "an animation frame".to_owned(),
        || run(&test, &moves, "frames_seen") != JSValue::Number(1.0),
    );

    assert_eq!(
        run(&test, &moves, "document.querySelector('input').value"),
        text("kept!")
    );
    assert_eq!(
        requests.load(Ordering::SeqCst),
        2,
        "a move loads no page again"
    );
    let _ = server.close();
}

/// Text, an image and a canvas, nothing that is drawn with GL.
fn plain_page(colour: &str, words: &str) -> url::Url {
    url::Url::parse(&format!(
        "data:text/html,<meta charset=utf-8><body style='margin:0;background:{colour}'>\
         <p style='margin:0;font-size:30px'>{words}</p>\
         <canvas id=c width=50 height=50 style='position:absolute;top:100px;left:0'></canvas>\
         <script>let g = c.getContext('2d'); g.fillStyle = 'purple'; \
         g.fillRect(0, 0, 50, 50);</script>"
    ))
    .expect("an address")
}

fn open(test: &ServoTest, context: &Rc<dyn RenderingContext>, url: url::Url) -> WebView {
    let webview = WebViewBuilder::new(test.servo(), context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(url)
        .build();
    webview.show();
    picture(test, &webview);
    webview
}

/// A page moves into a window that has a tab of its own, so that two painters of
/// different ids draw into one context, in turn. Then back, and the device is lost.
#[test]
fn test_a_page_moves_into_a_window_with_tabs() {
    let test = ServoTest::new();
    test.set_deadline(Duration::from_secs(90));
    let first = test.rendering_context.clone();
    let software = Rc::new(
        SoftwareRenderingContext::new(PhysicalSize::new(500, 500)).expect("a rendering context"),
    );
    let second: Rc<dyn RenderingContext> = software.clone();

    let stays = open(&test, &first, plain_page("white", "First stays"));
    stays.hide();
    let moves = open(&test, &first, plain_page("yellow", "This one moves"));
    let own = open(&test, &second, plain_page("aqua", "Own tab"));
    let moves_before = painted(&test, &moves);
    let own_before = painted(&test, &own);
    assert!(moves_before != own_before);

    own.hide();
    moves.move_to_rendering_context(second.clone());
    assert!(painted(&test, &moves) == moves_before, "moved page");
    // In turn, as when tabs are switched.
    for round in 0..3 {
        moves.hide();
        own.show();
        assert!(painted(&test, &own) == own_before, "own {round}");
        own.hide();
        moves.show();
        assert!(painted(&test, &moves) == moves_before, "moved {round}");
    }

    // A tab opened now in the second window.
    moves.hide();
    let new = open(&test, &second, plain_page("aqua", "Own tab"));
    assert!(painted(&test, &new) == own_before, "new tab");
    drop(new);
    moves.show();

    // One resize of the window reaches both painters.
    moves.resize(PhysicalSize::new(400, 450));
    moves.hide();
    own.show();
    test.spin_for(
        || "the own tab to be 400 pixels wide".to_owned(),
        || run(&test, &own, "innerWidth") != JSValue::Number(400.0),
    );
    assert_eq!(painted(&test, &own).dimensions(), (400, 450));
    own.resize(PhysicalSize::new(500, 500));
    assert!(painted(&test, &own) == own_before, "own resized back");
    own.hide();
    moves.show();
    assert!(painted(&test, &moves) == moves_before, "moved resized back");

    // The device of the second window is lost: both are drawn again.
    software.lose_for_testing();
    moves.paint();
    assert!(painted(&test, &moves) == moves_before, "moved after a loss");
    moves.hide();
    own.show();
    assert!(painted(&test, &own) == own_before, "own after a loss");

    // The own tab closes; the moved page goes on, and then goes back.
    drop(own);
    moves.show();
    assert!(painted(&test, &moves) == moves_before, "own closed");
    moves.move_to_rendering_context(first.clone());
    assert!(painted(&test, &moves) == moves_before, "moved back");
    moves.hide();
    stays.show();
    assert!(dark_in_first_line(&painted(&test, &stays)) > 100, "stays");
}

/// A context whose window has gone to another graphics adapter when `moved` says so. Only
/// Windows names adapters, so this stands in for that everywhere.
struct OnAnotherAdapter {
    context: SoftwareRenderingContext,
    moved: Cell<bool>,
    renewals: Cell<usize>,
}

impl RenderingContext for OnAnotherAdapter {
    fn prepare_for_rendering(&self) {
        self.context.prepare_for_rendering();
    }
    fn read_to_image(&self, source_rectangle: DeviceIntRect) -> Option<RgbaImage> {
        self.context.read_to_image(source_rectangle)
    }
    fn size(&self) -> PhysicalSize<u32> {
        self.context.size()
    }
    fn resize(&self, size: PhysicalSize<u32>) {
        self.context.resize(size);
    }
    fn present(&self) {
        self.context.present();
    }
    fn make_current(&self) -> Result<(), Error> {
        self.context.make_current()
    }
    fn gleam_gl_api(&self) -> Rc<dyn gleam::gl::Gl> {
        self.context.gleam_gl_api()
    }
    fn glow_gl_api(&self) -> Arc<glow::Context> {
        self.context.glow_gl_api()
    }
    fn create_texture(&self, surface: Surface) -> Option<(SurfaceTexture, u32, Size2D<i32>)> {
        self.context.create_texture(surface)
    }
    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        self.context.destroy_texture(surface_texture)
    }
    fn connection(&self) -> Option<Connection> {
        self.context.connection()
    }
    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        self.context.refresh_driver()
    }
    fn adapter(&self) -> Option<Adapter> {
        self.context.adapter()
    }
    fn is_device_lost(&self) -> bool {
        self.context.is_device_lost()
    }
    fn make_no_context_current(&self) -> Result<(), Error> {
        self.context.make_no_context_current()
    }
    fn adapter_changed(&self) -> bool {
        self.moved.get()
    }
    fn renew(&self) -> Result<(), Error> {
        self.moved.set(false);
        self.renewals.set(self.renewals.get() + 1);
        self.context.renew()
    }
}

/// The painters of one context follow its window to another adapter together: it is renewed
/// once. One that draws with GL holds all of them, as none could be drawn without the others.
#[test]
fn test_two_painters_follow_an_adapter_together_or_not_at_all() {
    let test = ServoTest::new();
    test.set_deadline(Duration::from_secs(90));
    let first = test.rendering_context.clone();
    let window = Rc::new(OnAnotherAdapter {
        context: SoftwareRenderingContext::new(PhysicalSize::new(500, 500))
            .expect("a rendering context"),
        moved: Cell::new(false),
        renewals: Cell::new(0),
    });
    let second: Rc<dyn RenderingContext> = window.clone();

    let moves = open(&test, &first, plain_page("yellow", "This one moves"));
    let own = open(&test, &second, plain_page("aqua", "Own tab"));
    let own_before = painted(&test, &own);
    own.hide();
    moves.move_to_rendering_context(second.clone());
    let moves_before = painted(&test, &moves);

    window.moved.set(true);
    test.spin_for(
        || "the context to be renewed".to_owned(),
        || window.moved.get(),
    );
    assert!(
        painted(&test, &moves) == moves_before,
        "moved page followed"
    );
    moves.hide();
    own.show();
    assert!(painted(&test, &own) == own_before, "own tab followed");
    assert_eq!(window.renewals.get(), 1);
    own.hide();

    let webgl = open(
        &test,
        &second,
        url::Url::parse(
            "data:text/html,<body style='margin:0'><canvas id=c></canvas><script>\
             let g = c.getContext('webgl'); g.clearColor(0, 1, 0, 1); \
             g.clear(g.COLOR_BUFFER_BIT);</script>",
        )
        .expect("an address"),
    );
    assert_eq!(colour_at(&painted(&test, &webgl), 50, 50), [0, 255, 0, 255]);
    window.moved.set(true);
    run(
        &test,
        &webgl,
        "g.clearColor(0, 0, 1, 1); g.clear(g.COLOR_BUFFER_BIT)",
    );
    assert_eq!(colour_at(&painted(&test, &webgl), 50, 50), [0, 0, 255, 255]);
    webgl.hide();
    moves.show();
    assert!(painted(&test, &moves) == moves_before, "moved page stays");
    assert!(window.moved.get());
    assert_eq!(window.renewals.get(), 1);
}

fn dark_in_first_line(image: &RgbaImage) -> usize {
    (0..40)
        .flat_map(|y| (0..300).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            image.get_pixel(x, y).0[..3]
                .iter()
                .all(|channel| *channel < 90)
        })
        .count()
}
