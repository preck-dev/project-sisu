// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tests Servo's own shaper adapter (`components/fonts/shapers/harfrust.rs`) on complex scripts.
//!
//! `preck/shaping-check` tests the HarfRust library: it shapes 21 texts in Latin, Arabic, Hebrew
//! and Devanagari and compares the result with what HarfBuzz gave (`golden/harfbuzz.txt`). This
//! test shapes the same 21 texts through [`Font::shape_text`], which adds the shaper preferences,
//! the shape-plan cache, the 16.16 fixed-point scaling, the glyph and advance callbacks, the
//! right-to-left detection and the conversion to a [`ShapedText`], and compares the result with
//! the same golden file. The plan is `docs/design/shaping-harfrust.md`, section 5, step 2.
//!
//! What is compared:
//!
//! * **Glyph ids**, one for one, in the order of the [`ShapedText`].
//! * **Clusters.** A [`ShapedText`] does not keep HarfRust's byte offsets. It keeps, for each
//!   glyph, how many characters the glyph stands for (`GlyphInfo::character_count`). The golden
//!   clusters are turned into that form by `expected_character_counts` and compared. A changed
//!   cluster changes those counts, and so fails the test.
//! * **Advances**, loosely: the total advance of each text, against the golden total scaled to
//!   the point size. Advances come from the platform font, so
//!   they are not exact; the loose check catches a scaling that is wrong by a factor or a shift
//!   in the 16.16 fixed-point conversion.
//!
//! The fonts are made with `Font::new` from their bytes and an `ArrayBuffer` identifier, as a
//! web font is. That needs no `FontContext` and no system font service, and no local font
//! identifier, which is made differently on each platform. So the test runs on
//! Linux and on Windows alike.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_units::Au;
use fonts::{
    Font, FontData, FontDescriptor, FontIdentifier, FontTemplate, FontTemplateDescriptor,
    FontTemplateRef, ShapedText, ShapedTextSlice, ShapedTextSlicer, ShapingFlags, ShapingOptions,
    SkrifaFont, SkrifaFontCache, TrailingWhiteSpace,
};
use read_fonts::{FontRef, TableProvider};
use servo_base::text::Utf32CodeUnits;
use skrifa::font::Blob;
use style::computed_values::font_optical_sizing::T as FontOpticalSizing;
use style::properties::longhands::font_variant_caps::computed_value::T as FontVariantCaps;
use style::values::computed::font::{
    FontStyle, FontSynthesis, FontSynthesisStyle, FontVariantEastAsian, FontVariantLigatures,
    FontVariantNumeric, FontVariantPosition, FontWeight, FontWidth,
};
use style::values::generics::font::{FeatureTagValue, FontSettings, FontTag};
use stylo_atoms::Atom;
use unicode_script::Script;
use uuid::Uuid;

const DEJAVU: &str = "tests/support/dejavu-fonts-ttf-2.37/ttf/DejaVuSans.ttf";
const NOTO_DEVANAGARI: &str = "../../tests/wpt/tests/fonts/noto/NotoSansDevanagari-Regular.ttf";
const GOLDEN: &str = "../../preck/shaping-check/golden/harfbuzz.txt";

/// The sizes at which each text is shaped. Glyphs and clusters must not depend on the size; the
/// advances are scaled by it.
const SIZES_IN_PX: [i32; 2] = [16, 64];

/// One text to shape. These are the 21 cases of `preck/shaping-check/src/lib.rs`, with the same
/// names, fonts, texts, scripts, languages and features. If a text here differs from the one
/// that recorded the golden file, the glyphs differ and the test fails.
struct Case {
    name: &'static str,
    /// The font file, from the manifest directory of this crate.
    font: &'static str,
    text: &'static str,
    /// The script, as an ISO 15924 code.
    script: &'static str,
    rtl: bool,
    /// The language, as a BCP 47 tag.
    language: &'static str,
    /// Features in the form `liga` (on) or `-liga` (off). `-kern` is not passed as a feature but
    /// sets Servo's `DISABLE_KERNING_SHAPING_FLAG`, which is what `font-kerning: none` does.
    features: &'static [&'static str],
}

