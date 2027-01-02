// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `WebView::save_as_pdf` in one process (`multiprocess/saved_pdf.rs` has it in several).

use std::cell::RefCell;
use std::rc::Rc;

use base64::prelude::*;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use hayro_interpret::font::{Glyph, GlyphRun};
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::kurbo::{Affine, BezPath, Point, Rect, Shape};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, Paint, SoftMask, interpret_page,
};
use servo::{LoadStatus, PaperSize, PdfError, Preferences, WebView, WebViewBuilder};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl};

type Answer = Rc<RefCell<Option<Result<Vec<u8>, PdfError>>>>;

fn ask(webview: &WebView, paper: PaperSize) -> Answer {
    let answer = Answer::default();
    let kept = answer.clone();
    webview.save_as_pdf(paper, move |result| {
        assert!(
            kept.borrow_mut().replace(result).is_none(),
            "answered twice"
        );
    });
    answer
}

#[test]
fn test_a_page_is_saved_as_a_pdf_of_one_sheet_with_its_title() {
    let servo_test = ServoTest::new();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(
            Url::parse("data:text/html,<html lang=de><title>Saved page</title><p>Text</p>")
                .expect("The URL of the page should be valid"),
        )
        .build();
    let loading = webview.clone();
    servo_test.spin(move || loading.load_status() != LoadStatus::Complete);

    // Three at once: each gets its own answer.
    let a4 = ask(&webview, PaperSize::A4);
    let letter = ask(&webview, PaperSize::LETTER);
    let no_paper = ask(
        &webview,
        PaperSize {
            width: 0.,
            height: 100.,
        },
    );
    let waiting = [a4.clone(), letter.clone(), no_paper.clone()];
    servo_test.spin(move || waiting.iter().any(|answer| answer.borrow().is_none()));

    for (answer, media_box) in [
        (a4, "/MediaBox[0 0 595.276 841.89]"),
        (letter, "/MediaBox[0 0 612 792]"),
    ] {
        let pdf = answer.take().expect("an answer").expect("a PDF");
        assert!(pdf.starts_with(b"%PDF-"));
        let pdf = String::from_utf8_lossy(&pdf);
        assert!(pdf.contains(media_box), "{pdf}");
        assert!(pdf.contains("/Count 1"), "{pdf}");
        assert!(pdf.contains("(Saved page)"), "{pdf}");
        assert!(pdf.contains("/Lang(de)"), "{pdf}");
        assert!(!pdf.contains("data:text"), "{pdf}");
    }
    assert_eq!(no_paper.take(), Some(Err(PdfError::PaperSize)));
}

/// A glyph of a PDF: where its origin is, in points from the top left of the sheet, the
/// characters that a reader takes it for, its colour and the width of its shape in
/// thousandths of the font's size.
#[derive(Debug)]
struct ReadGlyph {
    x: f64,
    y: f64,
    text: String,
    color: [u8; 4],
    width: f64,
}

#[derive(Default)]
struct Sheet {
    glyphs: Vec<ReadGlyph>,
    /// What is drawn that is not text: the bounds in the same coordinates, and the colour.
    shapes: Vec<(Rect, [u8; 4])>,
}

fn color_of(paint: &Paint) -> [u8; 4] {
    match paint {
        Paint::Color(color) => color.to_rgba().to_rgba8(),
        Paint::Pattern(_) => [0; 4],
    }
}

/// From the coordinates of an A4 sheet of a PDF, which go up, to ones that go down.
fn downwards() -> Affine {
    Affine::new([1., 0., 0., -1., 0., 841.89])
}

