// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Sets what the FreeType backend of `servo-fonts` said about a font beside what the Skrifa
//! backend says about the same bytes, for the fonts that the repository carries for its tests.
//!
//! The FreeType backend was removed in step 6 of `docs/design/fonts-skrifa.md` (issue #108).
//! Its figures were recorded first, in `freetype-figures.tsv` beside this file (FreeType
//! 2.13.2, from `freetype-sys` 0.23.0; the columns are listed at its top), so that this test
//! goes on holding the Skrifa backend to what FreeType returned, to the precision of the
//! numbers themselves: a backend that stays within the limits returns what FreeType returned,
//! and no line of text changes width and no layout moves. The limits are those that the test
//! had while both backends existed. (A change on purpose is a change of the file with its
//! reason: the file records history and is not regenerated.)
//!
//! * Five faces of DejaVu at six sizes (steps 1 and 5 of the plan).
//! * A variable font, at several places in its design space (issue #103). The two backends took
//!   their variations from different places (FreeType set design coordinates on its face, the
//!   Skrifa backend builds an instance of its font), so they could disagree about where a weight
//!   or a width puts a glyph; the test shows they do not.
//! * The fonts of bitmaps in `components/fonts/tests/support/bitmap-strikes` (step 2, issue
//!   #104): colour emoji, whose size FreeType did not scale but picked from the strikes of the
//!   font. Some of them have several strikes whose numbers differ, so that a backend that picks
//!   another strike than FreeType returned other advances.
//!
//! Only on Linux, where the figures were taken and the test fonts are read from files.
//! `cargo test -p preck-fonts-check -- --nocapture` prints the table of the largest differences.

#![cfg(target_os = "linux")]

use std::collections::HashMap;

use app_units::Au;
use fonts::platform::skrifa::font::PlatformFont as Skrifa;
use fonts::{FontData, FontIdentifier, PlatformFontMethods};
use preck_fonts_check::reader::Reader;
use skrifa::font::Variation;
use skrifa::{GlyphId, Tag};
use uuid::Uuid;

const FONT_DIRECTORY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../components/fonts/tests/support/dejavu-fonts-ttf-2.37/ttf"
);

/// The variable font: a subset of Open Sans (SIL Open Font Licence 1.1, which sits beside it) with
/// the axes `wght` (300 to 800, default 400) and `wdth` (75 to 100, default 100).
const VARIABLE_FONT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../components/fonts/tests/support/open-sans-variable/OpenSans-VF-subset.ttf"
);

const BITMAP_FONT_DIRECTORY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../components/fonts/tests/support/bitmap-strikes"
);

/// What FreeType said, recorded.
const FIGURES: &str = include_str!("freetype-figures.tsv");

/// The places in the design space of [`VARIABLE_FONT`] that were recorded, each as the values of
/// `wght` and `wdth`, or `None` for an axis left at its default. They are the minimum, the
/// default and the maximum of each axis, the corners where both axes move, and two places
/// between the default and an end (where `avar` bends the axis and the outlines are
/// interpolated, rather than taken from a master).
const SETTINGS: &[(&str, Option<f32>, Option<f32>)] = &[
    ("defaults", None, None),
    ("wght min", Some(300.0), None),
    ("wght max", Some(800.0), None),
    ("wdth min", None, Some(75.0)),
    ("wdth max", None, Some(100.0)),
    ("wght min, wdth min", Some(300.0), Some(75.0)),
    ("wght max, wdth min", Some(800.0), Some(75.0)),
    ("wght 650, wdth 85", Some(650.0), Some(85.0)),
    ("wght 350.5, wdth 92.25", Some(350.5), Some(92.25)),
];

/// What the Skrifa backend may differ by. Each is the largest difference measured, written down
/// so that a change that makes it larger is seen.
mod limits {
    /// Glyph indices: the two give the same answer for every character.
    pub const GLYPH_INDEX_MISMATCHES: usize = 0;

