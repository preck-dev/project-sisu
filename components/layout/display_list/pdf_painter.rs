// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Paints the page into a PDF (`docs/design/printing.md`), a third [`PaintTraversalHandler`]
//! beside the display list and hit testing. It paints the boxes, the text and the lines of its
//! decorations, where they are in the page that is scrolled to its top; pictures come with the
//! next step.
//!
//! Each glyph is given the characters that it was shaped from, so that the text can be
//! searched and copied. That is the text as layout has it: what `text-transform` and
//! `-webkit-text-security` made of the page's, so a password stays hidden.

use std::ops::{ControlFlow, Range};
use std::sync::Arc;

use app_units::Au;
use euclid::default::Transform2D;
use fonts::{Font, FontRef, GlyphInfo};
use krilla::geom::{PathBuilder, Point, Rect, Transform};
use krilla::num::NormalizedF32;
use krilla::paint::{Fill, FillRule, LineCap, Stroke, StrokeDash};
use krilla::surface::Surface;
use krilla::text::{GlyphId, KrillaGlyph};
use paint_api::display_list::{ScrollTree, SpatialTreeNodeInfo};
use rustc_hash::FxHashMap;
use servo_base::id::ScrollTreeNodeId;
use servo_geometry::FastLayoutTransform;
use style::Zero;
use style::computed_values::background_clip::single_value::T as BackgroundClip;
use style::computed_values::text_decoration_style::T as TextDecorationStyle;
use style::computed_values::visibility::T as Visibility;
use style::properties::ComputedValues;
use style::values::computed::TextDecorationLine;
use webrender_api::ColorF;
use webrender_api::units::LayoutSideOffsets;

use super::background::get_cyclic;
use super::clip::StackingContextTreeClipStore;
use super::paint_traversal::{PaintTraversal, PaintTraversalHandler, TraversalState};
use super::pdf_boxes::{draw_border, fill_rounded_rect, paint_of, rounded_rect};
use super::{
    BuilderForBoxFragment, ClipId, DecorationLine, StackingContext, StackingContextTree,
    ToWebRender, offset_radii, rgba, root_background_style,
};
use crate::flow::inline::TypesetOrientation;
use crate::fragment_tree::{
    BackgroundMode, BoxFragment, BoxFragmentWithStyle, Fragment, FragmentFlags, FragmentTree,
    TextFragment,
};
use crate::geom::{PhysicalPoint, PhysicalRect, PhysicalSides};
use crate::style_ext::{BorderStyleColor, ComputedValuesExt};

/// What the fonts slant by when they have no italic of their own, as an angle.
const DEFAULT_OBLIQUE_DEGREES: f32 = 14.0;

/// Paints what is in `stacking_context_tree` onto `surface`, whose unit is a CSS pixel.
pub(crate) fn paint_pdf_page(
    surface: &mut Surface,
    fragment_tree: &FragmentTree,
    stacking_context_tree: &StackingContextTree,
) {
    let paint_info = &stacking_context_tree.paint_info;
    let mut painter = PdfPainter {
        surface,
        scroll_tree: &paint_info.scroll_tree,
        root_scroll_node_id: paint_info.root_scroll_node_id,
        fragment_tree,
        clip_store: &stacking_context_tree.clip_store,
        paint_body_background: true,
        open_clip: ClipId::INVALID,
        open_clip_depth: 0,
        open_clip_hides: false,
        fonts: Default::default(),
        character_offsets: Default::default(),
        readable_colors: Default::default(),
    };
    PaintTraversal::traverse(&stacking_context_tree.root_stacking_context, &mut painter);
    painter.close_clips();
}

struct PdfPainter<'a, 'surface> {
    surface: &'a mut Surface<'surface>,
    scroll_tree: &'a ScrollTree,
    root_scroll_node_id: ScrollTreeNodeId,
    fragment_tree: &'a FragmentTree,
    clip_store: &'a StackingContextTreeClipStore,
    /// Whether the `<body>` box has a background of its own, or the canvas has taken it.
    paint_body_background: bool,
    /// The clips that the surface has now: those of `open_clip`, pushed `open_clip_depth`
    /// deep. `open_clip_hides` says that nothing shows through them.
    open_clip: ClipId,
    open_clip_depth: usize,
    open_clip_hides: bool,
    /// The fonts of the PDF by the font of layout; `None` for one that cannot be written.
    fonts: FxHashMap<*const Font, Option<krilla::text::Font>>,
    /// For each text of an inline formatting context, the byte offset of each of its
    /// characters and of its end.
    character_offsets: FxHashMap<*const String, Vec<usize>>,
    /// For each text that a background is cut to (`background-clip: text`), which the PDF leaves
    /// out: the colour to draw it in if its fill colour lets it not be seen.
    readable_colors: FxHashMap<*const TextFragment, ColorF>,
}