const fn case(
    name: &'static str,
    font: &'static str,
    text: &'static str,
    script: &'static str,
    rtl: bool,
    language: &'static str,
    features: &'static [&'static str],
) -> Case {
    Case {
        name,
        font,
        text,
        script,
        rtl,
        language,
        features,
    }
}

const CASES: &[Case] = &[
    case(
        "latin-ligatures",
        DEJAVU,
        "office affluent fifty flow",
        "Latn",
        false,
        "en",
        &[],
    ),
    case(
        "latin-ligatures-off",
        DEJAVU,
        "office affluent fifty flow",
        "Latn",
        false,
        "en",
        &["-liga", "-clig"],
    ),
    case(
        "latin-kerning",
        DEJAVU,
        "AVATAR To Ty Wa Yo",
        "Latn",
        false,
        "en",
        &[],
    ),
    case(
        "latin-kerning-off",
        DEJAVU,
        "AVATAR To Ty Wa Yo",
        "Latn",
        false,
        "en",
        &["-kern"],
    ),
    case(
        "latin-fractions",
        DEJAVU,
        "1/2 3/4 5/8",
        "Latn",
        false,
        "en",
        &["frac"],
    ),
    case(
        "arabic-greeting",
        DEJAVU,
        "السلام عليكم ورحمة الله",
        "Arab",
        true,
        "ar",
        &[],
    ),
    case(
        "arabic-joining",
        DEJAVU,
        "ببب بـبـب",
        "Arab",
        true,
        "ar",
        &[],
    ),
    case(
        "arabic-lam-alef",
        DEJAVU,
        "لا لأ لإ لآ",
        "Arab",
        true,
        "ar",
        &[],
    ),
    case(
        "arabic-lam-alef-ligatures-off",
        DEJAVU,
        "لا لأ لإ لآ",
        "Arab",
        true,
        "ar",
        &["-rlig", "-liga"],
    ),
    case(
        "arabic-marks",
        DEJAVU,
        "مُحَمَّدٌ كَتَبَ الدَّرْسَ",
        "Arab",
        true,
        "ar",
        &[],
    ),
    case(
        "arabic-persian",
        DEJAVU,
        "فارسی گچپژ",
        "Arab",
        true,
        "fa",
        &[],
    ),
    case("hebrew-plain", DEJAVU, "שלום עולם", "Hebr", true, "he", &[]),
    case(
        "hebrew-points",
        DEJAVU,
        "שָׁלוֹם עוֹלָם",
        "Hebr",
        true,
        "he",
        &[],
    ),
    case(
        "devanagari-hindi",
        NOTO_DEVANAGARI,
        "हिन्दी भाषा",
        "Deva",
        false,
        "hi",
        &[],
    ),
    case(
        "devanagari-conjuncts",
        NOTO_DEVANAGARI,
        "क्षत्रिय ज्ञान श्रीमान द्वार",
        "Deva",
        false,
        "hi",
        &[],
    ),
    case(
        "devanagari-conjuncts-off",
        NOTO_DEVANAGARI,
        "क्षत्रिय ज्ञान श्रीमान द्वार",
        "Deva",
        false,
        "hi",
        &["-akhn", "-half", "-rkrf", "-vatu"],
    ),
    case(
        "devanagari-reph",
        NOTO_DEVANAGARI,
        "कर्म धर्म सर्वत्र",
        "Deva",
        false,
        "hi",
        &[],
    ),
    case(
        "devanagari-vowel-signs",
        NOTO_DEVANAGARI,
        "किताब कुत्ता पूजा कृपा",
        "Deva",
        false,
        "hi",
        &[],
    ),
    case(
        "devanagari-nukta",
        NOTO_DEVANAGARI,
        "क़िला ख़ास ज़िंदगी फ़ोन",
        "Deva",
        false,
        "hi",
        &[],
    ),
    case(
        "devanagari-sanskrit",
        NOTO_DEVANAGARI,
        "संस्कृतम् भगवद्गीता",
        "Deva",
        false,
        "sa",
        &[],
    ),
    case(
        "devanagari-marathi",
        NOTO_DEVANAGARI,
        "मराठी भाषा ळ",
        "Deva",
        false,
        "mr",
        &[],
    ),
];

