// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Parts of this file are taken from Servo's components/fonts/platform/freetype/font.rs
// (the Servo Project Developers), under the same licence.

//! [`PlatformFont`] for Linux, Android, FreeBSD and OpenHarmony, read with Skrifa.
//!
//! This backend replaced Servo's FreeType backend (the file above, which step 6 of
//! `docs/design/fonts-skrifa.md` removed), and what that returned is what this one
//! returns too, to the precision that `preck/fonts-check` records (its table of the figures
//! that FreeType gave for the repository's test fonts, taken before the FreeType backend was
//! removed), because the default shaper asks the backend for the advance of every glyph and a
//! different advance moves every line of text. Where FreeType's numbers came from its own
//! arithmetic, this file repeats that arithmetic on the numbers Skrifa reads:
//!
//! * FreeType scales a font unit to 1/64 of a pixel with a 16.16 fixed-point factor
//!   ([`div_fix`], [`mul_fix`]). Each coordinate is rounded once, to 1/64 of a pixel.
//! * With the hinting that Linux asks for (light), FreeType returns every advance as a whole
//!   number of pixels, and the first version of this backend did the same (step 1 of the plan:
//!   the advance in 1/64 of a pixel, rounded half up). Step 5 dropped that: the advance is what
//!   the font states, to 1/64 of a pixel, with or without hinting. The glyphs are still drawn
//!   hinted; only their advances are not rounded.
//! * The ink box of a glyph is the box of the points of the unhinted outline, which Skrifa's
//!   `extents` does not give for a TrueType font (it gives the box stated in the glyph's
//!   header, which is looser in some fonts). The box is measured from the outline here.
//! * Synthetic bold adds one forty-eighth of the em to the advance, as WebRender's
//!   `mozilla_glyphslot_embolden_less` does.
//!
//! * A font with bitmap strikes and no outlines to scale (colour emoji: `CBDT`, `sbix`) is
//!   read as FreeType reads it: the strike nearest to the size asked for is used, and its
//!   measurements are scaled to the size asked for (`bitmap.rs`, step 2 of the plan).
//!
//! Not done: a font that has neither outlines nor bitmaps is refused, and the engine falls back
//! to another font. FreeType's use of a strike of a font that also has outlines is not copied
//! (see `bitmap.rs`).

use std::fmt;
use std::fs::File;
use std::sync::{Arc, OnceLock};

use app_units::Au;
use euclid::default::{Point2D, Rect, Size2D};
use fonts_traits::{FontDataAndIndex, FontIdentifier, LocalFontIdentifier, SkrifaFont};
use log::debug;
use memmap2::Mmap;
use read_fonts::TableProvider;
use read_fonts::types::Tag;
use skrifa::font::glyph::outline::ControlBoundsSink;
use skrifa::font::{Blob, Variation};
use skrifa::{DrawMemory, GlyphId, ScalerFont};
use style::Zero;
use webrender_api::{FontHinting, FontInstanceFlags, FontInstancePlatformOptions};

use crate::FontData;
use crate::font::{FontMetrics, FontTableMethods, FractionalPixel, PlatformFontMethods};
use crate::platform::skrifa::bitmap::{BitmapFont, LineMetrics, Selected};

/// The hinting that WebRender is asked to use: light, which is what most Linux distributions use
/// by default. There is no system setting to read it from (Fontconfig's is not consulted). On
/// Android and OpenHarmony, whose screens are dense, there is none.
#[cfg(not(any(target_os = "android", target_env = "ohos")))]
const HINTING_STYLE: FontHinting = FontHinting::Light;
#[cfg(any(target_os = "android", target_env = "ohos"))]
const HINTING_STYLE: FontHinting = FontHinting::None;

/// FreeType's `FT_DivFix`: `a / b` as a 16.16 fixed-point number, rounded to nearest.
pub(super) fn div_fix(a: i64, b: i64) -> i64 {
    if b == 0 {
        return 0;
    }
    let negative = (a < 0) != (b < 0);
    let (a, b) = (a.abs(), b.abs());
    let quotient = ((a << 16) + b / 2) / b;
    if negative { -quotient } else { quotient }
}