    /// An advance, in pixels, of a font with outlines (step 5 of the plan): FreeType's is the
    /// backend's rounded to a whole pixel, halves up, to the last bit; with synthetic bold, a
    /// multiple of 1/64 is added after the rounding in both. For a font of bitmaps the two are
    /// the same number, to the last bit.
    pub const ADVANCE: f64 = 0.0;

    /// How far apart FreeType's whole-pixel advance and the backend's advance are, in pixels:
    /// half a pixel at most, which is what rounding does (the backend's advance is a whole
    /// number of 1/64 of a pixel, so there is no 1/128 beyond it).
    pub const ADVANCE_APART: f64 = 0.5;

    /// How far the backend's advance is from the font's own figure scaled to the size, with no
    /// rounding of any kind, in pixels: the backend scales as FreeType does, with a 16.16
    /// factor, and keeps 1/64 of a pixel.
    pub const ADVANCE_FROM_FONT: f64 = 1.0 / 64.0;

    /// A font-wide measurement that is the advance of a glyph (the space, the zero, the
    /// ideograph, or the average that falls back to one), for a font with outlines, in pixels:
    /// the rounding's half pixel and what `Au`, which holds 1/60 of a pixel, takes from each.
    pub const METRICS_ADVANCE: f64 = 0.5 + 2.0 / 60.0;

    /// A side of a glyph's ink box, in pixels. FreeType's own precision is 1/64 of a pixel, and
    /// the backend scales the way FreeType does.
    pub const BOUNDS: f64 = 1.0 / 64.0;

    /// A side of a glyph's ink box in a variable font away from its default, in pixels, at the
    /// largest size tested (100 px). Where a font is moved off its default the two backends
    /// placed the outline's points with different arithmetic, which has not been traced to a
    /// line of either, and the boxes differ by a few 1/64 of a pixel: 0.0006 em, or 1.3 units
    /// of this font's 2048. Measured: 2/64 at the ends of the axes, 4/64 between them. A
    /// variation that one backend ignored moves a box by whole pixels, so this still catches it.
    pub const VARIABLE_BOUNDS: f64 = 4.0 / 64.0;

    /// A font-wide measurement, in pixels. They pass through `Au`, which holds 1/60 of a pixel.
    pub const METRICS: f64 = 1.0 / 60.0;
}

/// What FreeType said about one character.
#[derive(Clone, Copy, Debug)]
enum Said {
    /// It had no glyph for the character.
    NoGlyph,
    /// It had a glyph and no advance for it.
    NoAdvance(u32),
    Glyph {
        glyph: u32,
        advance: f64,
        advance_bold: f64,
        /// x, y, width and height of the ink box, in pixels.
        bounds: [f32; 4],
    },
}

/// The measurements of a font that FreeType gave, in the order of `PlatformFont::metrics`.
struct Metrics {
    em_size: Au,
    ascent: Au,
    descent: Au,
    leading: Au,
    line_height: Au,
    max_advance: Au,
    average_advance: Au,
    space_advance: Au,
    x_height: Au,
    underline_size: Au,
    underline_offset: Au,
    strikeout_size: Au,
    strikeout_offset: Au,
    zero_advance: Option<Au>,
    ic_advance: Option<Au>,
}

/// One font at one size, as FreeType said it.
struct Recorded {
    kind: String,
    name: String,
    size: f64,
    characters: Vec<(char, Said)>,
    metrics: Metrics,
}

impl Recorded {
    /// The width of a line of text in pixels, from the advances that were recorded.
    fn text_width(&self, text: &str) -> f64 {
        text.chars()
            .filter_map(|character| {
                self.characters
                    .iter()
                    .find(|(recorded, _)| *recorded == character)
            })
            .filter_map(|(_, said)| match said {
                Said::Glyph { advance, .. } => Some(*advance),
                _ => None,
            })
            .sum()
    }
}

