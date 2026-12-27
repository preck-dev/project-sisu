// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `bitmaprenderer` canvases (issues #1086 and #1128).

use std::cell::Cell;
use std::io::Read;
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use servo::{JSValue, WebViewBuilder};
use servo_config::opts;
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript, wait_for_webview_scene_to_be_up_to_date,
};
use crate::{FIRST_PAGE_LIMIT, page, spin_for_at_most, wait_for_title, webrender_bytes};

tests![
    test_bitmaprenderer_after_an_empty_bitmap_in_one_process,
    test_bitmaprenderer_after_an_empty_bitmap_in_several_processes,
    test_bitmaprenderer_canvases_that_go_in_one_process,
    test_bitmaprenderer_canvases_that_go_in_several_processes,
];

/// Two canvases beside each other, and `show`, which gives each of them an `ImageBitmap`: one of a
/// colour, an empty one, or none (`null`). The title is the step's name when that is done.
const BITMAPRENDERER_PAGE: &str = "data:text/html,<!DOCTYPE html><title>loading</title>\
    <style>canvas { position: absolute; top: 0; width: 100px; height: 100px }</style>\
    <canvas id=first style='left: 0'></canvas><canvas id=second style='left: 100px'></canvas>\
    <script>\
    async function bitmap(kind) {\
        if (kind === null) { return null; }\
        const source = document.createElement('canvas');\
        source.width = source.height = 10;\
        if (kind === 'empty') {\
            const empty = await createImageBitmap(source, 20, 0, 1000, 1, { resizeWidth: 1 });\
            if (empty.width * empty.height !== 0) { throw 'the bitmap is not empty'; }\
            return empty;\
        }\
        const context = source.getContext('2d');\
        context.fillStyle = kind;\
        context.fillRect(0, 0, 10, 10);\
        return createImageBitmap(source);\
    }\
    async function show(step, first, second) {\
        try {\
            const bitmaps = [await bitmap(first), await bitmap(second)];\
            ['first', 'second'].forEach((id, index) => {\
                const context = document.getElementById(id).getContext('bitmaprenderer');\
                context.transferFromImageBitmap(bitmaps[index]);\
            });\
            document.title = step;\
        } catch (error) { document.title = 'error: ' + error; }\
    }\
    </script>";

/// Issue #1086: a `bitmaprenderer` canvas shows nothing after an empty `ImageBitmap`, whether it
/// had an image before or not, and shows the next one that is not empty.
fn test_bitmaprenderer_after_an_empty_bitmap(multiprocess: bool) {
    const NOTHING: [u8; 4] = [255, 255, 255, 255];
    const RED: [u8; 4] = [255, 0, 0, 255];
    const LIME: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        builder.opts(opts)
    });
    let start = Instant::now();
    servo_test.set_deadline(FIRST_PAGE_LIMIT + Duration::from_secs(1));

    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(Url::parse(BITMAPRENDERER_PAGE).expect("The URL of the page should be valid"))
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();

    // The colours in the middle of the two canvases.
    let picture = || {
        let colours = Rc::new(Cell::new(None));
        webview.take_screenshot(None, {
            let colours = colours.clone();
            move |result| {
                let image = result.expect("A picture of the page should be taken");
                colours.set(Some([50, 150].map(|x| image.get_pixel(x, 50).0)));
            }
        });
        servo_test.spin_for(
            || "a picture of the page".to_owned(),
            || colours.get().is_none(),
        );
        colours.get().expect("Should have waited for the picture")
    };

    for (step, first, second, wanted) in [
        ("one", "'red'", "'empty'", [RED, NOTHING]),
        ("two", "'empty'", "'lime'", [NOTHING, LIME]),
        ("three", "'blue'", "null", [BLUE, NOTHING]),
        ("four", "'lime'", "'red'", [LIME, RED]),
    ] {
        let script = format!("show('{step}', {first}, {second}); 0");
        let result = evaluate_javascript(&servo_test, webview.clone(), script);
        assert_eq!(result, Ok(JSValue::Number(0.0)));
        assert!(
            wait_for_title(&servo_test, &webview, step),
            "Step {step}: the page could not give the canvases their bitmaps: {:?}",
            webview.page_title()
        );
        loop {
            let shown = picture();
            if shown == wanted {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "Step {step}: the canvases show {shown:?}, not {wanted:?}"
            );
        }
    }
}

