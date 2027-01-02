// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Paints the page into a PDF (`docs/design/printing.md`), a third [`PaintTraversalHandler`]
//! beside the display list and hit testing. It paints the text and the lines of its
//! decorations, where they are in the page that is scrolled to its top; boxes and pictures come
//! with the next steps.
//!
//! Each glyph is given the characters that it was shaped from, so that the text can be
//! searched and copied. That is the text as layout has it: what `text-transform` and
//! `-webkit-text-security` made of the page's, so a password stays hidden.

use std::ops::Range;
use std::sync::Arc;

use app_units::Au;
use euclid::default::Transform2D;
use fonts::{Font, FontRef, GlyphInfo};
use krilla::color::rgb;
use krilla::geom::{PathBuilder, Point, Rect, Transform};
use krilla::num::NormalizedF32;
use krilla::paint::{Fill, LineCap, Stroke, StrokeDash};
use krilla::surface::Surface;
use krilla::text::{GlyphId, KrillaGlyph};
use paint_api::display_list::{ScrollTree, SpatialTreeNodeInfo};
use rustc_hash::FxHashMap;
use servo_base::id::ScrollTreeNodeId;
use servo_geometry::FastLayoutTransform;
use style::Zero;
use style::computed_values::text_decoration_style::T as TextDecorationStyle;
use style::computed_values::visibility::T as Visibility;
use style::values::computed::TextDecorationLine;

use super::paint_traversal::{PaintTraversal, PaintTraversalHandler, TraversalState};
use super::{DecorationLine, StackingContext, StackingContextTree, rgba};
use crate::flow::inline::TypesetOrientation;
use crate::fragment_tree::{BoxFragmentWithStyle, TextFragment};
use crate::geom::{PhysicalPoint, PhysicalRect};
use crate::style_ext::ComputedValuesExt;

/// What the fonts slant by when they have no italic of their own, as an angle.
const DEFAULT_OBLIQUE_DEGREES: f32 = 14.0;

/// Paints what is in `stacking_context_tree` onto `surface`, whose unit is a CSS pixel.
pub(crate) fn paint_pdf_page(surface: &mut Surface, stacking_context_tree: &StackingContextTree) {
    let paint_info = &stacking_context_tree.paint_info;
    let mut painter = PdfPainter {
        surface,
        scroll_tree: &paint_info.scroll_tree,
        root_scroll_node_id: paint_info.root_scroll_node_id,
        fonts: Default::default(),
        character_offsets: Default::default(),
    };
    PaintTraversal::traverse(&stacking_context_tree.root_stacking_context, &mut painter);
}

struct PdfPainter<'a, 'surface> {
    surface: &'a mut Surface<'surface>,
    scroll_tree: &'a ScrollTree,
    root_scroll_node_id: ScrollTreeNodeId,
    /// The fonts of the PDF by the font of layout; `None` for one that cannot be written.
    fonts: FxHashMap<*const Font, Option<krilla::text::Font>>,
    /// For each text of an inline formatting context, the byte offset of each of its
    /// characters and of its end.
    character_offsets: FxHashMap<*const String, Vec<usize>>,
}

/// A glyph and where it is along the line, from the start of the fragment's glyphs.
struct PlacedGlyph {
    glyph: KrillaGlyph,
    start: Au,
    advance: Au,
    /// Whether it shares its characters with no other glyph.
    alone: bool,
}