impl<'a> Device<'a> for Sheet {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        let bounds = (downwards() * props.transform * path.clone()).bounding_box();
        self.shapes.push((bounds, color_of(&props.paint)));
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let origin = downwards() * props.transform * glyph.transform() * Point::ZERO;
            let text = match glyph.as_unicode() {
                Some(BfString::Char(character)) => character.to_string(),
                Some(BfString::String(text)) => text,
                None => String::new(),
            };
            let width = match &**glyph {
                Glyph::Outline(outline) => outline.outline().bounding_box().width(),
                Glyph::Type3(_) => 0.,
            };
            self.glyphs.push(ReadGlyph {
                x: origin.x,
                y: origin.y,
                text,
                color: color_of(&props.paint),
                width,
            });
        }
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

fn read_sheet(pdf: Vec<u8>) -> Sheet {
    let pdf = Pdf::new(pdf).expect("a PDF that can be read");
    let cache = InterpreterCache::new();
    let mut context = Context::new(
        Affine::IDENTITY,
        Rect::new(0., 0., 1., 1.),
        &cache,
        pdf.xref(),
        InterpreterSettings::default(),
    );
    let mut sheet = Sheet::default();
    interpret_page(&pdf.pages()[0], &mut context, &mut sheet);
    sheet
}

/// The height of a line of the test page, in points: 40 CSS pixels.
const LINE: f64 = 30.;

impl Sheet {
    /// The glyphs of the line `number` of the page, from left to right.
    fn line(&self, number: usize) -> Vec<&ReadGlyph> {
        let mut glyphs: Vec<_> = self
            .glyphs
            .iter()
            .filter(|glyph| (glyph.y / LINE).floor() == number as f64)
            .collect();
        glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
        glyphs
    }

    fn text_of_line(&self, number: usize) -> String {
        self.line(number)
            .iter()
            .map(|glyph| glyph.text.as_str())
            .collect()
    }

    /// As a reader of a right-to-left line takes it: from the right.
    fn text_of_line_from_the_right(&self, number: usize) -> String {
        self.line(number)
            .iter()
            .rev()
            .map(|glyph| glyph.text.as_str())
            .collect()
    }
}

fn font_face(family: &str, media_type: &str, font: &[u8]) -> String {
    format!(
        "@font-face {{ font-family: {family}; src: url(data:{media_type};base64,{}) }}",
        BASE64_STANDARD.encode(font)
    )
}

fn page_of_text() -> Url {
    let faces = [
        font_face(
            "web",
            "font/woff",
            include_bytes!("../../../tests/wpt/tests/fonts/Revalia.woff"),
        ),
        font_face(
            "ligatures",
            "font/ttf",
            include_bytes!("../../../tests/wpt/tests/fonts/Lato-Medium-Liga.ttf"),
        ),
        font_face(
            "arabic",
            "font/woff2",
            include_bytes!("../../../tests/wpt/tests/fonts/noto/NotoNaskhArabic-regular.woff2"),
        ),
        font_face(
            "variable",
            "font/ttf",
            include_bytes!("../../fonts/tests/support/open-sans-variable/OpenSans-VF-subset.ttf"),
        ),
    ]
    .concat();
    let html = format!(
        "<!DOCTYPE html><meta charset=utf-8><style>{faces}
        body {{ margin: 0; font: 20px/40px web }}
        p, div {{ margin: 0; height: 40px; white-space: nowrap }}
        input {{ display: block; height: 40px; padding: 0; border: 0; font: inherit }}
        </style>
        <p style='color: rgb(0, 128, 0)'>Web font text</p>
        <p style='font-family: ligatures'>fist</p>
        <p style='font-family: arabic; text-align: left' dir=rtl>سلام عالم</p>
        <p style=\"font-family: variable; font-variation-settings: 'wght' 800\">l</p>
        <p style=\"font-family: variable; font-variation-settings: 'wght' 300\">l</p>
        <p style='text-decoration: underline rgb(255, 0, 0)'>Underlined</p>
        <p style='text-transform: uppercase'>shout</p>
        <p style='transform: translate(100px, 0)'>Moved</p>
        <p style='visibility: hidden'>Unseen</p>
        <input type=password value=sekret>
        <div style='height: 0; overflow: hidden'><p>Nowhere</p></div>
        <p style='writing-mode: vertical-rl; text-orientation: upright; position: absolute;
                  left: 200px; top: 480px; width: 40px; height: auto'>HI</p>
        <div style='height: 2000px'></div>
        <script>
            document.body.offsetWidth;
            document.fonts.ready.then(() => {{ scrollTo(0, 200); document.title = 'ready'; }});
        </script>"
    );
    Url::parse(&format!(
        "data:text/html;base64,{}",
        BASE64_STANDARD.encode(html)
    ))
    .expect("The URL of the page should be valid")
}