fn parse_recorded() -> Vec<Recorded> {
    let au = |text: &str| Au::new(text.parse().expect("an integer of Au"));
    let optional = |text: &str| (text != "-").then(|| au(text));
    let mut recorded: Vec<Recorded> = Vec::new();
    for line in FIGURES
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[0] {
            "S" => recorded.push(Recorded {
                kind: fields[1].to_owned(),
                name: fields[2].to_owned(),
                size: fields[3].parse().expect("a size"),
                characters: Vec::new(),
                metrics: Metrics {
                    em_size: Au::new(0),
                    ascent: Au::new(0),
                    descent: Au::new(0),
                    leading: Au::new(0),
                    line_height: Au::new(0),
                    max_advance: Au::new(0),
                    average_advance: Au::new(0),
                    space_advance: Au::new(0),
                    x_height: Au::new(0),
                    underline_size: Au::new(0),
                    underline_offset: Au::new(0),
                    strikeout_size: Au::new(0),
                    strikeout_offset: Au::new(0),
                    zero_advance: None,
                    ic_advance: None,
                },
            }),
            code @ ("N" | "A" | "G") => {
                let character = char::from_u32(u32::from_str_radix(fields[1], 16).unwrap())
                    .expect("a character");
                let said = match code {
                    "N" => Said::NoGlyph,
                    "A" => Said::NoAdvance(fields[2].parse().unwrap()),
                    _ => Said::Glyph {
                        glyph: fields[2].parse().unwrap(),
                        advance: fields[3].parse().unwrap(),
                        advance_bold: fields[4].parse().unwrap(),
                        bounds: [
                            fields[5].parse().unwrap(),
                            fields[6].parse().unwrap(),
                            fields[7].parse().unwrap(),
                            fields[8].parse().unwrap(),
                        ],
                    },
                };
                recorded
                    .last_mut()
                    .unwrap()
                    .characters
                    .push((character, said));
            },
            "M" => {
                recorded.last_mut().unwrap().metrics = Metrics {
                    em_size: au(fields[1]),
                    ascent: au(fields[2]),
                    descent: au(fields[3]),
                    leading: au(fields[4]),
                    line_height: au(fields[5]),
                    max_advance: au(fields[6]),
                    average_advance: au(fields[7]),
                    space_advance: au(fields[8]),
                    x_height: au(fields[9]),
                    underline_size: au(fields[10]),
                    underline_offset: au(fields[11]),
                    strikeout_size: au(fields[12]),
                    strikeout_offset: au(fields[13]),
                    zero_advance: optional(fields[14]),
                    ic_advance: optional(fields[15]),
                };
            },
            other => panic!("freetype-figures.tsv: a line that starts with {other:?}"),
        }
    }
    recorded
}

#[derive(Default)]
struct Worst {
    value: f64,
    at: String,
}

impl Worst {
    fn see(&mut self, difference: f64, at: impl FnOnce() -> String) {
        if difference > self.value || self.at.is_empty() {
            self.value = difference;
            self.at = at();
        }
    }
}

#[derive(Default)]
struct Row {
    index_mismatches: usize,
    /// The advance: how far FreeType's is from the backend's advance rounded to a whole pixel
    /// (outline fonts), or from the backend's own (fonts of bitmaps).
    advance: Worst,
    advance_bold: Worst,
    /// How far apart the two advances are, unrounded (outline fonts only).
    apart: Worst,
    /// How far the backend's advance is from the font's own figure, from `Reader` (outline
    /// fonts at their default location only).
    from_font: Worst,
    /// How many glyphs have an advance that is not a whole number of pixels in the backend.
    fractional: usize,
    bounds: Worst,
    metrics: Worst,
    /// The font-wide measurements that are the advance of a glyph (the space, the zero, the
    /// ideograph) or fall back to one, for outline fonts, where they differ by what the
    /// rounding of the advance did.
    metrics_advance: Worst,
    glyphs: usize,
}

/// Reads the font with the backend, then moves it to the place in its design space that
/// `variations` name (the way `Font::new` does), if there are any.
fn load(bytes: &[u8], size: f64, variations: &[Variation]) -> Skrifa {
    let font = Skrifa::new_from_data(
        FontIdentifier::ArrayBuffer(Uuid::new_v4()),
        &FontData::from_vec(bytes.to_vec()),
        Some(Au::from_f64_px(size)),
    )
    .expect("the backend reads the test font");
    if variations.is_empty() {
        font
    } else {
        font.copy_with_variations(variations)
            .expect("the backend applies the variations")
    }
}