impl PdfPainter<'_, '_> {
    /// From the coordinates of the spatial node `id` to those of the page, which is scrolled
    /// to its top. Boxes that scroll show what they show now; a 3D transform is flattened.
    fn transform_of(&self, id: ScrollTreeNodeId) -> Transform2D<f32> {
        let mut transform = Transform2D::identity();
        let mut next = Some(id);
        while let Some(id) = next {
            let node = self.scroll_tree.get_node(id);
            let to_parent = match &node.info {
                SpatialTreeNodeInfo::ReferenceFrame(frame) => {
                    let own = match frame.transform {
                        FastLayoutTransform::Offset(offset) => {
                            Transform2D::translation(offset.x, offset.y)
                        },
                        FastLayoutTransform::Transform { transform, .. } => Transform2D::new(
                            transform.m11,
                            transform.m12,
                            transform.m21,
                            transform.m22,
                            transform.m41,
                            transform.m42,
                        ),
                    };
                    own.then_translate(euclid::vec2(frame.origin.x, frame.origin.y))
                },
                SpatialTreeNodeInfo::Scroll(scroll) if id != self.root_scroll_node_id => {
                    Transform2D::translation(-scroll.offset.x, -scroll.offset.y)
                },
                SpatialTreeNodeInfo::Scroll(_) | SpatialTreeNodeInfo::Sticky(_) => {
                    Transform2D::identity()
                },
            };
            transform = transform.then(&to_parent);
            next = node.parent;
        }
        transform
    }

    fn font(&mut self, font: &FontRef) -> Option<krilla::text::Font> {
        self.fonts
            .entry(Arc::as_ptr(&**font))
            .or_insert_with(|| {
                let data_and_index = font
                    .font_data_and_index()
                    .inspect_err(|error| log::warn!("No bytes of a font for the PDF: {error:?}"))
                    .ok()?;
                let variations: Vec<_> = font
                    .variations()
                    .map(|(tag, value)| (krilla::text::Tag::new(&tag), value))
                    .collect();
                let data: Arc<dyn AsRef<[u8]> + Send + Sync> =
                    Arc::new(data_and_index.data.clone());
                let pdf_font = krilla::text::Font::new_variable(
                    data.into(),
                    data_and_index.index,
                    &variations,
                );
                if pdf_font.is_none() {
                    log::warn!("A font cannot be written into the PDF: {font:?}");
                }
                pdf_font
            })
            .clone()
    }

    /// The characters that the glyphs of `fragment` were shaped from, and the glyphs with their
    /// places and their ranges of bytes in those characters.
    fn place_glyphs(&mut self, fragment: &TextFragment, size: f32) -> (String, Vec<PlacedGlyph>) {
        let Some(slice) = fragment.shaped_text_slice.as_ref() else {
            return Default::default();
        };
        let run_data = &fragment.run_data;
        let Some(text_content) = run_data.text_content.get() else {
            return Default::default();
        };
        let offsets = self
            .character_offsets
            .entry(Arc::as_ptr(&run_data.text_content).cast::<String>())
            .or_insert_with(|| {
                text_content
                    .char_indices()
                    .map(|(offset, _)| offset)
                    .chain(std::iter::once(text_content.len()))
                    .collect()
            });

        let character_count = slice.character_count().0 as usize;
        let first = run_data.character_range_in_ifc_text.start.0 as usize +
            fragment.character_range_in_dom_node.start.0 as usize;
        let byte_of =
            |character: usize| offsets[(first + character).min(offsets.len().saturating_sub(1))];
        let start_byte = byte_of(0);
        let text = text_content[start_byte..byte_of(character_count)].to_owned();

        let glyphs: Vec<GlyphInfo> = slice.glyphs().collect();
        let right_to_left = slice.is_rtl();
        // Glyphs are stored from left to right, and those of a cluster side by side.
        let mut character = if right_to_left { character_count } else { 0 };
        let mut placed = Vec::with_capacity(glyphs.len());
        let mut start = Au::zero();
        let mut next = 0;
        while next < glyphs.len() {
            let end = (next + 1..glyphs.len())
                .find(|&index| glyphs[index].starts_cluster())
                .unwrap_or(glyphs.len());
            let count: usize = glyphs[next..end]
                .iter()
                .map(|glyph| glyph.character_count().0 as usize)
                .sum();
            let range: Range<usize> = if right_to_left {
                let before = character.saturating_sub(count);
                let range = before..character;
                character = before;
                range
            } else {
                let after = (character + count).min(character_count);
                let range = character..after;
                character = after;
                range
            };
            let range = byte_of(range.start) - start_byte..byte_of(range.end) - start_byte;

            for glyph in &glyphs[next..end] {
                let mut advance = glyph.advance();
                if glyph.char_is_word_separator() {
                    advance += fragment.justification_adjustment;
                }
                let offset = glyph.offset().unwrap_or_default();
                placed.push(PlacedGlyph {
                    glyph: KrillaGlyph::new(
                        GlyphId::new(glyph.id().to_u32()),
                        advance.to_f32_px() / size,
                        offset.x.to_f32_px() / size,
                        -offset.y.to_f32_px() / size,
                        0.,
                        range.clone(),
                        None,
                    ),
                    start,
                    advance,
                    alone: end - next == 1,
                });
                start += advance;
            }
            next = end;
        }
        (text, placed)
    }