/// One glyph of the golden file: `glyph=cluster@x_advance,y_advance+x_offset,y_offset`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GoldenGlyph {
    glyph_id: u32,
    /// The byte offset in the text of the first character of the glyph's cluster.
    cluster: usize,
    /// In font units.
    x_advance: i32,
}

fn manifest_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

/// Reads the golden file into `(case name, glyphs)` pairs, in file order.
fn read_golden() -> Vec<(String, Vec<GoldenGlyph>)> {
    let path = manifest_path(GOLDEN);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    text.lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (name, glyphs) = line
                .split_once('\t')
                .unwrap_or_else(|| panic!("bad golden line: {line}"));
            (name.to_owned(), parse_glyphs(glyphs))
        })
        .collect()
}

fn bad_glyph(glyph: &str) -> ! {
    panic!("bad golden glyph: {glyph}")
}

/// Parses `[glyph=cluster@x_advance,y_advance+x_offset,y_offset|…]`.
fn parse_glyphs(text: &str) -> Vec<GoldenGlyph> {
    let inner = text
        .strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'))
        .unwrap_or_else(|| panic!("bad golden glyphs: {text}"));
    if inner.is_empty() {
        return Vec::new();
    }
    inner
        .split('|')
        .map(|glyph| {
            let (glyph_id, rest) = glyph.split_once('=').unwrap_or_else(|| bad_glyph(glyph));
            let (cluster, rest) = rest.split_once('@').unwrap_or_else(|| bad_glyph(glyph));
            let (x_advance, _) = rest.split_once(',').unwrap_or_else(|| bad_glyph(glyph));
            GoldenGlyph {
                glyph_id: glyph_id.parse().unwrap_or_else(|_| bad_glyph(glyph)),
                cluster: cluster.parse().unwrap_or_else(|_| bad_glyph(glyph)),
                x_advance: x_advance.parse().unwrap_or_else(|_| bad_glyph(glyph)),
            }
        })
        .collect()
}

/// How many characters each glyph of a [`ShapedText`] should stand for, given the clusters that
/// HarfBuzz recorded. This is the rule of `ShapedText::with_shaped_glyph_data`, stated from the
/// golden file's side:
///
/// * The glyphs that share a cluster form a group. A run is right to left when its last glyph
///   has a lower cluster than its first (the shaper may return left-to-right order for a
///   right-to-left request; the clusters decide).
/// * Left to right: the first glyph of a group stands for its own character, and the characters
///   up to the next cluster (the rest of this cluster) are added to the last glyph of the group.
///   A group of one glyph therefore stands for the whole cluster.
/// * Right to left: the characters are taken from the end of the text. The first glyph of a
///   group stands for the whole cluster, up to the cluster before it in the glyph order.
///   The other glyphs of the group stand for none.
fn expected_character_counts(text: &str, glyphs: &[GoldenGlyph]) -> Vec<usize> {
    let mut counts = vec![0; glyphs.len()];
    let (Some(first), Some(last)) = (glyphs.first(), glyphs.last()) else {
        return counts;
    };

    let offsets: Vec<usize> = text.char_indices().map(|(offset, _)| offset).collect();
    let character_index = |cluster: usize| {
        offsets
            .binary_search(&cluster)
            .unwrap_or_else(|_| panic!("cluster {cluster} is not on a character boundary"))
    };

    // The groups of glyphs that share a cluster: (first glyph, last glyph, character index).
    let mut groups: Vec<(usize, usize, usize)> = Vec::new();
    for (index, glyph) in glyphs.iter().enumerate() {
        let character = character_index(glyph.cluster);
        match groups.last_mut() {
            Some((_, last_glyph, group_character)) if *group_character == character => {
                *last_glyph = index
            },
            _ => groups.push((index, index, character)),
        }
    }

    if last.cluster < first.cluster {
        let mut previous_character = offsets.len();
        for &(first_glyph, _, character) in &groups {
            counts[first_glyph] = previous_character - character;
            previous_character = character;
        }
        // Characters before the last cluster belong to the last glyph.
        counts[glyphs.len() - 1] += previous_character;
    } else {
        assert_eq!(groups[0].2, 0, "the first cluster of a run starts at 0");
        for (position, &(first_glyph, last_glyph, character)) in groups.iter().enumerate() {
            let next_character = groups
                .get(position + 1)
                .map_or(offsets.len(), |&(_, _, next)| next);
            counts[first_glyph] += 1;
            counts[last_glyph] += next_character - character - 1;
        }
    }
    counts
}

