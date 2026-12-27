// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The graphics device of a window with WebGL is lost (#1416), and the window is renewed. On
//! Windows WebGL is on the software adapter: the contexts and their pictures stay. Elsewhere
//! WebGL is on the device that is lost, and the page is told that its contexts are.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use image::RgbaImage;
use paint_api::rendering_context::SoftwareRenderingContext;
use servo::{
    Preferences, ScreenshotCaptureError, ServoDelegate, ServoError, WebView, WebViewBuilder,
};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, show_webview_and_wait_for_rendering_to_be_ready,
};

const WITHIN: Duration = Duration::from_secs(30);

/// A red canvas that the window shows, and a green one that it does not, which therefore has
/// no image in WebRender.
const PAGE: &str = "data:text/html,<body style='margin:0'>\
    <canvas id=c width=50 height=50></canvas>\
    <script>\
    function fill(gl, r, g, b) { gl.clearColor(r, g, b, 1); gl.clear(gl.COLOR_BUFFER_BIT); }\
    var shown = c.getContext('webgl'); fill(shown, 1, 0, 0);\
    var hidden = new OffscreenCanvas(4, 4).getContext('webgl'); fill(hidden, 0, 1, 0);\
    </script>";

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

fn picture(servo_test: &ServoTest, webview: &WebView) -> Result<RgbaImage, ScreenshotCaptureError> {
    let result = Rc::new(RefCell::new(None));
    let callback_result = result.clone();
    webview.take_screenshot(None, move |screenshot| {
        *callback_result.borrow_mut() = Some(screenshot);
    });
    let asked = Instant::now();
    servo_test.spin(|| result.borrow().is_none() && asked.elapsed() < WITHIN);
    result.take().expect("no answer to a screenshot")
}