    /// The glyphs of `fragment`, whose baseline begins at `origin`.
    fn draw_text(&mut self, fragment: &TextFragment, origin: PhysicalPoint<Au>) {
        let size = fragment.font.descriptor.pt_size.to_f32_px();
        if size <= 0. {
            return;
        }
        let Some(font) = self.font(&fragment.font) else {
            return;
        };
        let (text, mut glyphs) = self.place_glyphs(fragment, size);
        if let Some(cut) = &fragment.text_overflow_cut {
            let end = cut.glyphs.end.min(glyphs.len());
            glyphs.truncate(end);
            glyphs.drain(..cut.glyphs.start.min(end));
        }
        if glyphs.is_empty() {
            return;
        }

        let style = fragment.style();
        let color = rgba(style.resolve_color(style.get__webkit_text_fill_color()));
        let (paint, opacity) = paint_of(color);
        self.surface.set_fill(Some(Fill {
            paint: paint.into(),
            opacity,
            rule: Default::default(),
        }));
        if fragment.font.synthetic_bold() {
            self.surface.set_stroke(Some(Stroke {
                paint: paint.into(),
                // Half of it lies outside the shape, so the glyph grows by a forty-eighth of
                // the em, as its advance does.
                width: size / 48.,
                opacity,
                ..Default::default()
            }));
        }

        let x = origin.x.to_f32_px();
        let y = origin.y.to_f32_px();
        let mut pushed = 0;
        // Sideways text is painted as a horizontal line, turned about its start.
        let turned = match fragment.orientation {
            TypesetOrientation::Horizontal | TypesetOrientation::VerticalUpright => None,
            TypesetOrientation::VerticalSidewaysRight => {
                Some(Transform::from_row(0., 1., -1., 0., x + y, y - x))
            },
            TypesetOrientation::VerticalSidewaysLeft => {
                Some(Transform::from_row(0., -1., 1., 0., x - y, y + x))
            },
        };
        if let Some(turned) = turned {
            self.surface.push_transform(&turned);
            pushed += 1;
        }
        if fragment.synthetic_oblique {
            let slant = DEFAULT_OBLIQUE_DEGREES.to_radians().tan();
            self.surface
                .push_transform(&Transform::from_row(1., 0., -slant, 1., slant * y, 0.));
            pushed += 1;
        }

        if fragment.orientation == TypesetOrientation::VerticalUpright {
            // Each glyph follows the one before it downwards. Its offset, shaped from top to
            // bottom, already puts it in the middle of the line and below that point. One call
            // for all of them, so that a cluster of several gives its characters once.
            let column: Vec<KrillaGlyph> = glyphs
                .iter()
                .map(|placed| {
                    let mut glyph = placed.glyph.clone();
                    glyph.x_advance = 0.;
                    // Upwards is positive here.
                    glyph.y_advance = -placed.advance.to_f32_px() / size;
                    glyph
                })
                .collect();
            self.surface.draw_glyphs(
                Point::from_xy(x, y + glyphs[0].start.to_f32_px()),
                &column,
                font,
                &text,
                size,
                false,
            );
        } else {
            let right_to_left = fragment
                .shaped_text_slice
                .as_ref()
                .is_some_and(|slice| slice.is_rtl());
            let mut first = 0;
            while first < glyphs.len() {
                let end = run_end(&glyphs, first, right_to_left);
                let run: Vec<KrillaGlyph> = glyphs[first..end]
                    .iter()
                    .map(|placed| placed.glyph.clone())
                    .collect();
                self.surface.draw_glyphs(
                    Point::from_xy(x + glyphs[first].start.to_f32_px(), y),
                    &run,
                    font.clone(),
                    &text,
                    size,
                    false,
                );
                first = end;
            }
        }

        for _ in 0..pushed {
            self.surface.pop();
        }
        self.surface.set_stroke(None);
    }