#[test]
fn test_the_text_read_back_from_the_pdf_is_the_pages() {
    // For the upright column: without the preference `writing-mode` is not read at all.
    let servo_test = ServoTest::new_with_builder(|builder| {
        builder.preferences(Preferences {
            layout_css_writing_mode_enabled: true,
            network_proxy_mode: "none".into(),
            ..Preferences::default()
        })
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(page_of_text())
        .build();
    let loading = webview.clone();
    servo_test.spin(move || loading.page_title().as_deref() != Some("ready"));

    let answer = ask(&webview, PaperSize::A4);
    let waiting = answer.clone();
    servo_test.spin(move || waiting.borrow().is_none());
    let sheet = read_sheet(answer.take().expect("an answer").expect("a PDF"));
    let all = format!("{:?}", sheet.glyphs);

    // A web font, in the colour of the text. The page is scrolled, and starts at its top all
    // the same.
    assert_eq!(sheet.text_of_line(0), "Web font text", "{all}");
    assert!(
        sheet
            .line(0)
            .iter()
            .all(|glyph| glyph.color == [0, 128, 0, 255]),
        "{all}"
    );
    assert!(sheet.line(0)[0].x < 1., "{all}");

    // Ligatures: fewer glyphs than characters, and the characters are all there.
    assert_eq!(sheet.text_of_line(1), "fist", "{all}");
    assert!(sheet.line(1).len() < 4, "{all}");

    // Right to left, with the ligature of lam and alef.
    assert_eq!(sheet.text_of_line_from_the_right(2), "سلام عالم", "{all}");

    // A variable font, each line with its own weight.
    assert_eq!(sheet.text_of_line(3), "l", "{all}");
    assert_eq!(sheet.text_of_line(4), "l", "{all}");
    assert!(
        sheet.line(3)[0].width > 1.3 * sheet.line(4)[0].width,
        "{all}"
    );

    // The underline: red, below the baseline and as long as its text.
    assert_eq!(sheet.text_of_line(5), "Underlined", "{all}");
    let (underline, _) = sheet
        .shapes
        .iter()
        .find(|(_, color)| *color == [255, 0, 0, 255])
        .unwrap_or_else(|| panic!("no underline in {:?}", sheet.shapes));
    let line = sheet.line(5);
    assert!(underline.y0 > line[0].y, "{underline:?} {all}");
    assert!(underline.y0 < line[0].y + LINE / 4., "{underline:?} {all}");
    assert!(underline.x0 < 1., "{underline:?}");
    assert!(underline.x1 > line.last().unwrap().x, "{underline:?} {all}");

    assert_eq!(sheet.text_of_line(6), "SHOUT", "{all}");

    assert_eq!(sheet.text_of_line(7), "Moved", "{all}");
    assert!((sheet.line(7)[0].x - 75.).abs() < 0.5, "{all}");

    assert_eq!(sheet.text_of_line(8), "", "{all}");

    // The password stays hidden.
    assert_eq!(sheet.text_of_line(9), "●●●●●●", "{all}");

    // What a box without an inside cuts away is not in the file, where it could be searched.
    assert_eq!(sheet.text_of_line(10), "", "{all}");

    // Upright vertical text: a column of 40 pixels from 200 to 240 and from 480 down, so in
    // points its middle is at 165 and its top at 360. Each letter stands in the middle, the
    // second below the first.
    let mut column: Vec<_> = sheet.glyphs.iter().filter(|glyph| glyph.y > 360.).collect();
    column.sort_by(|a, b| a.y.total_cmp(&b.y));
    let text: String = column.iter().map(|glyph| glyph.text.as_str()).collect();
    assert_eq!(text, "HI", "{all}");
    for glyph in &column {
        // The width of the shape is in thousandths of the font's size, 15 points.
        let middle = glyph.x + glyph.width * 15. / 2000.;
        assert!((middle - 165.).abs() < 2., "{middle} {all}");
    }
    assert!(column[0].y > 368. && column[0].y < 380., "{all}");
    let step = column[1].y - column[0].y;
    assert!(step > 10. && step < 25., "{all}");
}

/// The side of a cell of the page of boxes, in CSS pixels, and the cells in a row.
const CELL: u32 = 100;
const COLUMNS: u32 = 5;

const GROUND: [u8; 3] = [250, 240, 230];

/// One cell for each thing that is painted of a box: what it is, and its content. In a cell,
/// `b` is a box of 80 by 80 pixels with 10 around it.
const BOXES: [(&str, &str); 25] = [
    (
        "background clip",
        "<div class=b style='background: rgb(0,100,200); background-clip: content-box; \
         padding: 12px; border: 8px solid transparent'></div>",
    ),
    (
        "round corners",
        "<div class=b style='background: rgb(0,120,60); border-radius: 40px'></div>",
    ),
    (
        "borders of four kinds",
        "<div class=b style='border-style: solid; border-width: 6px 14px 22px 30px; \
         border-color: red green blue black'></div>",
    ),
    (
        "round border",
        "<div class=b style='border: 14px solid rgb(120,0,120); border-radius: 36px'></div>",
    ),
    (
        "double",
        "<div class=b style='border: 18px double rgb(0,0,150); border-radius: 20px'></div>",
    ),
    (
        "inset and groove",
        "<div class=b style='height: 36px; border: 12px inset rgb(90,180,90)'></div>\
         <div class=b style='top: 54px; height: 36px; border: 12px groove rgb(90,90,200)'></div>",
    ),
    (
        "dashed",
        "<div class=b style='border: 8px dashed black'></div>",
    ),
    (
        "dotted",
        "<div class=b style='border: 8px dotted black'></div>",
    ),
    (
        "clipped child",
        "<div class=b style='overflow: hidden; border-radius: 40px'>\
         <div style='width: 200px; height: 200px; background: rgb(200,80,0)'></div></div>",
    ),
    (
        "clip without an inside",
        "<div class=b style='overflow: hidden; height: 0'>\
         <div style='height: 80px; background: red'></div></div>",
    ),
    (
        "clip path",
        "<div class=b style='background: rgb(0,150,150); clip-path: circle(40px)'></div>",
    ),
    (
        "turned",
        "<div class=b style='left: 22px; top: 22px; width: 56px; height: 56px; \
         background: rgb(100,60,0); transform: rotate(30deg)'></div>",
    ),
    (
        "skewed",
        "<div class=b style='left: 30px; top: 30px; width: 40px; height: 40px; \
         background: rgb(60,60,60); transform: scale(1.5) skewX(20deg)'></div>",
    ),
    (
        "opacity of a group",
        "<div class=b style='opacity: 0.5'>\
         <div style='position: absolute; width: 60px; height: 60px; background: red'></div>\
         <div style='position: absolute; left: 20px; top: 20px; width: 60px; height: 60px; \
         background: blue'></div></div>",
    ),
    (
        "outline",
        "<div class=b style='left: 20px; top: 20px; width: 60px; height: 60px; \
         border-radius: 16px; outline: 6px solid rgb(200,0,0); outline-offset: 4px'></div>",
    ),
    (
        "collapsed borders",
        "<table style='position: absolute; left: 10px; top: 10px; border-collapse: collapse'>\
         <tr><td></td><td></td></tr><tr><td></td><td></td></tr></table>",
    ),
    (
        "row background",
        "<table style='position: absolute; left: 10px; top: 10px; border-spacing: 6px'>\
         <tr style='background: rgb(0,90,90)'><td></td><td></td></tr>\
         <tr><td></td><td style='background: rgb(160,0,80)'></td></tr></table>",
    ),
    (
        "sticky in a scrolled box",
        "<div class=b id=scrolled style='overflow: hidden'>\
         <div style='height: 40px; background: gray'></div>\
         <div style='position: sticky; top: 0; height: 24px; background: blue'></div>\
         <div style='height: 300px; background: rgb(220,200,0)'></div></div>",
    ),
    (
        "hidden",
        "<div class=b style='visibility: hidden; background: red; border: 5px solid black'></div>",
    ),
    (
        "translucent",
        "<div class=b style='width: 60px; height: 60px; background: rgba(255,0,0,0.5)'></div>\
         <div class=b style='left: 30px; top: 30px; width: 60px; height: 60px; \
         border: 20px solid rgba(0,0,255,0.5); box-sizing: border-box'></div>",
    ),
    (
        "clip property",
        "<div class=b style='background: black; clip: rect(10px, 70px, 50px, 20px)'></div>",
    ),
    (
        "triangle of borders",
        "<div class=b style='width: 0; height: 0; border-left: 40px solid transparent; \
         border-right: 40px solid transparent; border-bottom: 80px solid red'></div>",
    ),
    (
        "sides wider than half",
        "<div class=b style='border-style: solid; border-width: 0 20px 0 60px; \
         border-color: black green black red'></div>",
    ),
    (
        "clip path with large radii",
        "<div class=b style='height: 40px; background: rgb(0,60,160); \
         clip-path: inset(0 round 999px)'></div>",
    ),
    // The last cell that the viewport has room for. Its lines: a colour of the words' own;
    // none for their fill, in an inner box; none at all; and beside them, a table's row.
    // The `X` of Ahem is a square, so its edges are as sharp as those of a box.
    (
        "background cut to text",
        "<div style='position: absolute; left: 8px; font: 20px/30px ahem; \
         --blue: rgb(0,100,200)'>\
         <div style='background: var(--blue); background-clip: text; color: var(--blue)'>X X</div>\
         <div style='background: var(--blue); background-clip: text; color: var(--blue); \
         -webkit-text-fill-color: transparent'><span>X X</span></div>\
         <div style='background: var(--blue); background-clip: text; color: transparent'>X X</div>\
         </div>\
         <table style='position: absolute; left: 72px; top: 30px; border-spacing: 0'>\
         <tr style='background: rgb(0,100,200); background-clip: text; color: rgb(0,100,200)'>\
         <td style='font: 20px/30px ahem; -webkit-text-fill-color: transparent'>\
         X<br>X</td></tr></table>",
    ),
];

fn page_of_boxes() -> Url {
    let ahem = font_face(
        "ahem",
        "font/ttf",
        include_bytes!("../../../tests/wpt/tests/fonts/Ahem.ttf"),
    );
    let mut html = format!(
        "<!DOCTYPE html><style>{ahem}
        body {{ margin: 0; background: rgb({}, {}, {}) }}
        .c {{ position: absolute; width: 100px; height: 100px }}
        .b {{ position: absolute; left: 10px; top: 10px; width: 80px; height: 80px;
              box-sizing: border-box }}
        td {{ width: 30px; height: 30px; padding: 0; border: 6px solid rgb(40, 40, 40) }}
        table[style*=spacing] td {{ border: 0 }}
        </style>",
        GROUND[0], GROUND[1], GROUND[2]
    );
    for (index, (_, content)) in BOXES.iter().enumerate() {
        let (column, row) = (index as u32 % COLUMNS, index as u32 / COLUMNS);
        html.push_str(&format!(
            "<div class=c style='left: {}px; top: {}px'>{content}</div>",
            column * CELL,
            row * CELL
        ));
    }
    html.push_str(
        "<script>
            document.body.offsetWidth;
            document.getElementById('scrolled').scrollTop = 100;
            document.fonts.ready.then(() => { document.title = 'ready'; });
        </script>",
    );
    Url::parse(&format!(
        "data:text/html;base64,{}",
        BASE64_STANDARD.encode(html)
    ))
    .expect("The URL of the page should be valid")
}

/// The sheet as pixels, one for each CSS pixel of a page that is 500 wide: three quarters of
/// a point.
fn draw_sheet(pdf: Vec<u8>) -> image::RgbaImage {
    let pdf = Pdf::new(pdf).expect("a PDF that can be read");
    let pixmap = render(
        &pdf.pages()[0],
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: 4. / 3.,
            y_scale: 4. / 3.,
            bg_color: WHITE,
        },
    );
    image::RgbaImage::from_raw(
        pixmap.width().into(),
        pixmap.height().into(),
        pixmap.data_as_u8_slice().to_vec(),
    )
    .expect("four bytes for each pixel")
}

fn differ(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 40)
}