/// FreeType's `FT_MulFix`: `a * b / 65536`, rounded to nearest, halves away from zero.
pub(super) fn mul_fix(a: i64, b: i64) -> i64 {
    let negative = (a < 0) != (b < 0);
    let product = (a.abs() * b.abs() + 0x8000) >> 16;
    if negative { -product } else { product }
}

/// A table of the font's file: the font's bytes and the tag of the table, which is read from
/// the bytes when it is asked for. The trait [`PlatformFontMethods`] names the table type of the
/// backend that is chosen.
#[derive(Debug)]
pub struct FontTable {
    data: FontDataAndIndex,
    tag: Tag,
}

impl FontTableMethods for FontTable {
    fn buffer(&self) -> &[u8] {
        let font_ref = self.data.font_ref().expect("Font checked before creating");
        let table_data = font_ref
            .table_data(self.tag)
            .expect("Table existence checked before creating");
        table_data.as_bytes()
    }
}

pub struct PlatformFont {
    /// The font at its default location, shared with the rest of the engine through
    /// [`PlatformFontMethods::create_skrifa_font`].
    default_font: Arc<SkrifaFont>,
    /// The font at the location that the variations ask for. The same as `default_font` when
    /// there are none.
    font: Arc<SkrifaFont>,
    /// The bytes of the font, for the tables that are read directly.
    data_and_index: FontDataAndIndex,
    /// The size asked for, zero if none was.
    size: Au,
    synthetic_bold: bool,
    /// Draws the outlines in font units, for the ink boxes. Made when first needed.
    outlines: OnceLock<ScalerFont>,
    /// Set if the font is of bitmaps, which FreeType does not scale: what is asked of the font
    /// is then answered from the strike that the size selects, not from outlines.
    bitmaps: Option<Bitmaps>,
}

/// A font of bitmaps, and the strike that was chosen for its size.
struct Bitmaps {
    font: BitmapFont,
    /// `None` if no size was asked for.
    selected: Option<Selected>,
}

impl fmt::Debug for PlatformFont {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlatformFont")
            .field("size", &self.size)
            .field("synthetic_bold", &self.synthetic_bold)
            .finish_non_exhaustive()
    }
}