fn variations(wght: Option<f32>, wdth: Option<f32>) -> Vec<Variation> {
    [(b"wght", wght), (b"wdth", wdth)]
        .into_iter()
        .filter_map(|(tag, value)| {
            value.map(|value| Variation {
                tag: Tag::new(tag),
                value,
            })
        })
        .collect()
}

/// The bytes of the font that a recorded block names, and the variations it was read with.
fn font_of(recorded: &Recorded) -> (Vec<u8>, Vec<Variation>) {
    let (path, variations) = match recorded.kind.as_str() {
        "dejavu" => (format!("{FONT_DIRECTORY}/{}", recorded.name), Vec::new()),
        "variable" => {
            let &(_, wght, wdth) = SETTINGS
                .iter()
                .find(|(name, ..)| *name == recorded.name)
                .expect("a recorded setting");
            (VARIABLE_FONT.to_owned(), self::variations(wght, wdth))
        },
        "bitmap" => (
            format!("{BITMAP_FONT_DIRECTORY}/{}", recorded.name),
            Vec::new(),
        ),
        other => panic!("freetype-figures.tsv: a kind of font, {other:?}"),
    };
    (std::fs::read(path).expect("a test font"), variations)
}

fn compare(recorded: &Recorded, outlines: bool) -> Row {
    let (bytes, variations) = font_of(recorded);
    let size = recorded.size;
    // What the font itself says, with no rounding and no variations, for the check that the
    // backend's advance is the font's.
    let reader = (outlines && variations.is_empty())
        .then(|| Reader::new(bytes.clone(), 0).expect("Skrifa reads the test font"));
    let skrifa = load(&bytes, size, &variations);
    let skrifa_bold = load(&bytes, size, &variations)
        .copy_with_synthetic_bold()
        .unwrap();

    let mut row = Row::default();
    for &(character, said) in &recorded.characters {
        let from_skrifa = skrifa.glyph_index(character);
        let (glyph, ft, ft_bold, from_freetype) = match said {
            Said::NoGlyph => {
                if from_skrifa.is_some() {
                    row.index_mismatches += 1;
                    println!(
                        "{}: U+{:04X} has no glyph in FreeType and {from_skrifa:?} in Skrifa",
                        recorded.name, character as u32
                    );
                }
                continue;
            },
            Said::NoAdvance(glyph) => {
                if from_skrifa != Some(GlyphId::new(glyph)) {
                    row.index_mismatches += 1;
                }
                continue;
            },
            Said::Glyph {
                glyph,
                advance,
                advance_bold,
                bounds,
            } => (glyph, advance, advance_bold, bounds),
        };
        let glyph_id = GlyphId::new(glyph);
        if from_skrifa != Some(glyph_id) {
            row.index_mismatches += 1;
            println!(
                "{}: U+{:04X} is glyph {glyph} in FreeType and {from_skrifa:?} in Skrifa",
                recorded.name, character as u32
            );
            continue;
        }
        row.glyphs += 1;
        let at = || format!("U+{:04X}", character as u32);

        let (Some(sk), Some(sk_bold)) = (
            skrifa.glyph_h_advance(glyph_id),
            skrifa_bold.glyph_h_advance(glyph_id),
        ) else {
            row.advance.see(f64::INFINITY, at);
            row.advance_bold.see(f64::INFINITY, at);
            continue;
        };
        if outlines {
            // Step 5: the backend returns the font's advance, and FreeType's is that advance
            // rounded to a whole pixel (halves up), with synthetic bold's strength, which is
            // the same in both, added after the rounding. So what is measured is how far
            // FreeType's advance is from the backend's, rounded in that way: it has to be 0.
            row.advance.see((ft - (sk + 0.5).floor()).abs(), at);
            let strength = sk_bold - sk;
            row.advance_bold
                .see((ft_bold - ((sk + 0.5).floor() + strength)).abs(), at);
            // And how far the two are apart, for the table: half a pixel at most.
            row.apart.see((ft - sk).abs(), at);
            row.fractional += usize::from(sk.fract() != 0.0);
            if let Some(reader) = &reader {
                row.from_font
                    .see((sk - reader.h_advance(glyph, size)).abs(), at);
            }
        } else {
            // A font of bitmaps: the strike's own advance, which no hinting rounds.
            row.advance.see((ft - sk).abs(), at);
            row.advance_bold.see((ft_bold - sk_bold).abs(), at);
        }

        let from_skrifa = skrifa.typographic_bounds(glyph_id);
        for (name, ft, sk) in [
            ("x", from_freetype[0], from_skrifa.origin.x),
            ("y", from_freetype[1], from_skrifa.origin.y),
            ("width", from_freetype[2], from_skrifa.size.width),
            ("height", from_freetype[3], from_skrifa.size.height),
        ] {
            row.bounds.see((ft - sk).abs() as f64, || {
                format!("U+{:04X} {name}", character as u32)
            });
        }
    }

    let (from_freetype, from_skrifa) = (&recorded.metrics, skrifa.metrics());
    let mut see = |name: &str, freetype: Au, skrifa: Au| {
        let advance_based = outlines &&
            matches!(
                name,
                "average_advance" | "space_advance" | "zero_advance" | "ic_advance"
            );
        let worst = if advance_based {
            &mut row.metrics_advance
        } else {
            &mut row.metrics
        };
        worst.see((freetype - skrifa).to_f64_px().abs(), || name.to_string());
    };
    see("em_size", from_freetype.em_size, from_skrifa.em_size);
    see("ascent", from_freetype.ascent, from_skrifa.ascent);
    see("descent", from_freetype.descent, from_skrifa.descent);
    see("leading", from_freetype.leading, from_skrifa.leading);
    see(
        "line_height",
        from_freetype.line_height,
        from_skrifa.line_height,
    );
    see(
        "max_advance",
        from_freetype.max_advance,
        from_skrifa.max_advance,
    );
    see(
        "average_advance",
        from_freetype.average_advance,
        from_skrifa.average_advance,
    );
    see(
        "space_advance",
        from_freetype.space_advance,
        from_skrifa.space_advance,
    );
    see("x_height", from_freetype.x_height, from_skrifa.x_height);
    see(
        "underline_size",
        from_freetype.underline_size,
        from_skrifa.underline_size,
    );
    see(
        "underline_offset",
        from_freetype.underline_offset,
        from_skrifa.underline_offset,
    );
    see(
        "strikeout_size",
        from_freetype.strikeout_size,
        from_skrifa.strikeout_size,
    );
    see(
        "strikeout_offset",
        from_freetype.strikeout_offset,
        from_skrifa.strikeout_offset,
    );
    for (name, ft, sk) in [
        (
            "zero_advance",
            from_freetype.zero_advance,
            from_skrifa.zero_advance,
        ),
        (
            "ic_advance",
            from_freetype.ic_advance,
            from_skrifa.ic_advance,
        ),
    ] {
        match (ft, sk) {
            (Some(ft), Some(sk)) => see(name, ft, sk),
            (None, None) => {},
            // One backend has the figure and the other has not: as far apart as can be.
            _ => see(name, Au::from_px(1_000_000), Au::new(0)),
        }
    }
    row
}