/// Servo's options for shaping `case`, as layout would make them for plain text in the style's
/// initial values, with the case's direction, script, language and features.
fn shaping_options(case: &Case) -> ShapingOptions {
    let mut flags = ShapingFlags::empty();
    if case.rtl {
        flags.insert(ShapingFlags::RTL_FLAG);
    }
    let mut feature_settings = Vec::new();
    for feature in case.features {
        if *feature == "-kern" {
            flags.insert(ShapingFlags::DISABLE_KERNING_SHAPING_FLAG);
            continue;
        }
        let (tag, value) = match feature.strip_prefix('-') {
            Some(tag) => (tag, 0),
            None => (*feature, 1),
        };
        let tag: [u8; 4] = tag.as_bytes().try_into().expect("a four-letter tag");
        feature_settings.push(FeatureTagValue {
            tag: FontTag(u32::from_be_bytes(tag)),
            value,
        });
    }

    ShapingOptions {
        letter_spacing: Au(0),
        word_spacing: Au(0),
        script: Script::from_short_name(case.script).expect("a known script"),
        language: Atom::from(case.language),
        language_override: None,
        ligatures: FontVariantLigatures::NORMAL,
        numeric: FontVariantNumeric::NORMAL,
        east_asian: FontVariantEastAsian::NORMAL,
        feature_settings: FontSettings(feature_settings.into_iter().collect()),
        position: FontVariantPosition::Normal,
        alternates: Default::default(),
        flags,
    }
}

/// A font made from its bytes, as a web font is, at a size in pixels, with its units per em.
struct TestFont {
    font: Font,
    units_per_em: u16,
    size_in_px: i32,
}