fn test_bitmaprenderer_after_an_empty_bitmap_in_one_process() {
    test_bitmaprenderer_after_an_empty_bitmap(false);
}

const BITMAPRENDERER_IN_SEVERAL_PROCESSES: &str =
    "test_bitmaprenderer_after_an_empty_bitmap_in_several_processes";

/// Set in the program that [`no_image_is_refused`] starts.
const REFUSALS_ARE_READ_VARIABLE: &str = "SERVO_TEST_REFUSALS_ARE_READ";

/// The same with the process split, and the first process refuses none of the page's images. It
/// writes a refusal to standard error, so the test runs in a program of its own whose standard
/// error is a file that is read afterwards.
fn test_bitmaprenderer_after_an_empty_bitmap_in_several_processes() {
    no_image_is_refused(BITMAPRENDERER_IN_SEVERAL_PROCESSES, || {
        test_bitmaprenderer_after_an_empty_bitmap(true)
    });
}

/// Run `test`, whose name is `name`, in a program of its own, and fail if the first process
/// refused an image in it.
fn no_image_is_refused(name: &str, test: fn()) {
    if std::env::var_os(REFUSALS_ARE_READ_VARIABLE).is_some() {
        return test();
    }

    let mut errors = tempfile::NamedTempFile::new().expect("A file for the standard error");
    let program = std::env::current_exe().expect("The test program should know its path");
    let status = Command::new(program)
        .arg(name)
        .env(REFUSALS_ARE_READ_VARIABLE, "1")
        .stderr(errors.reopen().expect("The file should open again"))
        .status()
        .expect("The test program should be able to start itself");
    let mut written = Vec::new();
    errors
        .read_to_end(&mut written)
        .expect("The standard error should be readable");
    let written = String::from_utf8_lossy(&written);
    eprintln!("{written}");
    assert!(status.success(), "The test failed: {status}");
    assert!(
        !written.contains("refused paint::UpdateImages"),
        "An image of an honest page was refused"
    );
}

/// How many canvases each step of [`test_bitmaprenderer_canvases_that_go`] makes.
const CANVASES: usize = 100;

/// `fill` gives each canvas a new size and a picture of that size, `make` makes such canvases in a
/// document, and `run` does some work and then makes the step's name the title.
const CANVASES_PAGE: &str = "data:text/html,<!DOCTYPE html><title>canvases</title><body><script>\
    async function fill(canvases, size) {\
        for (const canvas of canvases) {\
            canvas.width = canvas.height = size;\
            const bitmap = await createImageBitmap(new ImageData(size, size));\
            canvas.getContext('bitmaprenderer').transferFromImageBitmap(bitmap);\
        }\
    }\
    async function make(owner, count, size) {\
        const canvases = Array.from({ length: count }, () => owner.createElement('canvas'));\
        await fill(canvases, size);\
        return canvases;\
    }\
    async function run(step, work) {\
        try { await work(); document.title = step; }\
        catch (error) { document.title = 'error: ' + error; }\
    }\
    </script></body>";