#[test]
fn test_the_boxes_of_the_pdf_look_like_the_screenshot() {
    let servo_test = ServoTest::new();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(page_of_boxes())
        .build();
    let loading = webview.clone();
    servo_test.spin(move || loading.page_title().as_deref() != Some("ready"));

    let screenshot = Rc::new(RefCell::new(None));
    let kept = screenshot.clone();
    webview.take_screenshot(None, move |image| *kept.borrow_mut() = Some(image));
    let waiting = screenshot.clone();
    servo_test.spin(move || waiting.borrow().is_none());
    let screen = screenshot
        .take()
        .expect("spun until there is one")
        .expect("a screenshot");

    let answer = ask(&webview, PaperSize::A4);
    let waiting = answer.clone();
    servo_test.spin(move || waiting.borrow().is_none());
    let sheet = draw_sheet(answer.take().expect("an answer").expect("a PDF"));

    let directory = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    for (name, image) in [("boxes-screen.png", &screen), ("boxes-pdf.png", &sheet)] {
        image
            .save(directory.join(name))
            .expect("the picture should be written");
    }

    let mut wrong = Vec::new();
    for (index, (what, _)) in BOXES.iter().enumerate() {
        let (column, row) = (index as u32 % COLUMNS, index as u32 / COLUMNS);
        let (mut different, mut on_screen, mut on_sheet) = (0, 0, 0);
        for pixel in 0..CELL * CELL {
            let (x, y) = (column * CELL + pixel % CELL, row * CELL + pixel / CELL);
            let [r, g, b, _] = screen.get_pixel(x, y).0;
            let [r2, g2, b2, _] = sheet.get_pixel(x, y).0;
            different += u32::from(differ([r, g, b], [r2, g2, b2]));
            on_screen += u32::from(differ([r, g, b], GROUND));
            on_sheet += u32::from(differ([r2, g2, b2], GROUND));
        }
        println!("{what}: {different} differ, {on_screen} on screen, {on_sheet} in the PDF");
        let shows_nothing = matches!(*what, "clip without an inside" | "hidden");
        // The page itself must show the thing, or the comparison says nothing.
        let page_is_right = if shows_nothing {
            on_screen == 0
        } else {
            on_screen > 400
        };
        // Where dashes and dots begin is the painter's choice, so only their amount counts.
        let alike = if matches!(*what, "dashed" | "dotted") {
            on_sheet * 10 > on_screen * 7 && on_sheet * 10 < on_screen * 13
        } else {
            different <= 150
        };
        if !page_is_right || !alike {
            wrong.push(format!(
                "{what}: {different} differ, {on_screen} on screen, {on_sheet} in the PDF"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}, pictures in {directory:?}");
}