impl TestFont {
    fn new(path: &str, size_in_px: i32, skrifa_font_cache: &SkrifaFontCache) -> Self {
        let path = manifest_path(path);
        let bytes = std::fs::read(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        let units_per_em = FontRef::new(&bytes)
            .expect("a font")
            .head()
            .expect("a head table")
            .units_per_em();

        let skrifa_font =
            SkrifaFont::new(Blob::Shared(Arc::new(bytes.clone())), 0).expect("a font");
        let template = FontTemplateRef::new(FontTemplate::new(
            FontIdentifier::ArrayBuffer(Uuid::new_v4()),
            FontTemplateDescriptor::from_skrifa_font(&skrifa_font),
            None,
        ));
        let descriptor = FontDescriptor {
            weight: FontWeight::normal(),
            width: FontWidth::hundred(),
            style: FontStyle::normal(),
            variant: FontVariantCaps::Normal,
            pt_size: Au::from_px(size_in_px),
            variation_settings: vec![],
            synthesis_weight: FontSynthesis::Auto,
            synthesis_style: FontSynthesisStyle::Auto,
            synthesis_small_caps: FontSynthesis::Auto,
            optical_sizing: FontOpticalSizing::Auto,
        };
        let font = Font::new(
            template,
            descriptor,
            Some(FontData::from_vec(bytes)),
            skrifa_font_cache,
        )
        .unwrap_or_else(|error| panic!("{}: cannot make the font: {error}", path.display()));
        Self {
            font,
            units_per_em,
            size_in_px,
        }
    }
}

/// What the shaped glyph ids and character counts are, for the failure message.
fn describe(glyphs: &[(u32, usize)]) -> String {
    glyphs
        .iter()
        .map(|(glyph_id, characters)| format!("{glyph_id}x{characters}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Shapes `case` through `Font::shape_text` and compares with the golden glyphs. Returns one
/// message for each difference found; empty when they agree.
fn differences(font: &TestFont, case: &Case, golden: &[GoldenGlyph]) -> Vec<String> {
    let shaped: Arc<ShapedText> = font.font.shape_text(case.text, &shaping_options(case));
    let actual: Vec<(u32, usize)> = shaped
        .glyphs()
        .map(|glyph| (glyph.id().to_u32(), glyph.character_count().0 as usize))
        .collect();
    let expected: Vec<(u32, usize)> = golden
        .iter()
        .map(|glyph| glyph.glyph_id)
        .zip(expected_character_counts(case.text, golden))
        .collect();

    let mut problems = Vec::new();
    let actual_ids: Vec<u32> = actual.iter().map(|(id, _)| *id).collect();
    let expected_ids: Vec<u32> = expected.iter().map(|(id, _)| *id).collect();
    if actual_ids != expected_ids {
        problems.push(format!(
            "glyph ids differ\n    golden  {expected_ids:?}\n    Servo   {actual_ids:?}"
        ));
    }
    if actual != expected {
        problems.push(format!(
            "clusters differ (glyph id x characters the glyph stands for)\n    golden  {}\n    Servo   {}",
            describe(&expected),
            describe(&actual)
        ));
    }
    // The characters of the text are all accounted for, whatever the golden file says.
    let accounted: usize = actual.iter().map(|(_, characters)| characters).sum();
    if accounted != case.text.chars().count() {
        problems.push(format!(
            "the glyphs stand for {accounted} characters, the text has {}",
            case.text.chars().count()
        ));
    }

    // Advances: loosely. Platform fonts may round (hinting), so allow half a pixel for each
    // glyph and a pixel in all; a scaling error is out by a factor, far above this.
    let golden_units: f64 = golden.iter().map(|glyph| f64::from(glyph.x_advance)).sum();
    let pixels_per_unit = f64::from(font.size_in_px) / f64::from(font.units_per_em);
    let expected_advance_px = golden_units * pixels_per_unit;
    let actual_advance_px: f64 = shaped
        .glyphs()
        .map(|glyph| glyph.advance().to_f64_px())
        .sum();
    let tolerance = 0.5 * golden.len() as f64 + 1.0;
    if (actual_advance_px - expected_advance_px).abs() > tolerance {
        problems.push(format!(
            "total advance is {actual_advance_px:.2}px, expected {expected_advance_px:.2}px \
             (golden advances scaled to {}px) within {tolerance:.1}px",
            font.size_in_px
        ));
    }
    problems
}

/// One `TestFont` for each font file and size.
fn fonts(skrifa_font_cache: &SkrifaFontCache) -> Vec<(&'static str, TestFont)> {
    let mut fonts = Vec::new();
    for path in [DEJAVU, NOTO_DEVANAGARI] {
        for size_in_px in SIZES_IN_PX {
            fonts.push((path, TestFont::new(path, size_in_px, skrifa_font_cache)));
        }
    }
    fonts
}

fn golden_for(golden: &[(String, Vec<GoldenGlyph>)], case: &Case) -> Vec<GoldenGlyph> {
    golden
        .iter()
        .find(|(name, _)| name == case.name)
        .unwrap_or_else(|| panic!("the golden file has no case {}", case.name))
        .1
        .clone()
}

#[test]
fn golden_file_holds_exactly_the_cases() {
    let recorded: Vec<String> = read_golden().into_iter().map(|(name, _)| name).collect();
    let cases: Vec<&str> = CASES.iter().map(|case| case.name).collect();
    assert_eq!(recorded, cases);
}

/// Servo's `Font::shape_text` gives, on Latin, Arabic, Hebrew and Devanagari, the glyphs and
/// clusters that HarfBuzz recorded, at each size.
#[test]
fn shape_text_matches_the_recorded_harfbuzz_output() {
    let golden = read_golden();
    let cache = SkrifaFontCache::default();
    let fonts = fonts(&cache);

    let mut failures = Vec::new();
    for case in CASES {
        let golden = golden_for(&golden, case);
        for (path, font) in fonts.iter().filter(|(path, _)| *path == case.font) {
            let problems = differences(font, case, &golden);
            if !problems.is_empty() {
                failures.push(format!(
                    "{} ({} at {}px):\n  {}",
                    case.name,
                    path.rsplit('/').next().unwrap_or(path),
                    font.size_in_px,
                    problems.join("\n  ")
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} (case, size) pairs differ from the golden file:\n{}",
        failures.len(),
        CASES.len() * SIZES_IN_PX.len(),
        failures.join("\n")
    );
}

/// The comparison is not vacuous: the same golden glyphs with one glyph id changed, or one
/// cluster changed, differ from what Servo shapes, in every case.
#[test]
fn a_changed_glyph_or_cluster_is_found() {
    let golden = read_golden();
    let cache = SkrifaFontCache::default();
    let fonts = fonts(&cache);

    for case in CASES {
        let golden = golden_for(&golden, case);
        let (_, font) = fonts
            .iter()
            .find(|(path, font)| *path == case.font && font.size_in_px == SIZES_IN_PX[0])
            .unwrap();
        assert!(
            differences(font, case, &golden).is_empty(),
            "{}: the unchanged golden glyphs must pass",
            case.name
        );

        let mut changed_glyph = golden.clone();
        changed_glyph[0].glyph_id += 1;
        assert!(
            !differences(font, case, &changed_glyph).is_empty(),
            "{}: a changed glyph id was not found",
            case.name
        );

        // Move one cluster, in turn, of every glyph to the character before it and to the
        // character after it. A moved cluster that is not found would be one that leaves the
        // characters that each glyph stands for as they were: a `ShapedText` keeps those and
        // not the byte offsets, so such a change cannot be seen from it (for example, the
        // boundary between a one-character cluster and the next, in a left-to-right run). At
        // least one change in every case must be found; the count is printed.
        let offsets: Vec<usize> = case.text.char_indices().map(|(offset, _)| offset).collect();
        let rtl = golden.last().unwrap().cluster < golden.first().unwrap().cluster;
        let mut tried = 0;
        let mut found = 0;
        for position in 0..golden.len() {
            let index = offsets.binary_search(&golden[position].cluster).unwrap();
            let neighbours = [index.checked_sub(1), Some(index + 1)];
            for moved in neighbours.into_iter().flatten() {
                let Some(&new_cluster) = offsets.get(moved) else {
                    continue;
                };
                let mut changed_cluster = golden.clone();
                changed_cluster[position].cluster = new_cluster;
                // Only clusters in the order of the run: the shaper never returns others.
                let in_order = changed_cluster.windows(2).all(|pair| {
                    if rtl {
                        pair[0].cluster >= pair[1].cluster
                    } else {
                        pair[0].cluster <= pair[1].cluster
                    }
                });
                if !in_order || (!rtl && changed_cluster[0].cluster != 0) {
                    continue;
                }
                tried += 1;
                if !differences(font, case, &changed_cluster).is_empty() {
                    found += 1;
                }
            }
        }
        println!("{}: {found} of {tried} changed clusters found", case.name);
        assert!(
            found > 0,
            "{}: {found} of {tried} changed clusters were found",
            case.name
        );
    }
}

/// The whole of `text`, shaped as one slice.
fn shaped_slice(font: &TestFont, case: &Case) -> Arc<ShapedTextSlice> {
    let shaped = font.font.shape_text(case.text, &shaping_options(case));
    let character_count = shaped.character_count();
    ShapedTextSlicer::new(shaped)
        .slice_until_character_offset(character_count, TrailingWhiteSpace::default(), false)
        .expect("a slice")
}

#[test]
fn a_cut_takes_no_cluster_apart() {
    let cache = SkrifaFontCache::default();

    // Each syllable is two glyphs: the vowel sign, which is drawn before its letter, and
    // the letter. The sign alone would fit where the syllable does not.
    let devanagari = TestFont::new(NOTO_DEVANAGARI, 64, &cache);
    let slice = shaped_slice(
        &devanagari,
        &case("", NOTO_DEVANAGARI, "किकि", "Deva", false, "hi", &[]),
    );
    let glyphs: Vec<Au> = slice.glyphs().map(|glyph| glyph.advance()).collect();
    assert_eq!(glyphs.len(), 4);
    assert_eq!(
        slice.unbreakable_parts(),
        [(0..2, glyphs[0] + glyphs[1]), (2..4, glyphs[2] + glyphs[3])]
    );
    assert!(slice.truncated_to_advance(glyphs[0]).is_none());
    let kept = slice
        .truncated_to_advance(slice.total_advance() - Au(1))
        .expect("the first syllable");
    assert_eq!(kept.glyph_count(), 2);
    let (first, rest) = slice
        .split_at_advance(slice.total_advance() - Au(1), false)
        .expect("two syllables");
    assert_eq!((first.glyph_count(), rest.glyph_count()), (2, 2));
    assert_eq!(
        first.total_advance() + rest.total_advance(),
        slice.total_advance()
    );
    assert!(slice.split_at_advance(glyphs[0], false).is_none());
    let (first, _) = slice
        .split_at_advance(Au(0), true)
        .expect("at least one syllable");
    assert_eq!(first.glyph_count(), 2);
    assert!(
        slice
            .split_at_advance(slice.total_advance(), false)
            .is_none()
    );

    // Right to left, with two points that do not advance on the first letter.
    let hebrew = TestFont::new(DEJAVU, 64, &cache);
    let slice = shaped_slice(
        &hebrew,
        &case(
            "",
            DEJAVU,
            "\u{5e9}\u{5b8}\u{5c1}\u{5dc}",
            "Hebr",
            true,
            "he",
            &[],
        ),
    );
    let parts = slice.unbreakable_parts();
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|(_, advance)| *advance > Au(0)));
    let kept = slice
        .truncated_to_advance(slice.total_advance() - Au(1))
        .expect("the first letter");
    assert_eq!(kept.glyph_count(), parts[1].0.len());
    assert_eq!(kept.character_count().0, 3);
    assert_eq!(kept.total_advance(), parts[1].1);
    let (first, rest) = slice.split_at_advance(Au(0), true).expect("two letters");
    assert_eq!(first.total_advance(), parts[1].1);
    assert_eq!(rest.total_advance(), parts[0].1);
    assert_eq!(
        (first.character_count().0, rest.character_count().0),
        (3, 1)
    );
    assert_eq!(rest.glyphs().count(), parts[0].0.len());

    // A rest of nothing but trailing white space would be a line with nothing on it.
    for trailing_white_space in [
        TrailingWhiteSpace {
            removable: Utf32CodeUnits(1),
            ..Default::default()
        },
        TrailingWhiteSpace {
            hangable: Utf32CodeUnits(1),
            ..Default::default()
        },
    ] {
        let shaped = devanagari.font.shape_text(
            "कि ",
            &shaping_options(&case("", NOTO_DEVANAGARI, "कि ", "Deva", false, "hi", &[])),
        );
        let slice = ShapedTextSlicer::new(shaped)
            .slice_until_character_offset(Utf32CodeUnits(3), trailing_white_space, false)
            .expect("a slice");
        assert!(slice.split_at_advance(Au(0), true).is_none());
    }
}

#[test]
fn character_counts_follow_the_clusters() {
    let glyph = |glyph_id, cluster| GoldenGlyph {
        glyph_id,
        cluster,
        x_advance: 0,
    };
    // Left to right, "abc": one glyph each.
    assert_eq!(
        expected_character_counts("abc", &[glyph(1, 0), glyph(2, 1), glyph(3, 2)]),
        [1, 1, 1]
    );
    // Left to right: a ligature of "ab" is one glyph of two characters; "c" has two glyphs.
    assert_eq!(
        expected_character_counts("abc", &[glyph(1, 0), glyph(2, 2), glyph(3, 2)]),
        [2, 1, 0]
    );
    // Right to left, "abc" shaped as c, b, a.
    assert_eq!(
        expected_character_counts("abc", &[glyph(3, 2), glyph(2, 1), glyph(1, 0)]),
        [1, 1, 1]
    );
    // Right to left: "c" is one glyph; "ab" are one cluster of two glyphs.
    assert_eq!(
        expected_character_counts("abc", &[glyph(9, 2), glyph(8, 0), glyph(7, 0)]),
        [1, 2, 0]
    );
}