    /// The lines of `kind` that the boxes around `fragment` give it.
    fn draw_decorations(
        &mut self,
        fragment: &TextFragment,
        state: &TraversalState,
        baseline: &euclid::default::Box2D<Au>,
        kind: TextDecorationLine,
    ) {
        let metrics = fragment.font.metrics(fragment.style().typographic_mode());
        for decoration in state.text_decorations.0.iter() {
            // One CSS pixel is what lines are made whole numbers of on paper.
            let Some(line) =
                fragment.decoration_line(decoration, kind, &baseline.cast_unit(), metrics, 1.)
            else {
                continue;
            };
            let horizontal = fragment.style().writing_mode.is_horizontal();
            for rect in std::iter::once(line.rect).chain(line.second_rect) {
                self.draw_line(&line, rect.cast_unit(), horizontal);
            }
        }
        self.surface.set_fill(None);
        self.surface.set_stroke(None);
    }

    fn draw_line(
        &mut self,
        line: &DecorationLine,
        rect: euclid::default::Box2D<Au>,
        horizontal: bool,
    ) {
        let (paint, opacity) = paint_of(rgba(line.color));
        let (mut left, mut top) = (rect.min.x.to_f32_px(), rect.min.y.to_f32_px());
        let (mut right, mut bottom) = (rect.max.x.to_f32_px(), rect.max.y.to_f32_px());
        // The drawing is that of a horizontal line; a vertical one has its axes exchanged.
        if !horizontal {
            (left, top, right, bottom) = (top, left, bottom, right);
        }
        let point = |x: f32, y: f32| if horizontal { (x, y) } else { (y, x) };
        let middle = (top + bottom) / 2.;
        let mut path = PathBuilder::new();
        let stroke = |width: f32| Stroke {
            paint: paint.into(),
            width,
            opacity,
            ..Default::default()
        };

        let (fill, stroke) = match line.style {
            TextDecorationStyle::Dashed | TextDecorationStyle::Dotted => {
                let thickness = bottom - top;
                let (x, y) = point(left, middle);
                path.move_to(x, y);
                let (x, y) = point(right, middle);
                path.line_to(x, y);
                let mut stroke = stroke(thickness);
                stroke.dash = Some(if line.style == TextDecorationStyle::Dotted {
                    stroke.line_cap = LineCap::Round;
                    StrokeDash {
                        array: vec![0., 2. * thickness],
                        offset: 0.,
                    }
                } else {
                    StrokeDash {
                        array: vec![3. * thickness, 3. * thickness],
                        offset: 0.,
                    }
                });
                (None, Some(stroke))
            },
            TextDecorationStyle::Wavy => {
                // Half a wave up and half a wave down, each twice as long as the line is thick.
                let step = (2. * line.wavy_thickness).max(1.);
                let (x, y) = point(left, middle);
                path.move_to(x, y);
                let mut at = left;
                let mut up = -1.;
                while at < right {
                    let (x1, y1) = point(at + step / 2., middle + up * line.wavy_thickness);
                    let (x2, y2) = point(at + step, middle);
                    path.quad_to(x1, y1, x2, y2);
                    at += step;
                    up = -up;
                }
                (None, Some(stroke(line.wavy_thickness)))
            },
            _ => {
                let (x0, y0) = point(left, top);
                let (x1, y1) = point(right, bottom);
                let Some(rect) = Rect::from_ltrb(x0, y0, x1, y1) else {
                    return;
                };
                path.push_rect(rect);
                (
                    Some(Fill {
                        paint: paint.into(),
                        opacity,
                        rule: Default::default(),
                    }),
                    None,
                )
            },
        };
        let Some(path) = path.finish() else {
            return;
        };
        self.surface.set_fill(fill);
        self.surface.set_stroke(stroke);
        self.surface.draw_path(&path);
    }
}