/// Issue #1128: WebRender keeps one picture for each `bitmaprenderer` canvas, and none of a canvas
/// that was collected or whose page has ended.
fn test_bitmaprenderer_canvases_that_go(multiprocess: bool) {
    const LARGE: usize = 100 * 100 * 4;
    const SMALL: usize = 50 * 50 * 4;

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = multiprocess;
        let mut preferences = servo::Preferences::default();
        preferences.dom_testutils_enabled = true;
        builder.opts(opts).preferences(preferences)
    });
    let open = |url: Url, title: &str| {
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .url(url)
            .delegate(Rc::new(WebViewDelegateImpl::default()))
            .build();
        assert!(wait_for_title(&servo_test, &webview, title));
        webview
    };
    // Wait until the pictures take as many bytes as `wanted` accepts.
    let wait = |step: &str, wanted: &dyn Fn(usize) -> bool| {
        let start = Instant::now();
        loop {
            let bytes = webrender_bytes(&servo_test, "images");
            if wanted(bytes) {
                eprintln!("{step}: WebRender holds {bytes} bytes of images");
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "{step}: WebRender holds {bytes} bytes of images, which is wrong"
            );
            spin_for_at_most(&servo_test, Duration::from_millis(100), || true);
        }
    };

    // A tab that stays: WebRender does not end with the other one.
    let staying = open(page("staying"), "staying");
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &staying);
    let before = webrender_bytes(&servo_test, "images");
    // One picture of `size` bytes for each canvas. The allocator may round a size up.
    let one_for_each = |bytes: usize, size: usize| {
        let pictures = CANVASES * size;
        bytes >= before + pictures && bytes < before + pictures + pictures / 4
    };

    let url = Url::parse(CANVASES_PAGE).expect("The URL of the page should be valid");
    let tab = open(url, "canvases");
    let script = |script: &str| {
        let result = evaluate_javascript(&servo_test, tab.clone(), format!("{script}; 0"));
        assert_eq!(result, Ok(JSValue::Number(0.0)));
    };
    let run = |step: &str, work: &str| {
        script(&format!("run('{step}', async () => {{ {work} }})"));
        assert!(
            wait_for_title(&servo_test, &tab, step),
            "{step}: the title is {:?}",
            tab.page_title()
        );
    };
    let make = format!("window.made = await make(document, {CANVASES}, 100)");

    run("made", &make);
    wait("made", &|bytes| one_for_each(bytes, LARGE));

    // Another size: the new picture takes the place of the old one.
    run("smaller", "await fill(made, 50)");
    wait("smaller", &|bytes| one_for_each(bytes, SMALL));

    // All but one are let go. The collector may take a number on the stack for the address of a
    // canvas, so a few may stay for a while.
    let few_are_left = |bytes: usize| {
        script("TestUtils.gc()");
        bytes < before + CANVASES * SMALL / 10
    };
    script("made.length = 1");
    let one_is_left = |bytes: usize| few_are_left(bytes) && bytes >= before + SMALL;
    wait("let go", &one_is_left);

    // The canvases of a frame, whose page ends while the page around it stays.
    let frame = format!(
        "made.length = 0; \
         const frame = document.createElement('iframe'); \
         frame.srcdoc = 'a frame'; \
         const loaded = new Promise(resolve => frame.onload = resolve); \
         document.body.append(frame); \
         await loaded; \
         frame.contentWindow.made = await make(frame.contentDocument, {CANVASES}, 100)"
    );
    run("in a frame", &frame);
    wait("in a frame", &|bytes| bytes >= before + CANVASES * LARGE);
    script("document.querySelector('iframe').remove()");
    wait("the frame was removed", &few_are_left);

    // The tab is closed. The test asks for no collection here.
    run("made again", &make);
    wait("made again", &|bytes| bytes >= before + CANVASES * LARGE);
    drop(tab);
    wait("the tab was closed", &|bytes| bytes <= before);
}

fn test_bitmaprenderer_canvases_that_go_in_one_process() {
    test_bitmaprenderer_canvases_that_go(false);
}

const CANVASES_THAT_GO_IN_SEVERAL_PROCESSES: &str =
    "test_bitmaprenderer_canvases_that_go_in_several_processes";

/// The same with the process split, and the first process refuses none of the page's messages
/// about its images, the last ones of a process that ends included.
fn test_bitmaprenderer_canvases_that_go_in_several_processes() {
    no_image_is_refused(CANVASES_THAT_GO_IN_SEVERAL_PROCESSES, || {
        test_bitmaprenderer_canvases_that_go(true)
    });
}