impl PlatformFont {
    fn new(
        data_and_index: FontDataAndIndex,
        requested_size: Option<Au>,
    ) -> Result<PlatformFont, &'static str> {
        let Some(default_font) = SkrifaFont::new(
            Blob::Shared(Arc::new(data_and_index.data.clone())),
            data_and_index.index,
        ) else {
            return Err("Could not read font with Skrifa");
        };
        let bitmaps = data_and_index
            .font_ref()
            .ok()
            .as_ref()
            .and_then(BitmapFont::new)
            .map(|font| Bitmaps {
                selected: requested_size.map(|size| font.select_strike(size)),
                font,
            });
        if bitmaps.is_none() && default_font.outline_glyphs().is_empty() {
            return Err("The font has neither outlines nor bitmap strikes");
        }
        Ok(PlatformFont {
            font: default_font.clone(),
            default_font,
            data_and_index,
            size: requested_size.unwrap_or_else(Au::zero),
            synthetic_bold: false,
            outlines: OnceLock::new(),
            bitmaps,
        })
    }

    /// The size in 1/64 of a pixel, rounded as `FT_Set_Char_Size` is given it by the FreeType
    /// backend.
    fn size_in_26_dot_6(&self) -> i64 {
        (self.size.to_f64_px() * 64.0 + 0.5) as i64
    }

    /// FreeType's scale: 1/64 of a pixel per font unit, as a 16.16 number.
    fn scale(&self) -> i64 {
        div_fix(
            self.size_in_26_dot_6(),
            i64::from(self.font.units_per_em().max(1)),
        )
    }

    /// A length in font units, in 1/64 of a pixel, as FreeType scales it.
    fn scaled(&self, units: f64) -> i64 {
        mul_fix(units.round() as i64, self.scale())
    }

    /// What synthetic bold adds to an advance, in 1/64 of a pixel: one forty-eighth of the em.
    fn synthetic_bold_strength(&self) -> i64 {
        mul_fix(i64::from(self.font.units_per_em()), self.scale()) / 48
    }

    fn outlines(&self) -> &ScalerFont {
        self.outlines
            .get_or_init(|| ScalerFont::force_unhinted(skrifa::Font::clone(&self.font), None))
    }

    /// Ascent, descent and line gap in font units, the way FreeType picks them for a font with
    /// `OpenType` tables: the horizontal header, or, if that is empty, the typographic or the
    /// Windows values of `OS/2`.
    fn line(&self) -> (f64, f64, f64) {
        let metrics = self.font.metrics();
        let line = [metrics.hhea_line, metrics.typo_line]
            .into_iter()
            .flatten()
            .find(|line| !line.ascender.to_f64().is_zero() || !line.descender.to_f64().is_zero());
        if let Some(line) = line {
            return (
                line.ascender.to_f64(),
                line.descender.to_f64(),
                line.line_gap.to_f64(),
            );
        }
        metrics.win_line.map_or((0.0, 0.0, 0.0), |line| {
            (line.ascender.to_f64(), line.descender.to_f64(), 0.0)
        })
    }

    /// The measurements of the whole font for a font that FreeType scales: from its outlines'
    /// tables, at the size asked for.
    fn outline_line_metrics(&self) -> LineMetrics {
        let global = self.font.metrics();
        let units_per_em = f64::from(self.font.units_per_em());

        // The scale in pixels per font unit, from the same 16.16 number FreeType uses.
        let y_scale = self.scale() as f64 / 65536.0 / 64.0;

        let (ascender, descender, line_gap) = self.line();
        let max_advance = global
            .max_h_advance
            .map_or(0.0, |advance| advance.to_f64() * y_scale);
        let max_ascent = ascender * y_scale;
        let max_descent = -descender * y_scale;
        let line_height = (ascender - descender + line_gap) * y_scale;
        let em_height = units_per_em * y_scale;

        // Skrifa reports the top edge of the underline, FreeType and so the FreeType backend
        // its centre (plus half a pixel, which is kept: the layout code was written for it).
        let (underline_size, underline_centre) =
            self.font
                .style_metrics()
                .underline
                .map_or((0.0, 0.0), |underline| {
                    let thickness = underline.thickness.to_f64();
                    (
                        thickness * y_scale,
                        (underline.position.to_f64() - thickness / 2.0) * y_scale,
                    )
                });
        let underline_offset = underline_centre + 0.5;

        LineMetrics {
            max_advance,
            max_ascent,
            max_descent,
            line_height,
            em_height,
            y_scale,
            underline_size,
            underline_offset,
        }
    }
}