/// Shows `page` in `context`.
fn show(context: Rc<SoftwareRenderingContext>, page: &str) -> (ServoTest, Rc<Told>, WebView) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_offscreen_canvas_enabled = true;
        preferences.dom_webgl2_enabled = true;
        preferences.dom_sharedworker_enabled = true;
        builder.preferences(preferences)
    });
    let told = Rc::new(Told::default());
    servo_test.servo().set_delegate(told.clone());
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), context)
        .delegate(delegate.clone())
        .url(Url::parse(page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    (servo_test, told, webview)
}

/// With the pages on a card, as far as the runner has one, and so with WebGL's pictures
/// copied to it; then on the processor, which takes over after too many losses.
#[cfg(windows)]
#[test]
fn test_a_window_with_webgl_is_renewed() {
    use dpi::PhysicalSize;
    use embedder_traits::RefreshDriver;
    use servo::JSValue;

    use crate::common::evaluate_javascript;

    /// Pictures at once: nothing here waits for a screen.
    struct AtOnce;

    impl RefreshDriver for AtOnce {
        fn observe_next_frame(&self, start_frame: Box<dyn Fn() + Send + 'static>) {
            start_frame();
        }
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    let context = Rc::new(
        SoftwareRenderingContext::new_on_system_adapter(
            PhysicalSize::new(200, 200),
            false,
            Rc::new(AtOnce),
        )
        .expect("a rendering context"),
    );
    let (servo_test, told, webview) = show(context.clone(), PAGE);
    let before = picture(&servo_test, &webview).expect("a picture");
    assert_eq!(before.get_pixel(10, 10).0, RED);

    // Loses the device and returns the picture that the next one gives.
    let lose = || {
        assert!(context.lose_by_driver_for_testing());
        webview.paint();
        picture(&servo_test, &webview).expect("a picture from the new device")
    };
    let run = |script: &str| {
        evaluate_javascript(&servo_test, webview.clone(), script).expect("the script")
    };
    let pixel_of = |name: &str| {
        run(&format!(
            "var p = new Uint8Array(4); \
             {name}.readPixels(0, 0, 1, 1, {name}.RGBA, {name}.UNSIGNED_BYTE, p); p.join()"
        ))
    };

    assert!(lose() == before, "the picture changed");
    assert_eq!(pixel_of("hidden"), JSValue::String("0,255,0,255".into()));
    // The context that was there draws on, and one that is made now draws too.
    run("fill(shown, 0, 0, 1); \
         var n = document.createElement('canvas'); n.width = n.height = 50; \
         document.body.append(n); fill(n.getContext('webgl'), 1, 0, 0);");
    let drawn = picture(&servo_test, &webview).expect("a picture");
    assert_eq!(drawn.get_pixel(10, 10).0, BLUE);
    assert_eq!(drawn.get_pixel(60, 40).0, RED);

    // The seventh loss moves the pages to the processor.
    for _ in 0..6 {
        assert!(lose() == drawn, "the picture changed");
    }
    assert!(!context.draws_on_card());
    assert_eq!((told.by_processor.get(), told.stopped.get()), (1, 0));
    run("fill(shown, 1, 0, 0);");
    let on_processor = picture(&servo_test, &webview).expect("a picture");
    assert_eq!(on_processor.get_pixel(10, 10).0, RED);
}

#[cfg(not(windows))]
#[test]
fn test_a_window_with_webgl_is_renewed_and_its_contexts_are_lost() {
    use dpi::PhysicalSize;
    use servo::JSValue;

    use crate::common::evaluate_javascript;

    let context = Rc::new(
        SoftwareRenderingContext::new(PhysicalSize::new(200, 200)).expect("a rendering context"),
    );
    let (servo_test, told, webview) = show(context.clone(), PAGE);
    let before = picture(&servo_test, &webview).expect("a picture");
    assert_eq!(before.get_pixel(10, 10).0, [255, 0, 0, 255]);

    let run = |script: &str| {
        evaluate_javascript(&servo_test, webview.clone(), script).expect("the script")
    };
    run("var events = []; \
         c.addEventListener('webglcontextlost', () => events.push('shown')); \
         hidden.canvas.addEventListener('webglcontextlost', () => events.push('hidden'));");
    assert_eq!(run("shown.isContextLost()"), JSValue::Boolean(false));
    // What three calls on a lost WebGL 2 context need: a bound texture and a linked program.
    run(
        "var two = document.createElement('canvas').getContext('webgl2'); \
         two.bindTexture(two.TEXTURE_2D, two.createTexture()); \
         var program = two.createProgram(); \
         for (const [kind, source] of [ \
           [two.VERTEX_SHADER, '#version 300 es\\nuniform B { float x; }; \
             void main() { gl_Position = vec4(x); }'], \
           [two.FRAGMENT_SHADER, '#version 300 es\\nprecision mediump float; out vec4 o; \
             void main() { o = vec4(1); }']]) { \
           var shader = two.createShader(kind); two.shaderSource(shader, source); \
           two.compileShader(shader); two.attachShader(program, shader); } \
         two.linkProgram(program); \
         var sync = two.fenceSync(two.SYNC_GPU_COMMANDS_COMPLETE, 0);",
    );
    let block = "two.getActiveUniformBlockParameter(program, 0, two.UNIFORM_BLOCK_BINDING)";
    assert_eq!(run(block), JSValue::Number(0.));

    context.lose_for_testing();
    webview.paint();
    let lost = Instant::now();
    while run("events.length") != JSValue::Number(2.) && lost.elapsed() < WITHIN {}
    assert_eq!(
        run("events.sort().join()"),
        JSValue::String("hidden,shown".into())
    );
    assert_eq!((told.stopped.get(), told.by_processor.get()), (0, 0));

    // Calls that wait for the WebGL thread answer as the specification says, and the page
    // goes on. `getError` names the loss once.
    assert_eq!(
        run("[shown.isContextLost(), hidden.isContextLost(), \
              shown.getError(), shown.getError(), \
              shown.createTexture(), shown.createProgram(), \
              shown.getParameter(shown.VIEWPORT), shown.getContextAttributes(), \
              shown.getSupportedExtensions(), shown.getShaderPrecisionFormat( \
              shown.VERTEX_SHADER, shown.HIGH_FLOAT)].map(String).join()"),
        JSValue::String("true,true,37442,0,null,null,null,null,null,null".into())
    );
    run(
        "two.blitFramebuffer(0, 0, 1, 1, 0, 0, 1, 1, two.COLOR_BUFFER_BIT, two.NEAREST); \
         two.copyTexImage2D(two.TEXTURE_2D, 0, two.RGBA, 0, 0, 1, 1, 0);",
    );
    assert_eq!(
        run(&format!(
            "[{block}, two.getActiveUniformBlockParameter(program, 0, \
              two.UNIFORM_BLOCK_REFERENCED_BY_VERTEX_SHADER), \
              two.getFragDataLocation(program, 'o'), two.getUniformBlockIndex(program, 'B'), \
              two.clientWaitSync(sync, 0, 0)].map(String).join()"
        )),
        JSValue::String("null,null,-1,4294967295,37149".into())
    );
    run("fill(shown, 0, 0, 1); shown.finish(); c.width = 60; \
         shown.readPixels(0, 0, 1, 1, shown.RGBA, shown.UNSIGNED_BYTE, new Uint8Array(4));");

    // A context that is made now is on the new device and draws.
    run(
        "var n = document.createElement('canvas'); n.width = n.height = 50; \
         n.style.position = 'absolute'; n.style.left = '100px'; n.style.top = '100px'; \
         document.body.append(n); fill(n.getContext('webgl'), 1, 0, 0);",
    );
    let drawn = picture(&servo_test, &webview).expect("a picture");
    assert_eq!(drawn.get_pixel(110, 110).0, [255, 0, 0, 255]);
}

/// A page that cancels `webglcontextlost` gets its contexts back, with the state of new ones;
/// after the fourth loss within two minutes it does not (#1416).
#[cfg(not(windows))]
#[test]
fn test_a_lost_webgl_context_is_restored_if_the_page_asks() {
    use dpi::PhysicalSize;
    use servo::JSValue;

    use crate::common::evaluate_javascript;

    const BLUE: [u8; 4] = [0, 0, 255, 255];

    let context = Rc::new(
        SoftwareRenderingContext::new(PhysicalSize::new(200, 200)).expect("a rendering context"),
    );
    let (servo_test, told, webview) = show(context.clone(), PAGE);
    picture(&servo_test, &webview).expect("a picture");

    let run = |script: &str| {
        evaluate_javascript(&servo_test, webview.clone(), script).expect("the script")
    };
    let text = |script: &str, expected: &str| {
        assert_eq!(
            run(&format!("{script}.map(String).join()")),
            JSValue::String(expected.into()),
            "{script}"
        )
    };
    // A context that asks to be restored keeps count; `deaf` does not ask.
    run("var lost = 0, restored = []; \
         function ask(canvas, name) { \
           canvas.addEventListener('webglcontextlost', e => { e.preventDefault(); lost++; }); \
           canvas.addEventListener('webglcontextrestored', () => restored.push(name)); } \
         var two = document.createElement('canvas').getContext('webgl2'); \
         var deaf = document.createElement('canvas').getContext('webgl'); \
         ask(c, 'shown'); ask(hidden.canvas, 'hidden'); ask(two.canvas, 'two'); \
         function make(gl, sources) { \
           var program = gl.createProgram(); \
           [gl.VERTEX_SHADER, gl.FRAGMENT_SHADER].forEach((kind, i) => { \
             var shader = gl.createShader(kind); gl.shaderSource(shader, sources[i]); \
             gl.compileShader(shader); gl.attachShader(program, shader); }); \
           gl.linkProgram(program); gl.useProgram(program); return program; } \
         var sources = ['void main() { gl_Position = vec4(0); }', \
           'precision mediump float; uniform vec4 u; void main() { gl_FragColor = u; }']; \
         var program = make(shown, sources); \
         var uniform = shown.getUniformLocation(program, 'u'); \
         var buffer = shown.createBuffer(); shown.bindBuffer(shown.ARRAY_BUFFER, buffer); \
         shown.enable(shown.SCISSOR_TEST); shown.getExtension('OES_element_index_uint'); \
         two.bindBuffer(two.UNIFORM_BUFFER, two.createBuffer()); \
         two.pixelStorei(two.PACK_ROW_LENGTH, 7); two.readBuffer(two.NONE);");

    let lose = |expected_lost: u32| {
        context.lose_for_testing();
        webview.paint();
        let asked = Instant::now();
        while run("lost") != JSValue::Number(expected_lost.into()) && asked.elapsed() < WITHIN {}
        assert_eq!(run("lost"), JSValue::Number(expected_lost.into()));
    };
    let await_restored = |expected: u32| {
        let asked = Instant::now();
        while run("restored.length") != JSValue::Number(expected.into()) && asked.elapsed() < WITHIN
        {
        }
        assert_eq!(run("restored.length"), JSValue::Number(expected.into()));
    };

    // The canvas is wider by the time the context is restored.
    run("c.addEventListener('webglcontextlost', () => { c.width = 60; }, { once: true });");
    lose(3);
    await_restored(3);
    text(
        "[restored.slice().sort(), shown.isContextLost(), deaf.isContextLost(), \
          shown.getError(), shown.drawingBufferWidth, shown.getParameter(shown.VIEWPORT), \
          shown.getParameter(shown.ARRAY_BUFFER_BINDING), \
          shown.getParameter(shown.CURRENT_PROGRAM), shown.isEnabled(shown.SCISSOR_TEST), \
          two.getParameter(two.UNIFORM_BUFFER_BINDING), \
          two.getParameter(two.PACK_ROW_LENGTH), two.getParameter(two.READ_BUFFER) == two.BACK]",
        "hidden,shown,two,false,true,0,60,0,0,60,50,null,null,false,null,0,true",
    );
    // What was made before is of no use, also where GL gives the same names again.
    run(
        "var program2 = make(shown, sources); var buffer2 = shown.createBuffer(); \
         shown.bindBuffer(shown.ARRAY_BUFFER, buffer2);",
    );
    text(
        "[shown.isBuffer(buffer), shown.isProgram(program), shown.getError(), \
          (shown.uniform4f(uniform, 1, 0, 0, 1), shown.getError()), \
          (shown.bindBuffer(shown.ARRAY_BUFFER, buffer), shown.getError()), \
          (shown.deleteBuffer(buffer), shown.getError()), shown.isBuffer(buffer2)]",
        "false,false,0,1282,1282,1282,true",
    );
    // The canvas draws again, in the image that it had.
    run("fill(shown, 0, 0, 1);");
    let drawn = picture(&servo_test, &webview).expect("a picture");
    assert_eq!(drawn.get_pixel(55, 10).0, BLUE);
    run("fill(hidden, 0, 0, 1); var p = new Uint8Array(4); \
         hidden.readPixels(0, 0, 1, 1, hidden.RGBA, hidden.UNSIGNED_BYTE, p);");
    text("[p]", "0,0,255,255");

    // The second and third loss are like the first, the fourth is one too many.
    lose(6);
    await_restored(6);
    lose(9);
    await_restored(9);
    lose(12);
    // Nothing is to be waited for: give a restore that must not come the time to come.
    let asked = Instant::now();
    while asked.elapsed() < Duration::from_secs(2) {
        run("0");
    }
    text(
        "[restored.length, shown.isContextLost(), \
          document.createElement('canvas').getContext('webgl')]",
        "9,true,null",
    );
    assert_eq!((told.stopped.get(), told.by_processor.get()), (0, 0));
}

/// Dedicated workers are told of the loss, without a call that would find it; a shared worker
/// finds it by itself. Both get their context back if they ask (#1416).
#[cfg(not(windows))]
#[test]
fn test_a_webgl_context_in_a_worker_is_lost_and_restored() {
    use dpi::PhysicalSize;
    use servo::JSValue;

    use crate::common::evaluate_javascript;

    let context = Rc::new(
        SoftwareRenderingContext::new(PhysicalSize::new(200, 200)).expect("a rendering context"),
    );
    let (servo_test, _told, webview) = show(context.clone(), PAGE);
    picture(&servo_test, &webview).expect("a picture");

    let run = |script: &str| {
        evaluate_javascript(&servo_test, webview.clone(), script).expect("the script")
    };
    // Only the shared worker calls into its context after it has made it.
    run("var log = []; \
         function work() { \
           var post; \
           function go() { \
             var gl = new OffscreenCanvas(4, 4).getContext('webgl'); \
             gl.canvas.addEventListener('webglcontextlost', e => { \
               e.preventDefault(); post('lost'); }); \
             gl.canvas.addEventListener('webglcontextrestored', () => \
               post('restored ' + gl.isContextLost())); \
             post('ready'); \
             return gl; } \
           if ('onconnect' in self) { \
             onconnect = e => { \
               post = m => e.ports[0].postMessage('shared ' + m); \
               var gl = go(); \
               setInterval(() => gl.getParameter(gl.VIEWPORT), 50); }; \
           } else { \
             post = m => postMessage('dedicated ' + m); \
             go(); } } \
         var url = 'data:text/javascript,' + encodeURIComponent('(' + work + ')()'); \
         var dedicated = new Worker(url); dedicated.onmessage = e => log.push(e.data); \
         var shared = new SharedWorker(url); shared.port.onmessage = e => log.push(e.data);");
    let await_messages = |expected: u32| {
        let asked = Instant::now();
        while run("log.length") != JSValue::Number(expected.into()) && asked.elapsed() < WITHIN {}
        run("log.slice().sort().join()")
    };
    assert_eq!(
        await_messages(2),
        JSValue::String("dedicated ready,shared ready".into())
    );

    context.lose_for_testing();
    webview.paint();
    assert_eq!(
        await_messages(6),
        JSValue::String(
            "dedicated lost,dedicated ready,dedicated restored false,\
             shared lost,shared ready,shared restored false"
                .into()
        )
    );
}

/// A picture, a scrolled box and a canvas with WebGL that draws again once it is restored.
const MIXED_PAGE: &str = "data:text/html,<body style='margin:0'>\
    <img style='position:absolute;left:0;top:0' width=50 height=50 \
    src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='50' height='50'>\
    <rect width='50' height='50' fill='blue'/></svg>\">\
    <canvas id=c width=50 height=50 style='position:absolute;left:60px;top:0'></canvas>\
    <div id=s style='position:absolute;left:0;top:60px;width:100px;height:60px;overflow:scroll'>\
    <div style='height:60px;background:red'></div>\
    <div style='height:200px;background:lime'></div></div>\
    <script>\
    var gl = c.getContext('webgl'), restored = 0;\
    function draw() { gl.clearColor(0, 1, 1, 1); gl.clear(gl.COLOR_BUFFER_BIT); }\
    c.addEventListener('webglcontextlost', e => e.preventDefault());\
    c.addEventListener('webglcontextrestored', () => { draw(); restored++; });\
    draw(); s.scrollTop = 30;\
    </script>";

/// One page with pictures, scrolling and WebGL shows the same after the loss as before, and
/// scrolls on (#1416). On Windows WebGL is not on the lost device and nothing is restored.
#[test]
fn test_pictures_scrolling_and_webgl_are_the_same_after_a_loss() {
    use dpi::PhysicalSize;
    use servo::JSValue;

    use crate::common::evaluate_javascript;

    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const CYAN: [u8; 4] = [0, 255, 255, 255];
    const RED: [u8; 4] = [255, 0, 0, 255];
    const LIME: [u8; 4] = [0, 255, 0, 255];

    let context = Rc::new(
        SoftwareRenderingContext::new(PhysicalSize::new(200, 200)).expect("a rendering context"),
    );
    let (servo_test, told, webview) = show(context.clone(), MIXED_PAGE);
    let run = |script: &str| {
        evaluate_javascript(&servo_test, webview.clone(), script).expect("the script")
    };
    let pixels = |image: &RgbaImage| {
        [(10, 10), (70, 10), (10, 70), (10, 110)].map(|(x, y)| image.get_pixel(x, y).0)
    };
    let before = picture(&servo_test, &webview).expect("a picture");
    assert_eq!(pixels(&before), [BLUE, CYAN, RED, LIME]);

    if cfg!(windows) {
        assert!(context.lose_by_driver_for_testing());
    } else {
        context.lose_for_testing();
    }
    webview.paint();
    let restored = JSValue::Number(if cfg!(windows) { 0. } else { 1. });
    let lost = Instant::now();
    while run("restored") != restored && lost.elapsed() < WITHIN {}
    assert_eq!(run("restored"), restored);
    let after = picture(&servo_test, &webview).expect("a picture from the new device");
    assert!(after == before, "the picture changed");

    run("s.scrollTop = 90;");
    let scrolled = picture(&servo_test, &webview).expect("a picture");
    assert_eq!(pixels(&scrolled), [BLUE, CYAN, LIME, LIME]);
    assert_eq!((told.stopped.get(), told.by_processor.get()), (0, 0));
}