/// What step 5 adds to the comparison for fonts with outlines, over all the rows of a test: the
/// advances are no longer rounded, so the two backends are no longer equal and are compared in
/// other ways.
#[derive(Default)]
struct Extra {
    apart: Worst,
    from_font: Worst,
    metrics_advance: Worst,
    fractional: usize,
    glyphs: usize,
}

impl Extra {
    fn see(&mut self, row: &Row, label: &dyn Fn(&str) -> String) {
        self.apart.see(row.apart.value, || label(&row.apart.at));
        self.from_font
            .see(row.from_font.value, || label(&row.from_font.at));
        self.metrics_advance
            .see(row.metrics_advance.value, || label(&row.metrics_advance.at));
        self.fractional += row.fractional;
        self.glyphs += row.glyphs;
    }

    fn print_and_assert(&self, with_reader: bool) {
        println!(
            "\nthe advance of FreeType (whole pixels) from the backend's (the font's): {:.4} px ({})",
            self.apart.value, self.apart.at
        );
        println!(
            "the backend's advance from the font's own figure: {:.4} px ({})",
            self.from_font.value, self.from_font.at
        );
        println!(
            "the font-wide measurements that are an advance, FreeType from the backend: {:.4} px ({})",
            self.metrics_advance.value, self.metrics_advance.at
        );
        println!(
            "glyphs whose advance is not a whole number of pixels: {} of {}",
            self.fractional, self.glyphs
        );
        assert!(
            self.apart.value <= limits::ADVANCE_APART,
            "FreeType's advance is {} px from the backend's at {}",
            self.apart.value,
            self.apart.at
        );
        if with_reader {
            assert!(
                self.from_font.value <= limits::ADVANCE_FROM_FONT,
                "an advance is {} px from the font's figure at {}",
                self.from_font.value,
                self.from_font.at
            );
        }
        assert!(
            self.metrics_advance.value <= limits::METRICS_ADVANCE,
            "a measurement that is an advance differs by {} px at {}",
            self.metrics_advance.value,
            self.metrics_advance.at
        );
        // Without this, a backend that went on rounding would pass every other check here.
        assert!(
            self.fractional * 2 > self.glyphs,
            "only {} of {} advances are not whole pixels: the backend rounds them",
            self.fractional,
            self.glyphs
        );
    }
}