/// Where the run of glyphs that begins at `first` ends. The PDF library writes right-to-left
/// text as such only where each glyph of what it is given has characters of its own, so there
/// the glyphs of a cluster with several are given to it apart from the others.
fn run_end(glyphs: &[PlacedGlyph], first: usize, right_to_left: bool) -> usize {
    if !right_to_left {
        return glyphs.len();
    }
    let start = &glyphs[first];
    (first + 1..glyphs.len())
        .find(|&index| {
            if start.alone {
                !glyphs[index].alone
            } else {
                glyphs[index].glyph.text_range != start.glyph.text_range
            }
        })
        .unwrap_or(glyphs.len())
}

fn paint_of(color: webrender_api::ColorF) -> (rgb::Color, NormalizedF32) {
    let byte = |channel: f32| (channel * 255.).round() as u8;
    (
        rgb::Color::new(byte(color.r), byte(color.g), byte(color.b)),
        NormalizedF32::new(color.a).unwrap_or(NormalizedF32::ONE),
    )
}

impl PaintTraversalHandler for PdfPainter<'_, '_> {
    type StackingContextState = ();

    fn visit_stacking_context(&mut self, _: &StackingContext) {}

    fn leave_stacking_context(&mut self, _: &TraversalState, (): ()) {}

    fn visit_box(&mut self, _: &TraversalState, _: &BoxFragmentWithStyle<'_>) {}

    fn visit_text(
        &mut self,
        state: &TraversalState,
        _line_box_rect: PhysicalRect<Au>,
        fragment: &Arc<TextFragment>,
    ) {
        if fragment.style().get_inherited_box().visibility != Visibility::Visible ||
            fragment.shaped_text_slice.is_none() ||
            fragment
                .text_overflow_cut
                .as_ref()
                .is_some_and(|cut| cut.glyphs.is_empty())
        {
            return;
        }
        let transform = self.transform_of(state.spatial_id);
        let parts = [
            transform.m11,
            transform.m12,
            transform.m21,
            transform.m22,
            transform.m31,
            transform.m32,
        ];
        // A box that is turned to be seen from its edge shows nothing.
        if parts.iter().any(|part| !part.is_finite()) || transform.determinant() == 0. {
            return;
        }
        let [a, b, c, d, e, f] = parts;
        self.surface
            .push_transform(&Transform::from_row(a, b, c, d, e, f));

        let (_, glyph_origin, baseline) = fragment.baselines(state);
        let baseline = baseline.cast_unit();
        for kind in [TextDecorationLine::UNDERLINE, TextDecorationLine::OVERLINE] {
            self.draw_decorations(fragment, state, &baseline, kind);
        }
        self.draw_text(fragment, glyph_origin);
        self.draw_decorations(fragment, state, &baseline, TextDecorationLine::LINE_THROUGH);

        self.surface.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph(text_range: Range<usize>, alone: bool) -> PlacedGlyph {
        PlacedGlyph {
            glyph: KrillaGlyph::new(GlyphId::new(1), 0., 0., 0., 0., text_range, None),
            start: Au::zero(),
            advance: Au::zero(),
            alone,
        }
    }

    fn runs(glyphs: &[PlacedGlyph], right_to_left: bool) -> Vec<Range<usize>> {
        let mut runs = Vec::new();
        let mut first = 0;
        while first < glyphs.len() {
            let end = run_end(glyphs, first, right_to_left);
            runs.push(first..end);
            first = end;
        }
        runs
    }

    #[test]
    fn a_cluster_of_several_glyphs_is_apart_only_from_right_to_left() {
        // From the left: a letter, two with their marks, and two letters.
        let glyphs = [
            glyph(10..12, true),
            glyph(6..10, false),
            glyph(6..10, false),
            glyph(4..6, false),
            glyph(4..6, false),
            glyph(2..4, true),
            glyph(0..2, true),
        ];
        assert_eq!(runs(&glyphs, true), [0..1, 1..3, 3..5, 5..7]);
        assert_eq!(runs(&glyphs, false), [0..7]);
    }
}