/// The `background-clip` of the bottom-most layer of pictures, which clips the colour too.
fn bottom_clip(style: &ComputedValues) -> &BackgroundClip {
    let background = style.get_background();
    let last_layer = background.background_image.0.len() - 1;
    get_cyclic(&background.background_clip.0, last_layer)
}

fn is_cut_to_text(clip: &BackgroundClip) -> bool {
    matches!(clip, BackgroundClip::Text | BackgroundClip::BorderAreaText)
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
                // On the page scrolled to its top nothing sticks. In a box that is scrolled,
                // what sticks is where the screen has it.
                SpatialTreeNodeInfo::Sticky(_) if self.is_in_a_scrolled_box(id) => {
                    let mut offset = self.scroll_tree.cumulative_sticky_offsets(id);
                    if let Some(parent) = node.parent {
                        offset -= self.scroll_tree.cumulative_sticky_offsets(parent);
                    }
                    Transform2D::translation(offset.x, offset.y)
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

    /// Whether the nearest scroll node around `id` is that of a box and not of the page.
    fn is_in_a_scrolled_box(&self, id: ScrollTreeNodeId) -> bool {
        let mut next = self.scroll_tree.get_node(id).parent;
        while let Some(id) = next {
            let node = self.scroll_tree.get_node(id);
            if matches!(node.info, SpatialTreeNodeInfo::Scroll(_)) {
                return id != self.root_scroll_node_id;
            }
            next = node.parent;
        }
        false
    }

    /// [`Self::transform_of`] for the PDF library. `None` for a box that is turned to be seen
    /// from its edge, which shows nothing.
    fn pdf_transform_of(&self, id: ScrollTreeNodeId) -> Option<Transform> {
        let transform = self.transform_of(id);
        let parts = [
            transform.m11,
            transform.m12,
            transform.m21,
            transform.m22,
            transform.m31,
            transform.m32,
        ];
        if parts.iter().any(|part| !part.is_finite()) || transform.determinant() == 0. {
            return None;
        }
        let [a, b, c, d, e, f] = parts;
        Some(Transform::from_row(a, b, c, d, e, f))
    }

    fn close_clips(&mut self) {
        for _ in 0..self.open_clip_depth {
            self.surface.pop();
        }
        self.open_clip = ClipId::INVALID;
        self.open_clip_depth = 0;
        self.open_clip_hides = false;
    }

    /// Gives the surface the clips of `clip_id`, and says whether anything shows through them.
    /// They stay until something with other clips is painted, or a group begins or ends.
    fn open_clips(&mut self, clip_id: ClipId) -> bool {
        if clip_id == self.open_clip {
            return !self.open_clip_hides;
        }
        self.close_clips();
        self.open_clip = clip_id;
        let mut paths = Vec::new();
        let mut next = clip_id;
        while next != ClipId::INVALID {
            let clip = self.clip_store.get(next);
            // Nothing is painted in a clip without an inside: the text would still be in the file,
            // and a viewer may paint a line along such a clip.
            let path = self
                .pdf_transform_of(clip.parent_scroll_node_id)
                .filter(|_| !clip.rect.is_empty())
                .and_then(|transform| rounded_rect(clip.rect, clip.radii)?.transform(transform));
            let Some(path) = path else {
                self.open_clip_hides = true;
                return false;
            };
            paths.push(path);
            next = clip.parent_clip_id;
        }
        for path in paths.iter().rev() {
            self.surface.push_clip_path(path, &FillRule::NonZero);
        }
        self.open_clip_depth = paths.len();
        true
    }

    /// Calls `paint` with the clips and the transform of `state` on the surface, unless nothing
    /// of it would show.
    fn in_place_of(&mut self, state: &TraversalState, paint: impl FnOnce(&mut Self)) {
        if !self.open_clips(state.clip_id) {
            return;
        }
        let Some(transform) = self.pdf_transform_of(state.spatial_id) else {
            return;
        };
        self.surface.push_transform(&transform);
        paint(self);
        self.surface.pop();
    }

    /// Begins a group that is painted as one with `opacity`, if that is not full.
    fn push_opacity(&mut self, opacity: f32) -> bool {
        if opacity >= 1. {
            return false;
        }
        self.close_clips();
        self.surface
            .push_opacity(NormalizedF32::new(opacity.max(0.)).unwrap_or(NormalizedF32::ZERO));
        true
    }

    fn pop_opacity(&mut self) {
        self.close_clips();
        self.surface.pop();
    }

    /// The background colours of a box. Its pictures and shadows are not painted yet.
    fn draw_background(
        &mut self,
        fragment: &BoxFragmentWithStyle<'_>,
        builder: &BuilderForBoxFragment,
    ) {
        let flags = fragment.base.flags;
        // The root element's background is that of the canvas, and the `<body>`'s may be too.
        if flags.intersects(FragmentFlags::IS_ROOT_ELEMENT) ||
            (!self.paint_body_background &&
                flags.intersects(FragmentFlags::IS_BODY_ELEMENT_OF_HTML_ELEMENT_ROOT))
        {
            return;
        }
        if let BackgroundMode::None = fragment.background_mode {
            return;
        }
        // The rows and columns of a table, behind its cells.
        if let BackgroundMode::Extra(ref extra_backgrounds) = fragment.background_mode {
            for extra_background in extra_backgrounds {
                let style = extra_background.style.borrow();
                if is_cut_to_text(bottom_clip(&style)) {
                    // Before the box's own background, which may have the last word.
                    self.keep_words_readable(&fragment.children, &style);
                    continue;
                }
                let color = style.resolve_color(&style.get_background().background_color);
                fill_rounded_rect(
                    self.surface,
                    builder.border_rect,
                    builder.border_radius(),
                    rgba(color),
                );
            }
        }

        let style = fragment.style();
        let background = style.get_background();
        let color = style.resolve_color(&background.background_color);
        let clip = bottom_clip(style);
        if is_cut_to_text(clip) {
            // Filled, the box would hide the words or stand there without them.
            self.keep_words_readable(&fragment.children, style);
            return;
        }
        let (rect, radii) = match clip {
            BackgroundClip::ContentBox => (
                *builder.content_rect(),
                offset_radii(
                    builder.border_radius(),
                    -(fragment.border() + fragment.padding()).to_webrender(),
                ),
            ),
            BackgroundClip::PaddingBox => (
                *builder.padding_rect(),
                offset_radii(builder.border_radius(), -fragment.border().to_webrender()),
            ),
            BackgroundClip::BorderBox |
            BackgroundClip::BorderArea |
            BackgroundClip::Text |
            BackgroundClip::BorderAreaText => (builder.border_rect, builder.border_radius()),
        };
        fill_rounded_rect(self.surface, rect, radii, rgba(color));
    }

    /// For a box or table row with `style` whose background is cut to its text: gives the text
    /// in `fragments` a colour to fall back on, that of `style` or else of its background.
    fn keep_words_readable(&mut self, fragments: &[Fragment], style: &ComputedValues) {
        let background = style.resolve_color(&style.get_background().background_color);
        let readable = [style.get_inherited_text().color, background]
            .into_iter()
            .map(rgba)
            .find(|color| color.a > 0.);
        if let Some(readable) = readable {
            for fragment in fragments {
                self.keep_readable(fragment, readable);
            }
        }
    }

    /// Notes `color` for all text in `fragment`. An inner box that is cut to its text is
    /// painted later and so has the last word.
    fn keep_readable(&mut self, fragment: &Fragment, color: ColorF) {
        match fragment {
            Fragment::LayoutRoot(layout_root) => self.keep_readable(&layout_root.inner(), color),
            Fragment::Box(box_fragment) | Fragment::Float(box_fragment) => {
                for child in &box_fragment.children {
                    self.keep_readable(child, color);
                }
            },
            Fragment::Positioning(positioning) => {
                for child in &positioning.children {
                    self.keep_readable(child, color);
                }
            },
            Fragment::Text(text) => {
                self.readable_colors.insert(Arc::as_ptr(text), color);
            },
            Fragment::AbsoluteOrFixedPositionedPlaceholder(..) |
            Fragment::Image(..) |
            Fragment::IFrame(..) => {},
        }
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
        let mut color = rgba(style.resolve_color(style.get__webkit_text_fill_color()));
        if color.a == 0. &&
            let Some(&readable) = self.readable_colors.get(&std::ptr::from_ref(fragment))
        {
            color = readable;
        }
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

impl PaintTraversalHandler for PdfPainter<'_, '_> {
    /// Whether an opacity group was begun.
    type StackingContextState = bool;

    fn visit_stacking_context(&mut self, stacking_context: &StackingContext) -> bool {
        let opacity = stacking_context
            .fragment()
            .map_or(1., |fragment| fragment.style().get_effects().opacity);
        self.push_opacity(opacity)
    }

    fn leave_stacking_context(&mut self, _: &TraversalState, pushed: bool) {
        if pushed {
            self.pop_opacity();
        }
    }

    fn enter_opacity_group(&mut self, _: &TraversalState, opacity: f32) -> usize {
        usize::from(self.push_opacity(opacity))
    }

    fn leave_opacity_group(&mut self, pushed: usize) {
        if pushed > 0 {
            self.pop_opacity();
        }
    }

    fn visit_box_for_root_background(&mut self, state: &TraversalState) {
        let Some(fragment) = self.fragment_tree.root_box_fragment() else {
            return;
        };
        let (style, paint_body_background) =
            root_background_style(self.fragment_tree, &fragment.with_style());
        self.paint_body_background = paint_body_background;
        let color = rgba(style.resolve_color(&style.get_background().background_color));
        let area = self
            .fragment_tree
            .initial_containing_block
            .union(&self.fragment_tree.scrollable_overflow())
            .to_webrender();
        self.in_place_of(state, |painter| {
            fill_rounded_rect(painter.surface, area, Default::default(), color);
        });
    }

    fn visit_box(&mut self, state: &TraversalState, fragment: &BoxFragmentWithStyle<'_>) {
        if fragment.style().get_inherited_box().visibility != Visibility::Visible ||
            fragment.base.flags.contains(FragmentFlags::DO_NOT_PAINT)
        {
            return;
        }
        let builder = BuilderForBoxFragment::new(fragment, state.origin);
        self.in_place_of(state, |painter| {
            painter.draw_background(fragment, &builder);
            // Borders that collapse are painted for their table as a whole.
            if fragment.is_table_grid_with_collapsed_borders() || fragment.has_collapsed_borders() {
                return;
            }
            let widths = fragment.border().to_webrender();
            if widths == Default::default() {
                return;
            }
            draw_border(
                painter.surface,
                builder.border_rect,
                builder.border_radius(),
                widths,
                &BorderStyleColor::from_style(fragment.style()),
            );
        });
    }

    fn visit_box_for_collapsed_table_borders(
        &mut self,
        state: &TraversalState,
        fragment: &BoxFragmentWithStyle<'_>,
    ) {
        if fragment.style().get_inherited_box().visibility != Visibility::Visible {
            return;
        }
        let builder = BuilderForBoxFragment::new(fragment, state.origin);
        self.in_place_of(state, |painter| {
            builder.for_each_collapsed_border(|rect, widths, sides| {
                draw_border(painter.surface, rect, Default::default(), widths, &sides);
                ControlFlow::Continue(())
            });
        });
    }

    fn visit_box_for_outline(&mut self, state: &TraversalState, fragment: &Arc<BoxFragment>) {
        let fragment = fragment.with_style();
        if fragment.style().get_inherited_box().visibility != Visibility::Visible {
            return;
        }
        let Some(outline) = BuilderForBoxFragment::new(&fragment, state.origin).outline() else {
            return;
        };
        let side = outline.style_color;
        let sides = PhysicalSides::new(side.clone(), side.clone(), side.clone(), side);
        self.in_place_of(state, |painter| {
            draw_border(
                painter.surface,
                outline.rect,
                outline.radius,
                LayoutSideOffsets::new_all_same(outline.width),
                &sides,
            );
        });
    }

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
        self.in_place_of(state, |painter| {
            let (_, glyph_origin, baseline) = fragment.baselines(state);
            let baseline = baseline.cast_unit();
            for kind in [TextDecorationLine::UNDERLINE, TextDecorationLine::OVERLINE] {
                painter.draw_decorations(fragment, state, &baseline, kind);
            }
            painter.draw_text(fragment, glyph_origin);
            painter.draw_decorations(fragment, state, &baseline, TextDecorationLine::LINE_THROUGH);
        });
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