/// Sets the backend beside the recorded figures of each font at each size, prints the table, and
/// fails if any figure is further apart than its limit. Returns the number of glyphs compared
/// (so that a test of a font that found none can say so). `outlines` is false for the fonts of
/// bitmaps, whose advances are the strikes' and never rounded. `bounds_limit` is the limit for
/// a side of an ink box.
fn check(kind: &str, outlines: bool, bounds_limit: f64) -> usize {
    let recorded = parse_recorded();
    let blocks: Vec<&Recorded> = recorded.iter().filter(|block| block.kind == kind).collect();
    assert!(!blocks.is_empty(), "no figures of kind {kind:?} recorded");

    let mut compared = 0;
    let mut extra = Extra::default();
    let mut worst_advance = Worst::default();
    let mut worst_advance_bold = Worst::default();
    let mut worst_bounds = Worst::default();
    let mut worst_metrics = Worst::default();
    let mut mismatches = 0;
    println!(
        "{:<24} {:>5} {:>6} {:>9} {:>9} {:>9} {:>9}",
        "font", "px", "glyphs", "advance", "bold", "bounds", "metrics"
    );
    for block in blocks {
        let row = compare(block, outlines);
        let (file, size) = (&block.name, block.size);
        compared += row.glyphs;
        println!(
            "{file:<24} {size:>5} {:>6} {:>9.4} {:>9.4} {:>9.4} {:>9.4}",
            row.glyphs,
            row.advance.value,
            row.advance_bold.value,
            row.bounds.value,
            row.metrics.value
        );
        mismatches += row.index_mismatches;
        let label = |at: &str| format!("{file} at {size} px, {at}");
        extra.see(&row, &label);
        worst_advance.see(row.advance.value, || label(&row.advance.at));
        worst_advance_bold.see(row.advance_bold.value, || label(&row.advance_bold.at));
        worst_bounds.see(row.bounds.value, || label(&row.bounds.at));
        worst_metrics.see(row.metrics.value, || label(&row.metrics.at));
    }
    println!(
        "\nlargest difference in an advance: {:.4} px ({})",
        worst_advance.value, worst_advance.at
    );
    println!(
        "the same with synthetic bold: {:.4} px ({})",
        worst_advance_bold.value, worst_advance_bold.at
    );
    println!(
        "largest difference in a side of an ink box: {:.4} px ({})",
        worst_bounds.value, worst_bounds.at
    );
    println!(
        "largest difference in a font-wide measurement: {:.4} px ({})",
        worst_metrics.value, worst_metrics.at
    );

    assert_eq!(mismatches, limits::GLYPH_INDEX_MISMATCHES);
    assert!(
        worst_advance.value <= limits::ADVANCE,
        "advances differ by {} px at {}",
        worst_advance.value,
        worst_advance.at
    );
    assert!(
        worst_advance_bold.value <= limits::ADVANCE,
        "advances with synthetic bold differ by {} px at {}",
        worst_advance_bold.value,
        worst_advance_bold.at
    );
    assert!(
        worst_bounds.value <= bounds_limit,
        "ink boxes differ by {} px at {}",
        worst_bounds.value,
        worst_bounds.at
    );
    assert!(
        worst_metrics.value <= limits::METRICS,
        "font measurements differ by {} px at {}",
        worst_metrics.value,
        worst_metrics.at
    );
    if outlines {
        // The variable font's glyphs are not read by `Reader` (it has no variations), so the
        // check against the font's own figure is left to the test of the five faces.
        extra.print_and_assert(kind == "dejavu");
    }
    compared
}

