// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `WebView::save_as_pdf` in one process (`multiprocess/saved_pdf.rs` has it in several).

use std::cell::RefCell;
use std::rc::Rc;

use base64::prelude::*;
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
        <p style='width: 300px; transform: translate(100px, 0)'>Moved</p>
        <p style='visibility: hidden'>Unseen</p>
        <input type=password value=sekret>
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
