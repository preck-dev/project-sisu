// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page as a PDF (`docs/design/printing.md`). For now one sheet with the page's boxes and
//! text, made smaller where the page is wider than the sheet; pictures come with the next step,
//! and more sheets when the page is cut into them.
//!
//! The file says of the person the page's title and language and nothing else: no address, no
//! time, no name.

use embedder_traits::{PaperSize, PdfError};
use krilla::Document;
use krilla::geom::Transform;
use krilla::metadata::Metadata;
use krilla::page::PageSettings;

use crate::FragmentTree;
use crate::display_list::{StackingContextTree, paint_pdf_page};

/// The shortest and the longest side of a page that PDF readers must take, in points.
const SIDES: std::ops::RangeInclusive<f32> = 3.0..=14_400.0;

/// How many points of the PDF a CSS pixel is, and the fewest that it becomes when the page is
/// made smaller to fit the sheet; what is still too wide is cut off.
const POINTS_FOR_A_PIXEL: f32 = 0.75;
const FEWEST_POINTS_FOR_A_PIXEL: f32 = POINTS_FOR_A_PIXEL / 2.;

pub(crate) fn write(
    paper: PaperSize,
    title: &str,
    language: &str,
    page: Option<(&FragmentTree, &StackingContextTree)>,
) -> Result<Vec<u8>, PdfError> {
    if !SIDES.contains(&paper.width) || !SIDES.contains(&paper.height) {
        return Err(PdfError::PaperSize);
    }
    let settings = PageSettings::from_wh(paper.width, paper.height).ok_or(PdfError::PaperSize)?;

    let mut document = Document::new();
    let mut metadata = Metadata::new().title(for_xml(title));
    // The PDF library does not escape the language where it writes it into XML, so only what a
    // language tag is made of is passed on.
    if is_language_tag(language) {
        metadata = metadata.language(language.to_owned());
    }
    document.set_metadata(metadata);
    let mut sheet = document.start_page_with(settings);
    if let Some((fragment_tree, stacking_context_tree)) = page {
        let width = fragment_tree
            .initial_containing_block
            .union(&fragment_tree.scrollable_overflow())
            .max_x()
            .to_f32_px();
        let scale = points_for_a_pixel(paper.width, width);
        let mut surface = sheet.surface();
        surface.push_transform(&Transform::from_scale(scale, scale));
        paint_pdf_page(&mut surface, fragment_tree, stacking_context_tree);
        surface.pop();
        surface.finish();
    }
    sheet.finish();
    document.finish().map_err(|error| {
        log::warn!("The PDF could not be written: {error:?}");
        PdfError::Failed
    })
}

/// How many points of the PDF a CSS pixel of a page becomes that is `page_width` pixels wide,
/// on a sheet that is `sheet_width` points wide.
fn points_for_a_pixel(sheet_width: f32, page_width: f32) -> f32 {
    (sheet_width / page_width.max(1.)).clamp(FEWEST_POINTS_FOR_A_PIXEL, POINTS_FOR_A_PIXEL)
}

/// Whether `language` is made of ASCII letters, digits and `-` only, and not empty.
fn is_language_tag(language: &str) -> bool {
    !language.is_empty() &&
        language
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// `text` without the characters that XML, in which a PDF also holds its title, cannot hold.
fn for_xml(text: &str) -> String {
    text.chars()
        .filter(|&character| {
            matches!(character, '\t' | '\n' | '\r') ||
                (character >= ' ' && !matches!(character, '\u{fffe}' | '\u{ffff}'))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(paper: PaperSize, title: &str, language: &str) -> String {
        String::from_utf8_lossy(&write(paper, title, language, None).expect("a PDF")).into_owned()
    }

    #[test]
    fn one_sheet_of_the_size_with_the_title_and_the_language() {
        let pdf = text(PaperSize::LETTER, "A page's title", "de");
        assert!(pdf.starts_with("%PDF-"), "{pdf}");
        assert!(pdf.contains("/MediaBox[0 0 612 792]"), "{pdf}");
        assert!(pdf.contains("/Count 1"), "{pdf}");
        assert!(pdf.contains("(A page's title)"), "{pdf}");
        assert!(pdf.contains("/Lang(de)"), "{pdf}");
    }

    #[test]
    fn nothing_says_who_made_it_or_when() {
        let pdf = text(PaperSize::A4, "title", "");
        for word in [
            "/Producer",
            "/Creator",
            "/Author",
            "/CreationDate",
            "/ModDate",
            "CreateDate",
            "ModifyDate",
            "MetadataDate",
            "CreatorTool",
            "Producer",
            "/Lang",
        ] {
            assert!(!pdf.contains(word), "{word} in {pdf}");
        }
    }

    #[test]
    fn a_language_that_is_not_a_tag_is_left_out() {
        for language in ["a&b", "</rdf:li>", "de\"", "de at", ""] {
            let pdf = text(PaperSize::A4, "title", language);
            assert!(!pdf.contains("/Lang"), "{language} in {pdf}");
            assert!(
                !pdf.contains("a&b") && !pdf.contains("</rdf:li></rdf:li>"),
                "{pdf}"
            );
        }
        assert!(text(PaperSize::A4, "title", "zh-Hant-TW").contains("/Lang(zh-Hant-TW)"));
    }

    #[test]
    fn a_wide_page_is_made_smaller_to_fit_the_sheet_down_to_half() {
        // Narrower than the sheet: never made larger.
        assert_eq!(points_for_a_pixel(600., 100.), 0.75);
        assert_eq!(points_for_a_pixel(600., 0.), 0.75);
        // Wider: as wide as the sheet.
        assert_eq!(points_for_a_pixel(600., 1200.), 0.5);
        // Too wide: half, and the rest is cut off.
        assert_eq!(points_for_a_pixel(600., 10_000.), 0.375);
    }

    #[test]
    fn a_character_that_xml_cannot_hold_is_left_out() {
        assert_eq!(for_xml("a\u{0}b\u{1b}c\u{ffff}d\te"), "abcd\te");
    }

    #[test]
    fn a_sheet_that_a_pdf_cannot_hold_is_not_written() {
        for (width, height) in [(0., 800.), (600., f32::NAN), (600., 20_000.), (-600., 800.)] {
            assert_eq!(
                write(PaperSize { width, height }, "", "", None),
                Err(PdfError::PaperSize)
            );
        }
    }
}