#[test]
fn the_skrifa_backend_agrees_with_freetype_on_the_test_fonts() {
    let compared = check("dejavu", true, limits::BOUNDS);
    // Without this, a table that had lost its rows would be agreed with.
    assert!(compared > 3400, "only {compared} glyphs compared");
}

#[test]
fn the_skrifa_backend_agrees_with_freetype_on_a_variable_font_at_several_settings() {
    const TEXT: &str = "Hamburgefonstiv 0123456789";
    check("variable", true, limits::VARIABLE_BOUNDS);

    // The variations must do something, or agreeing would prove nothing: a heavier face is wider
    // and a narrower one is narrower than the default, in what FreeType said and in what the
    // backend says. The width of `TEXT` at 100 px for each setting.
    let recorded = parse_recorded();
    let width = |name: &str| {
        let block = recorded
            .iter()
            .find(|block| block.kind == "variable" && block.name == name && block.size == 100.0)
            .expect("a setting at 100 px");
        let (bytes, variations) = font_of(block);
        let font = load(&bytes, 100.0, &variations);
        let skrifa: f64 = TEXT
            .chars()
            .filter_map(|character| font.glyph_index(character))
            .map(|glyph| font.glyph_h_advance(glyph).expect("an advance"))
            .sum();
        (block.text_width(TEXT), skrifa)
    };
    let default = width("defaults");
    for (heavier, lighter) in [
        ("wght max", "defaults"),
        ("defaults", "wght min"),
        ("wght max, wdth min", "wght min, wdth min"),
    ] {
        let (heavier, lighter) = (width(heavier), width(lighter));
        assert!(
            heavier.0 > lighter.0 + 1.0 && heavier.1 > lighter.1 + 1.0,
            "a heavier weight is wider (FreeType, Skrifa): {heavier:?} against {lighter:?}"
        );
    }
    let narrow = width("wdth min");
    assert!(
        narrow.0 + 1.0 < default.0 && narrow.1 + 1.0 < default.1,
        "a narrower width is narrower (FreeType, Skrifa): {narrow:?} against {default:?}"
    );
    assert_eq!(
        width("wdth max"),
        default,
        "the default of wdth is its maximum"
    );
}

/// Step 2 of the plan: fonts of bitmaps, which FreeType did not scale. The backend must pick the
/// same strike for each size, scale the same way, and measure the same, for a font of `CBDT`
/// with one strike (the real Noto Color Emoji), a font of `CBDT` with four, and a font of `sbix`.
#[test]
fn the_skrifa_backend_agrees_with_freetype_on_fonts_of_bitmaps() {
    let compared = check("bitmap", false, limits::BOUNDS);
    // Without this, a table with nothing in it would be agreed with.
    assert!(compared >= 3 * 18 * 3, "only {compared} glyphs compared");
}

/// The advance of a character of a font at a size in the backend.
fn advance_of(file: &str, size: f64, character: char) -> f64 {
    let bytes = std::fs::read(format!("{BITMAP_FONT_DIRECTORY}/{file}")).expect("a test font");
    let font = load(&bytes, size, &[]);
    let glyph = font
        .glyph_index(character)
        .expect("a glyph for the character");
    font.glyph_h_advance(glyph).expect("an advance")
}