impl PlatformFontMethods for PlatformFont {
    fn new_from_data(
        _font_identifier: FontIdentifier,
        font_data: &FontData,
        requested_size: Option<Au>,
    ) -> Result<PlatformFont, &'static str> {
        Self::new(
            FontDataAndIndex {
                data: font_data.clone(),
                index: 0,
            },
            requested_size,
        )
    }

    const LOCAL_FONTS_FROM_DATA: bool = true;

    fn new_from_local_font_data(
        font_identifier: LocalFontIdentifier,
        font_data: &FontData,
        requested_size: Option<Au>,
    ) -> Result<PlatformFont, &'static str> {
        // The bytes are those that the system font service read: this process opens no file.
        Self::new(
            FontDataAndIndex {
                data: font_data.clone(),
                index: font_identifier.index(),
            },
            requested_size,
        )
    }

    fn new_from_local_font_identifier(
        font_identifier: LocalFontIdentifier,
        requested_size: Option<Au>,
    ) -> Result<PlatformFont, &'static str> {
        let Ok(memory_mapped_font_data) = File::open(&*font_identifier.path)
            .and_then(|file| unsafe { Mmap::map(&file) })
            .map(Arc::new)
        else {
            return Err("Could not memory map font");
        };

        Self::new(
            FontDataAndIndex {
                data: FontData::MemoryMapped(memory_mapped_font_data),
                index: font_identifier.index(),
            },
            requested_size,
        )
    }

    fn create_skrifa_font(&self) -> Option<Arc<SkrifaFont>> {
        Some(self.default_font.clone())
    }

    fn copy_with_variations(mut self, variations: &[Variation]) -> Result<Self, &'static str> {
        // The same instance that `Font::new` builds for itself, so that this backend and the
        // shaper read the font at the same place in its design space.
        self.font = Arc::new(
            self.default_font
                .instance_builder()
                .variations(variations.iter().cloned())
                .build()
                .into(),
        );
        self.outlines = OnceLock::new();
        Ok(self)
    }

    fn copy_with_synthetic_bold(mut self) -> Result<Self, &'static str> {
        self.synthetic_bold = true;
        Ok(self)
    }

    fn glyph_index(&self, codepoint: char) -> Option<GlyphId> {
        let glyph = self
            .font
            .charmap()
            .map_unicode(codepoint)
            .filter(|glyph| *glyph != GlyphId::NOTDEF);
        if glyph.is_none() {
            debug!(
                "Invalid codepoint: U+{:04X} ('{}')",
                codepoint as u32, codepoint
            );
        }
        glyph
    }

    fn glyph_h_advance(&self, glyph: GlyphId) -> Option<FractionalPixel> {
        if glyph.to_u32() >= self.font.num_glyphs() {
            debug!("Unable to load glyph {glyph}.");
            return None;
        }

        if let Some(bitmaps) = &self.bitmaps {
            let font_ref = self.data_and_index.font_ref().ok()?;
            return bitmaps.font.h_advance(
                &font_ref,
                bitmaps.selected.as_ref(),
                self.size,
                glyph,
                self.synthetic_bold,
            );
        }

        let units = self.font.glyph_metrics().h_advance_exact(glyph).to_f64();
        // Not rounded to a whole pixel, as FreeType does with light hinting (step 5 of the plan).
        let mut advance = self.scaled(units);
        if self.synthetic_bold {
            advance += self.synthetic_bold_strength();
        }
        Some(advance as f64 / 64.0)
    }

    fn metrics(&self) -> FontMetrics {
        let font_ref = self.data_and_index.font_ref();

        let LineMetrics {
            max_advance,
            max_ascent,
            max_descent,
            line_height,
            em_height,
            y_scale,
            underline_size,
            underline_offset,
        } = match (&self.bitmaps, &font_ref) {
            (Some(bitmaps), Ok(font_ref)) => {
                bitmaps
                    .font
                    .line_metrics(font_ref, bitmaps.selected.as_ref(), self.size)
            },
            _ => self.outline_line_metrics(),
        };

        // 'leading' is supposed to be the vertical distance between two baselines,
        // reflected by the height attribute in freetype. On OS X (w/ CTFont),
        // leading represents the distance between the bottom of a line descent to
        // the top of the next line's ascent or: (line_height - ascent - descent),
        // see http://stackoverflow.com/a/5635981 for CTFont implementation.
        // Convert using a formula similar to what CTFont returns for consistency.
        let leading = line_height - (max_ascent + max_descent);

        // The default values for strikeout size and offset. Use OpenType spec's suggested position
        // for Roman font as the default for offset.
        let mut strikeout_size = underline_size;
        let mut strikeout_offset = em_height * 409.0 / 2048.0 + 0.5 * strikeout_size;

        // CSS 2.1, section 4.3.2 Lengths: "In the cases where it is
        // impossible or impractical to determine the x-height, a value of
        // 0.5em should be used."
        let mut x_height = 0.5 * em_height;
        let mut average_advance = 0.0;

        if let Ok(os2) = font_ref.and_then(|font_ref| font_ref.os2()) {
            let y_strikeout_size = os2.y_strikeout_size();
            let y_strikeout_position = os2.y_strikeout_position();
            if !y_strikeout_size.is_zero() && !y_strikeout_position.is_zero() {
                strikeout_size = y_strikeout_size as f64 * y_scale;
                strikeout_offset = y_strikeout_position as f64 * y_scale;
            }

            let sx_height = os2.sx_height().unwrap_or(0);
            if !sx_height.is_zero() {
                x_height = sx_height as f64 * y_scale;
            }

            let x_average_char_width = os2.x_avg_char_width();
            if !x_average_char_width.is_zero() {
                average_advance = x_average_char_width as f64 * y_scale;
            }
        }

        if average_advance.is_zero() {
            average_advance = self
                .glyph_index('0')
                .and_then(|idx| self.glyph_h_advance(idx))
                .unwrap_or(max_advance);
        }

        let zero_advance = self
            .glyph_index('0')
            .and_then(|idx| self.glyph_h_advance(idx))
            .map(Au::from_f64_px);
        let ic_advance = self
            .glyph_index('\u{6C34}')
            .and_then(|idx| self.glyph_h_advance(idx))
            .map(Au::from_f64_px);
        let space_advance = self
            .glyph_index(' ')
            .and_then(|idx| self.glyph_h_advance(idx))
            .unwrap_or(average_advance);

        FontMetrics {
            underline_size: Au::from_f64_px(underline_size),
            underline_offset: Au::from_f64_px(underline_offset),
            strikeout_size: Au::from_f64_px(strikeout_size),
            strikeout_offset: Au::from_f64_px(strikeout_offset),
            leading: Au::from_f64_px(leading),
            x_height: Au::from_f64_px(x_height),
            em_size: Au::from_f64_px(em_height),
            ascent: Au::from_f64_px(max_ascent),
            descent: Au::from_f64_px(max_descent),
            max_advance: Au::from_f64_px(max_advance),
            average_advance: Au::from_f64_px(average_advance),
            line_height: Au::from_f64_px(line_height),
            zero_advance,
            ic_advance,
            space_advance: Au::from_f64_px(space_advance),
        }
    }

    fn table_for_tag(&self, tag: Tag) -> Option<FontTable> {
        let font_ref = self.data_and_index.font_ref().ok()?;
        let _table_data = font_ref.table_data(tag)?;
        Some(FontTable {
            data: self.data_and_index.clone(),
            tag,
        })
    }

    fn typographic_bounds(&self, glyph_id: GlyphId) -> Rect<f32> {
        if glyph_id.to_u32() >= self.font.num_glyphs() {
            debug!("Unable to load glyph {glyph_id}.");
            return Rect::default();
        }

        if let Some(bitmaps) = &self.bitmaps {
            let Ok(font_ref) = self.data_and_index.font_ref() else {
                return Rect::default();
            };
            return bitmaps
                .font
                .bounds(&font_ref, bitmaps.selected.as_ref(), glyph_id);
        }

        // Measure the outline, as FreeType does, rather than read the box that the glyph's
        // header states (`glyph_metrics().extents()`), which is looser in some fonts.
        let mut bounds = ControlBoundsSink::new();
        let drawn = self
            .outlines()
            .outline(glyph_id)
            .map(|outline| outline.draw(DrawMemory::Scratch, &mut bounds));
        let Some(Ok(_)) = drawn else {
            // No outline: a glyph with nothing to draw, such as a space, has no ink.
            return Rect::default();
        };
        let Some(bounds) = bounds.bounding_box() else {
            return Rect::default();
        };

        let edge = |units: f32| self.scaled(f64::from(units)) as f32;
        let (left, bottom) = (edge(bounds.x_min), edge(bounds.y_min));
        let (right, top) = (edge(bounds.x_max), edge(bounds.y_max));
        Rect::new(
            Point2D::new(left, bottom),
            Size2D::new(right - left, top - bottom),
        ) * (1. / 64.)
    }

    fn webrender_font_instance_flags(&self) -> FontInstanceFlags {
        // On other platforms, we only pass this when we know that we are loading a font with
        // color characters, but not passing this flag simply *prevents* WebRender from
        // loading bitmaps. There's no harm to always passing it.
        let mut flags = FontInstanceFlags::EMBEDDED_BITMAPS;

        // TODO: Add support for synthetic italics.
        // <https://github.com/servo/servo/issues/39637>
        if self.synthetic_bold {
            flags |= FontInstanceFlags::SYNTHETIC_BOLD;
        }

        flags
    }

    fn webrender_font_instance_platform_options(&self) -> FontInstancePlatformOptions {
        FontInstancePlatformOptions {
            hinting: HINTING_STYLE,
            ..Default::default()
        }
    }
}