/// Which strike the backend picks, written down from the fonts' own tables rather than from
/// FreeType's answer: each row says what a glyph's advance is in the strike that the size
/// should pick (a whole number of pixels of that strike), and the size of that strike. The
/// advance returned has to be that one scaled by the size asked for over the size of the
/// strike. So a backend that picks another strike, or does not scale, fails here, and does not
/// only differ from what FreeType said.
///
/// The advances of `preck-bitmap-cbdt.ttf` in its strikes of 16, 24, 40 and 96 pixels are,
/// for B, 14, 23, 36 and 87; for A, 10, 15, 24 and 59. Those of `preck-bitmap-sbix.ttf` in
/// its strikes of 64, 20, 128 and 32 are, for A, 38, 12, 76 and 19; for B, 57, 18, 115 and 28.
/// The strikes of the second are not in ascending order, and FreeType's choice depended on the
/// order: for 70 pixels it picked 32 and not 128, the next larger strike. It met 64 first,
/// which is smaller, then 20 (no better), then 128, which replaced 64 as the next larger, and
/// then 32, which is nearer to 70 (38 away) than 128 is (58 away), and replaced it.
#[test]
fn the_backend_picks_the_strike_that_freetype_picked() {
    // (font, size asked for, character, advance in the strike, size of the strike)
    const PICKS: &[(&str, f64, char, f64, f64)] = &[
        // Below the smallest strike, and at it.
        ("preck-bitmap-cbdt.ttf", 8.0, 'B', 14.0, 16.0),
        ("preck-bitmap-cbdt.ttf", 16.0, 'B', 14.0, 16.0),
        // Between two strikes: the larger one.
        ("preck-bitmap-cbdt.ttf", 20.0, 'B', 23.0, 24.0),
        ("preck-bitmap-cbdt.ttf", 30.0, 'B', 36.0, 40.0),
        ("preck-bitmap-cbdt.ttf", 50.0, 'B', 87.0, 96.0),
        // At a strike.
        ("preck-bitmap-cbdt.ttf", 24.0, 'A', 15.0, 24.0),
        // Above the largest strike: the largest, scaled up.
        ("preck-bitmap-cbdt.ttf", 128.0, 'B', 87.0, 96.0),
        // Strikes that are not in order.
        ("preck-bitmap-sbix.ttf", 20.0, 'A', 12.0, 20.0),
        ("preck-bitmap-sbix.ttf", 25.0, 'B', 28.0, 32.0),
        ("preck-bitmap-sbix.ttf", 70.0, 'B', 28.0, 32.0),
        ("preck-bitmap-sbix.ttf", 100.0, 'A', 76.0, 128.0),
        ("preck-bitmap-sbix.ttf", 150.0, 'B', 115.0, 128.0),
    ];
    for &(file, size, character, advance, strike) in PICKS {
        let expected = advance * (size / strike);
        assert_eq!(
            advance_of(file, size, character),
            expected,
            "{file}, {character:?} at {size} px, in the strike of {strike} px"
        );
    }
}

/// A colour font of bitmaps is treated as scalable for its measurements: the em is the size
/// asked for, not the size of the strike.
#[test]
fn the_em_of_a_font_of_bitmaps_is_the_size_asked_for() {
    let files: HashMap<String, ()> = parse_recorded()
        .into_iter()
        .filter(|block| block.kind == "bitmap")
        .map(|block| (block.name, ()))
        .collect();
    assert_eq!(files.len(), 3, "three fonts of bitmaps are recorded");
    for file in files.keys() {
        let bytes = std::fs::read(format!("{BITMAP_FONT_DIRECTORY}/{file}")).expect("a test font");
        for size in [10.0, 20.0, 50.0, 200.0] {
            assert_eq!(
                load(&bytes, size, &[]).metrics().em_size,
                Au::from_f64_px(size),
                "{file} at {size} px"
            );
        }
    }
}
